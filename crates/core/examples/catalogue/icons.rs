//! Loads the icons of the catalogue as the app would for somebody who follows all its feeds: with its refresh,
//! finder, fetcher, pauses and limits. So a feed never gets an icon here that the app would not give it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use feedstone_core::catalogue::icons::{self, SIDE, name_of};
use feedstone_core::catalogue::{CatalogueFeed, feeds, of_site};
use feedstone_core::fetch::Fetcher;
use feedstone_core::pictures::{Pictures, smaller_icon};
use feedstone_core::pipeline::{Pace, Refresher, Which};
use feedstone_core::settings::Settings;
use feedstone_core::sources::Sources;
use feedstone_core::store::{IconsLeft, Store, StoreError};
use jiff::tz::TimeZone;
use quick_xml::escape::escape;
use uuid::Uuid;

use crate::Failure;

const LIST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/starter/icons.txt");
const PICTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/starter/icons.bin");
/// The feeds that show a letter whatever their site has, each with the reason.
const LETTERS: &str = include_str!("../../src/starter/letters.txt");

/// After so many runs in a row that brought nothing, there is probably no network.
const IDLE: usize = 3;

/// The icons by the ID of their feed.
type Icons = BTreeMap<&'static str, Vec<u8>>;

/// What was found for the feeds that were asked.
struct Loaded {
    icons: Icons,
    /// An error when some were not asked. What was found counts all the same.
    end: Result<(), Failure>,
    /// Those that name another site than the catalogue does, so that somebody looks at their icon.
    elsewhere: BTreeMap<&'static str, String>,
}

/// Loads the icons and writes the two files of the app, and a page with all of them into `folder`. The library
/// for it stays there: with the same folder, only what is due is asked again.
pub async fn load(folder: &Path, only_missing: bool) -> Result<(), Failure> {
    let letters = letters();
    let is_asked = |feed: &&CatalogueFeed| {
        let has_one = icons::name_for(&feed.id).is_some();
        !letters.contains(&*feed.id) && !(only_missing && has_one)
    };
    let asked: Vec<_> = feeds().iter().filter(is_asked).collect();
    let loaded = ask(folder, &asked).await?;
    let (found, all) = (loaded.icons.len(), asked.len());
    let icons = merge(shipped(), loaded.icons, &letters);
    write_files(&icons)?;
    let page = write_page(folder, &icons, &loaded.elsewhere)?;
    println!(
        "{found} of {all} feeds gave an icon. Look at all of them: {}",
        page.display()
    );
    loaded.end
}

/// Takes out the icons of the feeds that are to show a letter, and of those that left the catalogue. It asks nobody.
pub fn take_out() -> Result<(), Failure> {
    write_files(&merge(shipped(), Icons::new(), &letters()))
}

fn write_files(icons: &Icons) -> Result<(), Failure> {
    let in_order = feeds()
        .iter()
        .filter_map(|feed| Some((&*feed.id, &**icons.get(&*feed.id)?)));
    let (list, pictures) = icons::write(in_order);
    std::fs::write(LIST, list)?;
    std::fs::write(PICTURES, &pictures)?;
    println!(
        "{} of {} feeds have an icon now, with {} bytes.",
        icons.len(),
        feeds().len(),
        pictures.len()
    );
    Ok(())
}

/// Tells which feeds have no answer, and fails when some were not asked.
fn end_of(left: &IconsLeft, name: impl Fn(&Uuid) -> String) -> Result<(), Failure> {
    let names = |feeds: &[Uuid]| feeds.iter().map(&name).collect::<Vec<_>>().join(" ");
    let IconsLeft {
        unasked,
        unanswered,
    } = left;
    if !unanswered.is_empty() {
        let names = names(unanswered);
        println!("{} feeds gave no answer: {names}", unanswered.len());
    }
    if unasked.is_empty() {
        return Ok(());
    }
    let (count, names) = (unasked.len(), names(unasked));
    Err(format!("It stopped early: {count} feeds were not asked. Run it again with the same folder. They are {names}").into())
}

fn letters() -> BTreeSet<&'static str> {
    let lines = LETTERS.lines();
    lines
        .filter_map(|line| line.split_whitespace().next())
        .collect()
}

fn shipped() -> Icons {
    let icon = |feed: &'static CatalogueFeed| {
        let icon = icons::named(icons::name_for(&feed.id)?)?;
        Some((&*feed.id, icon.to_vec()))
    };
    feeds().iter().filter_map(icon).collect()
}

/// A feed keeps the icon that it has when none was found now, as in the app.
fn merge(mut old: Icons, new: Icons, letters: &BTreeSet<&str>) -> Icons {
    old.extend(new);
    old.retain(|feed, _| !letters.contains(feed));
    old
}

async fn ask(folder: &Path, asked: &[&'static CatalogueFeed]) -> Result<Loaded, Failure> {
    std::fs::create_dir_all(folder)?;
    let store = Arc::new(Store::open(&folder.join("library.db"))?);
    store.save_settings(&Settings {
        list_pictures: false,
        ..Settings::default()
    })?;
    let mut followed = HashMap::new();
    for feed in asked {
        followed.insert(store.add_feed(&feed.url, &feed.title, None)?, *feed);
    }
    // That of the app, which also takes http: some feeds still name the old address of their site.
    let fetcher = Arc::new(Fetcher::new(HashSet::new()));
    let pace = Arc::new(Pace::new());
    let sources = Arc::new(Sources::built_in());
    // What a feed names is needed first: its site, its picture, and whether its pages may be asked.
    let refresher = Refresher::new(store.clone(), fetcher.clone(), sources, pace.clone());
    let day = |now: jiff::Timestamp| TimeZone::UTC.to_datetime(now).date();
    refresher.refresh(Which::Due, day, || {}).await?;
    let pictures = Pictures::new(folder.join("pictures"), store.clone(), fetcher, pace);
    let left = until_all_are_asked(
        || pictures.work(|| {}),
        || store.icons_left(jiff::Timestamp::now()),
    );
    let left = left.await?;

    let mut loaded = Loaded {
        icons: Icons::new(),
        end: end_of(&left, |feed| followed[feed].id.clone()),
        elsewhere: BTreeMap::new(),
    };
    for info in store.feed_infos()? {
        let Some(feed) = followed.get(&info.feed.id) else {
            continue;
        };
        let icon = info.icon.and_then(|file| pictures.read(file));
        let Some(icon) = icon.and_then(|icon| smaller_icon(&icon.bytes, SIDE)) else {
            continue;
        };
        loaded.icons.insert(&feed.id, icon);
        let site = info.site.unwrap_or(info.feed.url);
        if !of_site(&site).contains(feed) {
            loaded.elsewhere.insert(&feed.id, site.to_string());
        }
    }
    Ok(loaded)
}

/// Runs `work` again while feeds wait that nobody was asked for, because a run ends early when many sites are silent.
/// The next one asks those last. Gives up when `IDLE` runs in a row brought nothing.
async fn until_all_are_asked<W: Future<Output = Result<(), StoreError>>>(
    mut work: impl FnMut() -> W,
    left: impl Fn() -> Result<IconsLeft, StoreError>,
) -> Result<IconsLeft, StoreError> {
    let mut before = left()?;
    let mut idle = 0;
    while !before.unasked.is_empty() && idle < IDLE {
        work().await?;
        let now = left()?;
        let count = |left: &IconsLeft| left.unasked.len() + left.unanswered.len();
        idle = if count(&now) < count(&before) {
            0
        } else {
            idle + 1
        };
        before = now;
    }
    Ok(before)
}

/// Writes a page with each icon in both themes, as large as in the app and larger, and what to look at first.
fn write_page(
    folder: &Path,
    icons: &Icons,
    elsewhere: &BTreeMap<&str, String>,
) -> Result<PathBuf, Failure> {
    let to = folder.join("icons");
    std::fs::create_dir_all(&to)?;
    for icon in icons.values() {
        std::fs::write(to.join(format!("{}.png", name_of(icon))), icon)?;
    }
    let page = folder.join("icons.html");
    std::fs::write(&page, page_of(icons, elsewhere))?;
    Ok(page)
}

fn page_of(icons: &Icons, elsewhere: &BTreeMap<&str, String>) -> String {
    let mut sites: HashMap<&[u8], BTreeSet<&str>> = HashMap::new();
    for feed in feeds() {
        if let Some(icon) = icons.get(&*feed.id) {
            let host = feed.site.host_str().unwrap_or_default();
            sites.entry(icon).or_default().insert(host);
        }
    }
    let mut tiles = String::new();
    let mut without = vec![];
    for feed in feeds() {
        let Some(icon) = icons.get(&*feed.id) else {
            without.push(&*feed.id);
            continue;
        };
        let name = name_of(icon);
        let mut notes = String::new();
        if let Some(site) = elsewhere.get(&*feed.id) {
            let _ = write!(notes, " <b>names {}</b>", escape(site));
        }
        let sites = sites[&**icon].len();
        if sites > 1 {
            let _ = write!(notes, " <b>on {sites} sites</b>");
        }
        let _ = writeln!(
            tiles,
            "<li><img src=\"icons/{name}.png\" width=20><img src=\"icons/{name}.png\" width=40><span>{}<br>{}{notes}</span></li>",
            escape(&feed.title),
            escape(&feed.id),
        );
    }
    let sheet = |theme: &str| format!("<ol class={theme}>\n{tiles}</ol>\n");
    format!(
        "<!doctype html><meta charset=utf-8><title>Icons of the catalogue</title>\n<style>\
         body{{margin:0;font:11px/1.3 system-ui}}ol{{margin:0;padding:8px;display:grid;gap:6px;\
         grid-template-columns:repeat(6,1fr);list-style:none}}li{{display:flex;gap:6px;align-items:center;\
         overflow:hidden}}img{{background:#fff;border-radius:5px;box-shadow:0 0 0 1px #8885}}\
         .dark{{background:#18181b;color:#eee}}b{{color:#d33}}</style>\n{}{}<p>Without an icon, {}: {}</p>\n",
        sheet("light"),
        sheet("dark"),
        without.len(),
        without.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn an_icon_stays_when_no_other_was_found_unless_its_feed_shows_a_letter() {
        let icons = |icons: &[(&'static str, &str)]| -> Icons {
            let icons = icons.iter();
            icons
                .map(|(id, icon)| (*id, icon.as_bytes().to_vec()))
                .collect()
        };
        let old = icons(&[("lwn", "old"), ("nasa", "old"), ("esa", "old")]);
        let new = icons(&[("lwn", "new"), ("xataka", "new")]);
        let merged = merge(old, new, &BTreeSet::from(["esa"]));
        assert_eq!(
            merged,
            icons(&[("lwn", "new"), ("nasa", "old"), ("xataka", "new")])
        );
    }

    /// Runs over 20 feeds, of which this many are done after each run, and the rest of `asked` gave no answer.
    async fn run(runs: &[(usize, usize)]) -> (usize, IconsLeft) {
        let count = Cell::new(0);
        let left = until_all_are_asked(
            || {
                count.set(count.get() + 1);
                async { Ok(()) }
            },
            || {
                let (asked, done) = match count.get() {
                    0 => (0, 0),
                    run => runs[runs.len().min(run) - 1],
                };
                let feeds = |from, to| (from..to).map(Uuid::from_u128).collect();
                Ok(IconsLeft {
                    unasked: feeds(asked as u128, 20),
                    unanswered: feeds(done as u128, asked as u128),
                })
            },
        );
        let left = left.await.unwrap();
        (count.get(), left)
    }

    #[tokio::test]
    async fn silent_sites_at_the_start_do_not_end_the_whole_run() {
        // Six were silent, and all others are asked in the second run.
        let (runs, left) = run(&[(6, 0), (20, 18)]).await;
        assert_eq!(runs, 2);
        assert_eq!((left.unasked.len(), left.unanswered.len()), (0, 2));
        // A run that brings nothing is not the end yet.
        let (runs, left) = run(&[(6, 0), (12, 0), (20, 14)]).await;
        assert_eq!((runs, left.unasked.len()), (3, 0));
        // Those that did not answer are not asked for ever.
        assert_eq!(run(&[(20, 10)]).await.0, 1);
    }

    #[tokio::test]
    async fn without_a_network_it_gives_up_and_says_so() {
        let (runs, left) = run(&[(6, 0)]).await;
        assert_eq!((runs, left.unasked.len()), (IDLE, 14));
        let end = end_of(&left, |feed| feed.as_u128().to_string());
        let error = end.unwrap_err().to_string();
        assert!(error.contains("14 feeds were not asked"), "{error}");
        assert!(error.contains(" 19"), "it names them: {error}");
    }

    #[test]
    fn a_site_that_gives_no_answer_is_no_error() {
        let left = IconsLeft {
            unasked: vec![],
            unanswered: vec![Uuid::from_u128(7)],
        };
        assert!(end_of(&left, |feed| feed.as_u128().to_string()).is_ok());
    }

    #[test]
    fn the_page_says_what_to_look_at_and_runs_nothing() {
        let icons = Icons::from([("lwn", vec![1]), ("nasa", vec![1]), ("esa", vec![2])]);
        let other = "https://a.example/<script>alert(1)</script>".to_owned();
        let page = page_of(&icons, &BTreeMap::from([("esa", other)]));
        assert!(!page.contains("<script"), "{page}");
        assert!(page.contains("names https://a.example/&lt;script"));
        assert_eq!(
            page.matches("on 2 sites").count(),
            4,
            "two feeds, two themes"
        );
        assert!(page.contains(&format!("Without an icon, {}:", feeds().len() - 3)));
    }
}
