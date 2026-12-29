//! The texts of an article beside the one that is shown: the list, one of them, and what changed.

use std::sync::{Arc, Mutex};

use feedstone_core::{
    changes::{Comparison, Words, compare},
    store::Store,
};
use tauri::async_runtime::spawn_blocking;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{
    api::{ArticleView, ErrorCode, VersionInfo},
    backend::{Backend, lock, parse_id, parse_optional_id},
};

type Answer<T> = Result<T, ErrorCode>;

/// Runs one comparison at a time, because two texts can be large. Only the last call waits for its answer.
#[derive(Default)]
pub(crate) struct Comparing {
    turn: Arc<tokio::sync::Mutex<()>>,
    /// Dropped when another call comes, which tells the one before.
    last: Mutex<Option<oneshot::Sender<()>>>,
}

impl Comparing {
    /// Runs `work` on a thread that may block. `Unknown` for a call that another one came after: nobody waits
    /// for its answer. One that began goes on to its end, and the next one begins then.
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Answer<T> + Send + 'static,
    ) -> Answer<T> {
        let (last, replaced) = oneshot::channel();
        *lock(&self.last) = Some(last);
        let answer = async {
            let turn = self.turn.clone().lock_owned().await;
            let work = move || {
                let _turn = turn;
                work()
            };
            spawn_blocking(work).await
        };
        tokio::select! {
            biased;
            answer = answer => answer.unwrap_or(Err(ErrorCode::Unknown)),
            _ = replaced => Err(ErrorCode::Unknown),
        }
    }
}

/// Reads two texts, and compares them when the store is free again.
fn compare_in(
    store: &Store,
    article: Uuid,
    versions: [Option<Uuid>; 2],
    compare: impl FnOnce(Words, Words) -> Comparison,
) -> Answer<Comparison> {
    let [from, to] = store.texts_to_compare(article, versions)?;
    Ok(compare(from.words(), to.words()))
}

impl Backend {
    /// The newest first. Empty when there is only one text.
    pub fn article_versions(&self, article: &str) -> Answer<Vec<VersionInfo>> {
        let versions = self.store.versions(parse_id(article)?)?;
        Ok(versions.into_iter().map(VersionInfo::from).collect())
    }

    /// Answers with an old version and marks it read, but not its article.
    pub fn open_version(&self, article: &str, version: &str) -> Answer<ArticleView> {
        let shown = self.article(article)?;
        let id = parse_id(version)?;
        let version = self.store.version(shown.id, id)?;
        // Reading matters more than remembering it.
        let _ = self.store.mark_version_read(shown.id, id);
        Ok(ArticleView::of_version(version, id, &shown))
    }

    /// What changed from one text to the other. `None` is the shown one.
    pub async fn compare_versions(
        &self,
        article: &str,
        [from, to]: [Option<&str>; 2],
    ) -> Answer<Comparison> {
        let article = parse_id(article)?;
        let versions = [parse_optional_id(from)?, parse_optional_id(to)?];
        let store = self.store.clone();
        let work = move || compare_in(&store, article, versions, compare);
        self.comparing.run(work).await
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, thread, time::Duration};

    use feedstone_core::{
        blocks::{Block, BlockKind, Inline},
        store::Saved,
    };

    use super::*;
    use crate::images::tests::new_item;

    const LONG: Duration = Duration::from_secs(20);

    /// With an article of two versions.
    fn store(file: &std::path::Path) -> (Store, Uuid, Uuid) {
        let store = Store::open(file).unwrap();
        let feed = "https://a.example/feed".parse().unwrap();
        let feed_id = store.add_feed(&feed, "A", None).unwrap();
        let save = |text: &str| {
            let text = vec![Inline::Text(text.into())];
            let kind = BlockKind::Paragraph { text };
            let item = new_item(feed_id, vec![Block { id: 0, kind }]);
            match store.save_item(item).unwrap() {
                Saved::Created(id) | Saved::Updated(id) => id,
                other => panic!("{other:?}"),
            }
        };
        save("The council counted one lamp.");
        let article = save("The council counted two lamps.");
        let versions = store.versions(article).unwrap();
        let version = versions.iter().find_map(|one| one.id).unwrap();
        (store, article, version)
    }

    #[test]
    fn comparing_does_not_hold_the_store() {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        std::fs::create_dir(&folder).unwrap();
        let (store, article, version) = store(&folder.join("test.db"));
        let store = Arc::new(store);
        let other = store.clone();
        let answer = compare_in(&store, article, [Some(version), None], |old, new| {
            let (send, done) = mpsc::channel();
            thread::spawn(move || send.send(other.settings().is_ok()));
            assert!(done.recv_timeout(LONG).expect("the store is free"));
            compare(old, new)
        });
        let Ok(Comparison::Lines { lines, .. }) = answer else {
            panic!("{answer:?}");
        };
        assert_eq!(lines.len(), 1);
        drop(store);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn only_the_last_comparison_is_waited_for_and_one_runs_at_a_time() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let comparing = Arc::new(Comparing::default());
        let (began, begins) = mpsc::channel();
        let start = |name: &'static str| {
            let (go, may_end) = mpsc::channel::<()>();
            let (comparing, began) = (comparing.clone(), began.clone());
            let (send, answer) = mpsc::channel();
            runtime.spawn(async move {
                let work = move || {
                    began.send(name).unwrap();
                    may_end.recv_timeout(LONG).unwrap();
                    Ok(name)
                };
                let _ = send.send(comparing.run(work).await);
            });
            (go, answer)
        };
        let (end_first, first) = start("first");
        assert_eq!(begins.recv_timeout(LONG), Ok("first"));
        let (_, second) = start("second");
        // It still runs, and nobody waits for it.
        assert_eq!(first.recv_timeout(LONG), Ok(Err(ErrorCode::Unknown)));
        let (end_third, third) = start("third");
        assert_eq!(second.recv_timeout(LONG), Ok(Err(ErrorCode::Unknown)));
        assert!(begins.try_recv().is_err(), "the first one has its turn");
        end_first.send(()).unwrap();
        // The second one never began.
        assert_eq!(begins.recv_timeout(LONG), Ok("third"));
        end_third.send(()).unwrap();
        assert_eq!(third.recv_timeout(LONG), Ok(Ok("third")));
    }

    #[tokio::test]
    async fn a_comparison_that_panics_does_not_stop_the_next_one() {
        let comparing = Comparing::default();
        let broken = comparing.run(|| -> Answer<()> { panic!("on purpose") });
        assert_eq!(broken.await, Err(ErrorCode::Unknown));
        assert_eq!(comparing.run(|| Ok(7)).await, Ok(7));
    }
}
