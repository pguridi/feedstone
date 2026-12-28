//! Brings many feeds at once, from a file or the starter lists, and writes them to a file.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
};

use feedstone_core::{
    opml::{self, MAX_FILE},
    settings::ReadingLanguage,
    starter::{TOPICS, starter_feeds},
    store::{Added, NewFeed, Outline},
};
use tauri::async_runtime::{spawn, spawn_blocking};
use url::Url;
use uuid::Uuid;

use crate::{
    api::{ErrorCode, ExportReport, ImportReport, StarterFeed, StarterTopic},
    backend::Backend,
    dialogs::{Patient, Question},
    refresh::Which,
};

impl Backend {
    /// Runs work that shows dialogs, where it may wait. Only one runs at a time: another one ends as
    /// if the user had cancelled it, or a broken window could cover the screen with them.
    pub async fn ask<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Arc<Backend>, &Patient) -> Result<Option<T>, ErrorCode> + Send + 'static,
    ) -> Result<Option<T>, ErrorCode> {
        let this = self.clone();
        let asked = spawn_blocking(move || match this.asking.try_lock() {
            Ok(_one) => work(&this, &this.dialogs),
            Err(_) => Ok(None),
        });
        asked.await.unwrap_or(Err(ErrorCode::Unknown))
    }

    /// Adds the feeds of a file that the user picks, and fetches them in the background. `None` when
    /// they cancel.
    pub async fn import_feeds(self: &Arc<Self>) -> Result<Option<ImportReport>, ErrorCode> {
        self.ask(|this, dialogs| {
            let Some(path) = dialogs.pick_opml() else {
                return Ok(None);
            };
            let file = read(&path).map_err(|_| ErrorCode::Storage)?;
            let import = opml::read(&file)?;
            let Added { added, present } = this.add_all(&import.outlines)?;
            Ok(Some(ImportReport {
                added,
                present,
                skipped: import.skipped,
            }))
        })
        .await
    }

    /// Writes the feeds to a file that the user picks. `None` when they cancel, or do not want to
    /// write the private ones.
    pub async fn export_feeds(
        self: &Arc<Self>,
        include_private: bool,
    ) -> Result<Option<ExportReport>, ErrorCode> {
        self.ask(move |this, dialogs| {
            let (mut outlines, private) = this.store.export(false)?;
            if include_private && private > 0 {
                // Before the question, which says how many are in it.
                outlines = this.store.export(true)?.0;
                if !dialogs.confirm(Question::ExportPrivate { count: private })? {
                    return Ok(None);
                }
            }
            let Some(path) = dialogs.save_opml() else {
                return Ok(None);
            };
            let text = opml::write(&outlines);
            write(&path, &text).map_err(|_| ErrorCode::Storage)?;
            Ok(Some(ExportReport {
                left_out: if include_private { 0 } else { private },
                too_large: text.len() > MAX_FILE,
            }))
        })
        .await
    }

    /// Adds the starter feeds of these topics and languages at the top level, and tells how many are
    /// new.
    pub fn add_starter(
        self: &Arc<Self>,
        topics: &[String],
        languages: &[ReadingLanguage],
    ) -> Result<u32, ErrorCode> {
        Ok(self.add_all(&chosen(topics, languages))?.added)
    }

    /// Follows all of these at once, and fetches the new ones in the background.
    pub fn add_all(self: &Arc<Self>, outlines: &[Outline]) -> Result<Added, ErrorCode> {
        let added = self.change(|store| store.add_outlines(outlines))?;
        let this = self.clone();
        // The new ones are due. Each that fails says so in the list of feeds.
        spawn(async move { this.refresh(Which::Due).await });
        Ok(added)
    }
}

/// The topics that have feeds, in their order.
pub fn starter_topics() -> Vec<StarterTopic> {
    let feeds_of = |topic| {
        let feeds = starter_feeds()
            .iter()
            .filter(move |feed| feed.topic == topic);
        feeds.map(|feed| StarterFeed {
            title: feed.title.into(),
            language: feed.language,
        })
    };
    let topics = TOPICS.map(|topic| StarterTopic {
        id: topic.into(),
        feeds: feeds_of(topic).collect(),
    });
    let topics = topics.into_iter();
    topics.filter(|topic| !topic.feeds.is_empty()).collect()
}

fn chosen(topics: &[String], languages: &[ReadingLanguage]) -> Vec<Outline> {
    starter_feeds()
        .iter()
        .filter(|feed| topics.iter().any(|topic| topic == feed.topic))
        .filter(|feed| languages.contains(&feed.language))
        .map(|feed| unnamed(&feed.url))
        .collect()
}

/// A feed to follow, which has its own title as soon as it was fetched.
pub fn unnamed(url: &Url) -> Outline {
    Outline::Feed(NewFeed {
        url: url.clone(),
        name: None,
        site: None,
    })
}

/// Reads a file, but no more of it than tells that it is too large.
fn read(path: &Path) -> io::Result<Vec<u8>> {
    // Another kind, such as a pipe, may never end or never begin.
    if !fs::metadata(path)?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = vec![];
    File::open(path)?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Writes a file that only its owner can read. What was there stays until the new one is whole.
fn write(path: &Path, text: &str) -> io::Result<()> {
    let unfinished = path.with_file_name(format!(".feedstone-{}", Uuid::now_v7()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options
        .open(&unfinished)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&unfinished, path));
    if written.is_err() {
        let _ = fs::remove_file(&unfinished);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_starter_lists_are_grouped_by_topic() {
        let topics = starter_topics();
        let count: usize = topics.iter().map(|topic| topic.feeds.len()).sum();
        assert_eq!(count, starter_feeds().len());
        let ids: Vec<_> = topics.iter().map(|topic| topic.id.as_str()).collect();
        let known: Vec<_> = TOPICS.into_iter().filter(|id| ids.contains(id)).collect();
        assert_eq!(ids, known);
    }

    #[test]
    fn only_the_chosen_topics_and_languages_are_added() {
        let first = &starter_feeds()[0];
        let topics = [first.topic.to_owned(), "nonsense".into()];
        let expected = starter_feeds()
            .iter()
            .filter(|feed| feed.topic == first.topic && feed.language == first.language)
            .count();
        assert_eq!(chosen(&topics, &[first.language]).len(), expected);
        assert!(chosen(&topics, &[]).is_empty());
        assert!(chosen(&[], &[first.language]).is_empty());
    }

    /// It would wait for ever, and no other dialog could open.
    #[cfg(unix)]
    #[test]
    fn a_pipe_is_not_read() {
        let pipe = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let (send, answer) = std::sync::mpsc::channel();
        let path = pipe.clone();
        std::thread::spawn(move || send.send(read(&path).map_err(|error| error.kind())));
        let answer = answer.recv_timeout(std::time::Duration::from_secs(20));
        fs::remove_file(&pipe).unwrap();
        assert_eq!(answer, Ok(Err(io::ErrorKind::InvalidInput)));
    }

    #[test]
    fn an_export_that_fails_leaves_nothing_behind() {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        // A folder that is not empty cannot be replaced by a file.
        fs::create_dir_all(folder.join("taken/inside")).unwrap();
        assert!(write(&folder.join("taken"), "text").is_err());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert!(write(&folder.join("missing/file"), "text").is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
