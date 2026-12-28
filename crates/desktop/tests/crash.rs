//! The app is killed while it saves articles.

mod common;

use std::{
    env,
    fs::{self, File},
    path::Path,
    process::{Child, Command},
};

use common::{Folder, Setup, item, rss, until};
use feedstone_core::store::Store;
use rusqlite::{Connection, OpenFlags};

const FOLDER: &str = "FEEDSTONE_CRASH_TEST";

/// Not a test on its own: the process that the next test kills. It saves articles until then.
#[test]
fn saves_until_it_is_killed() {
    let Some(folder) = env::var_os(FOLDER) else {
        return;
    };
    let setup = Setup::open(Folder(folder.into()), || Ok(()));
    for feed in 0..100_000 {
        let items: String = (0..50)
            .map(|n| {
                item(
                    &format!("Article {feed}-{n}"),
                    "",
                    &"All of it. ".repeat(200),
                )
            })
            .collect();
        setup.add(&format!("/{feed}"), &rss("Pier", &items));
    }
}

/// A process that ends with the test, also when the test fails.
struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// How many articles there are. It never creates or changes the database, because the other process
/// is doing that. `None` until there is a table.
fn count_articles(file: &Path) -> Option<u32> {
    let database = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let count = "SELECT count(*) FROM article";
    database.query_row(count, [], |row| row.get(0)).ok()
}

#[test]
fn a_crash_leaves_only_complete_articles() {
    let folder = Folder::new();
    // Apart, because the other process deletes its folder when it fails.
    let logs = Folder::new();
    let log = logs.0.join("output.txt");
    let output = File::create(&log).unwrap();
    let child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "saves_until_it_is_killed", "--nocapture"])
        .env(FOLDER, &folder.0)
        .stdout(output.try_clone().unwrap())
        .stderr(output)
        .spawn()
        .unwrap();
    let mut child = Killed(child);
    let file = folder.0.join("feedstone.db");
    until("the first articles are saved", || {
        if let Some(status) = child.0.try_wait().unwrap() {
            let output = fs::read_to_string(&log).unwrap();
            panic!("the other process ended early, with {status}:\n{output}");
        }
        count_articles(&file).is_some_and(|count| count > 60)
    });
    drop(child);

    let check = Connection::open(&file).unwrap();
    let state: String = check
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(state, "ok");
    let store = Store::open(&file).unwrap();
    let saved = store.latest(100_000).unwrap();
    assert!(saved.len() > 60);
    for card in saved {
        let article = store.article(card.id).unwrap().unwrap();
        assert!(!article.blocks.is_empty() && article.metadata.word_count == 600);
    }
    // And the app goes on with it.
    let setup = Setup::open(folder, || Ok(()));
    setup.add("/more", &rss("More", &item("One more", "", "Text")));
}
