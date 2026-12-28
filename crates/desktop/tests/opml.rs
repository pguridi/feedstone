//! Importing and exporting feeds, through the commands. Nobody sees a dialog.

mod common;

use std::{fmt::Write, fs, time::Instant};

use common::{Setup, item, rss, until, xml};
use feedstone_core::{
    opml,
    store::{NewFeed, Outline},
};
use serde_json::{Value, json};

fn export(setup: &Setup, include_private: bool) -> Result<Value, Value> {
    setup.call("export_feeds", json!({ "includePrivate": include_private }))
}

fn feeds(setup: &Setup) -> usize {
    let feeds = setup.call("feeds", json!({})).unwrap();
    feeds.as_array().unwrap().len()
}

#[test]
fn an_imported_feed_is_there_at_once_and_its_articles_follow() {
    let setup = Setup::new();
    setup.serve("/feed", xml(&rss("Pier", &item("Light", "", "Text"))));
    let file = setup.folder.0.join("feeds.opml");
    let link = setup.url("/feed");
    let list = format!(
        "<opml version=\"2.0\"><body><outline text=\"Sea\"><outline text=\"Mine\" xmlUrl=\"{link}\"/>\
         </outline><outline text=\"x\" xmlUrl=\"file:///etc/passwd\"/></body></opml>"
    );
    fs::write(&file, list).unwrap();
    setup.dialogs.choose(&file);
    let report = setup.call("import_feeds", json!({}));
    assert_eq!(
        report,
        Ok(json!({ "added": 1, "present": 0, "skipped": 1 }))
    );
    let tree = setup.call("folders", json!({})).unwrap();
    assert_eq!(
        (&tree[0]["name"], &tree[0]["children"][0]["type"]),
        (&json!("Sea"), &json!("feed"))
    );
    // Core allowed the address of the test only for the fetcher of the app.
    until("it is fetched", || setup.titles() == ["Light"]);
    let again = setup.call("import_feeds", json!({}));
    assert_eq!(again, Ok(json!({ "added": 0, "present": 1, "skipped": 1 })));
}

#[test]
fn a_file_that_is_no_list_changes_nothing_and_is_not_repeated() {
    let setup = Setup::offline();
    let file = setup.folder.0.join("secret-name");
    let before = setup.changes();
    // Cancelled.
    assert_eq!(setup.call("import_feeds", json!({})), Ok(json!(null)));
    for (content, code) in [
        ("secret".to_owned(), "not_opml"),
        ("x".repeat(opml::MAX_FILE + 10), "too_large"),
    ] {
        fs::write(&file, content).unwrap();
        setup.dialogs.choose(&file);
        assert_eq!(setup.call("import_feeds", json!({})), Err(json!(code)));
    }
    for missing in [setup.folder.0.join("missing"), setup.folder.0.clone()] {
        setup.dialogs.choose(missing);
        assert_eq!(setup.call("import_feeds", json!({})), Err(json!("storage")));
    }
    assert_eq!((setup.changes(), feeds(&setup)), (before, 0));
}

#[test]
fn a_large_import_answers_soon() {
    let setup = Setup::offline();
    let mut list = String::from("<opml version=\"2.0\"><body>");
    for folder in 0..300 {
        write!(list, "<outline text=\"F{folder}\">").unwrap();
        for feed in (0..2_000).filter(|feed| feed % 300 == folder) {
            write!(
                list,
                "<outline text=\"N\" xmlUrl=\"https://h{feed}.example/feed\"/>"
            )
            .unwrap();
        }
        list += "</outline>";
    }
    let file = setup.folder.0.join("feeds.opml");
    fs::write(&file, list + "</body></opml>").unwrap();
    setup.dialogs.choose(&file);
    let start = Instant::now();
    let report = setup.call("import_feeds", json!({}));
    let took = start.elapsed();
    assert_eq!(
        report,
        Ok(json!({ "added": 2000, "present": 0, "skipped": 0 }))
    );
    println!("2,000 feeds in 300 folders: {took:?}");
    // Usually less than a second, but the tests may run on a busy computer. Work for each feed in each
    // folder would take minutes.
    assert!(took.as_secs() < 30, "{took:?}");
}

#[test]
fn private_feeds_are_exported_only_when_the_user_agrees() {
    let setup = Setup::offline();
    let store = setup.store();
    for link in [
        "https://a.example/feed",
        "https://b.example/feed?token=secret",
    ] {
        store.add_feed(&link.parse().unwrap(), "A", None).unwrap();
    }
    let folder = setup.folder.0.join("out");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("feeds.opml");
    let is_empty = || fs::read_dir(&folder).unwrap().count() == 0;

    // Nobody chose a file.
    assert_eq!(export(&setup, false), Ok(json!(null)));
    assert_eq!(setup.dialogs.take_asked(), ["save"]);
    // Refused, so no file is asked for.
    setup.dialogs.choose(&file);
    assert_eq!(export(&setup, true), Ok(json!(null)));
    assert_eq!(setup.dialogs.take_asked(), ["export 1"]);
    assert!(is_empty());

    let report = export(&setup, false);
    assert_eq!(report, Ok(json!({ "leftOut": 1, "tooLarge": false })));
    assert_eq!(setup.dialogs.take_asked(), ["save"]);
    let written = fs::read_to_string(&file).unwrap();
    assert!(written.contains("a.example") && !written.contains("b.example"));

    // It replaces a file that others could read.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    }
    setup.dialogs.rest();
    setup.dialogs.agree(true);
    let report = export(&setup, true);
    assert_eq!(report, Ok(json!({ "leftOut": 0, "tooLarge": false })));
    assert_eq!(setup.dialogs.take_asked(), ["export 1", "save"]);
    assert!(fs::read_to_string(&file).unwrap().contains("token=secret"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);

    setup.dialogs.choose(folder.join("missing/feeds.opml"));
    assert_eq!(export(&setup, false), Err(json!("storage")));
}

#[test]
fn without_private_feeds_nothing_is_asked() {
    let setup = Setup::offline();
    setup.dialogs.choose(setup.folder.0.join("feeds.opml"));
    let report = export(&setup, true);
    assert_eq!(report, Ok(json!({ "leftOut": 0, "tooLarge": false })));
    assert_eq!(setup.dialogs.take_asked(), ["save"]);
}

#[test]
fn an_export_that_is_too_large_to_be_read_again_is_whole_and_says_so() {
    let setup = Setup::offline();
    let long = "a".repeat(1_900);
    let feeds: Vec<_> = (0..2_800)
        .map(|n| {
            Outline::Feed(NewFeed {
                url: format!("https://h{n}.example/{long}").parse().unwrap(),
                name: None,
                site: None,
            })
        })
        .collect();
    setup.store().add_outlines(&feeds).unwrap();
    let file = setup.folder.0.join("feeds.opml");
    setup.dialogs.choose(&file);
    let report = export(&setup, false);
    assert_eq!(report, Ok(json!({ "leftOut": 0, "tooLarge": true })));
    let written = fs::read_to_string(&file).unwrap();
    assert!(written.len() > opml::MAX_FILE && written.trim_end().ends_with("</opml>"));
    assert_eq!(written.matches("xmlUrl").count(), feeds.len());
}

#[test]
fn starter_feeds_stand_at_the_top_level() {
    let setup = Setup::offline();
    let topics = setup.call("starter_topics", json!({})).unwrap();
    let topic = &topics[0];
    let language = &topic["feeds"][0]["language"];
    let wanted = topic["feeds"].as_array().unwrap().iter();
    let wanted = wanted.filter(|feed| feed["language"] == *language).count();
    let args = json!({ "topics": [topic["id"], "nonsense"], "languages": [language] });
    assert_eq!(setup.call("add_starter", args.clone()), Ok(json!(wanted)));
    let tree = setup.call("folders", json!({})).unwrap();
    let tree = tree.as_array().unwrap();
    assert_eq!(tree.len(), wanted);
    assert!(tree.iter().all(|node| node["type"] == "feed"));
    assert_eq!(setup.call("add_starter", args), Ok(json!(0)));
}
