//! The app is killed while it saves articles.

mod common;

use std::{
    env,
    process::{Command, Stdio},
};

use common::{Folder, Setup, item, rss, until};
use feedstone_core::store::Store;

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

#[test]
fn a_crash_leaves_only_complete_articles() {
    let folder = Folder::new();
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "saves_until_it_is_killed"])
        .env(FOLDER, &folder.0)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let file = folder.0.join("feedstone.db");
    until("the first articles are saved", || {
        file.exists() && Store::open(&file).is_ok_and(|s| s.latest(100).is_ok_and(|a| a.len() > 60))
    });
    child.kill().unwrap();
    child.wait().unwrap();

    let check = rusqlite::Connection::open(&file).unwrap();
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
