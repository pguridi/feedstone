//! Folders, the places of feeds in them, and moving both in and out as OPML.

mod common;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use common::{TestStore, days_ago, is_not_found, item, url};
use feedstone_core::opml::{self, MAX_FILE, OpmlError};
use feedstone_core::search::Query;
use feedstone_core::store::{
    Added, Failing, FeedError, FetchState, NewFeed, Node, Outline, RemovedFolder, StoreError,
};
use jiff::Timestamp;
use rusqlite::params;
use uuid::Uuid;

/// Folders with what is inside them, such as `A(one B(two)) three`.
fn text(nodes: &[Node], names: &HashMap<Uuid, String>) -> String {
    let all: Vec<_> = nodes
        .iter()
        .map(|node| match node {
            Node::Folder { name, children, .. } => format!("{name}({})", text(children, names)),
            Node::Feed { feed_id, .. } => names[feed_id].clone(),
        })
        .collect();
    all.join(" ")
}

fn walk<'a>(nodes: &'a [Node], see: &mut impl FnMut(&'a Node)) {
    for node in nodes {
        see(node);
        if let Node::Folder { children, .. } = node {
            walk(children, see);
        }
    }
}

fn is_not_allowed<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    assert!(matches!(result, Err(StoreError::NotAllowed)), "{result:?}");
}

impl TestStore {
    fn shown(&self) -> String {
        let infos = self.store.feed_infos().unwrap();
        let names = infos.into_iter().map(|info| (info.feed.id, info.title));
        text(&self.store.tree().unwrap(), &names.collect())
    }

    /// The ID of the folder with this name, or of the first place of the feed with it.
    fn id(&self, name: &str) -> Uuid {
        self.ids(name)[0]
    }

    fn ids(&self, name: &str) -> Vec<Uuid> {
        let infos = self.store.feed_infos().unwrap();
        let named = infos.iter().filter(|info| info.title == name);
        let named: HashSet<_> = named.map(|info| info.feed.id).collect();
        let mut found = vec![];
        walk(&self.store.tree().unwrap(), &mut |node| match node {
            Node::Folder { id, name: own, .. } if own == name => found.push(*id),
            Node::Feed { id, feed_id } if named.contains(feed_id) => found.push(*id),
            _ => {}
        });
        found
    }

    fn feed_id(&self, name: &str) -> Uuid {
        let infos = self.store.feed_infos().unwrap();
        infos
            .iter()
            .find(|info| info.title == name)
            .unwrap()
            .feed
            .id
    }

    fn folder(&self, parent: Option<Uuid>, name: &str) -> Uuid {
        self.store.create_folder(parent, name).unwrap()
    }

    fn import(&self, body: &str) -> Added {
        self.store.add_outlines(&outlines(body)).unwrap()
    }

    fn export(&self) -> Vec<Outline> {
        self.store.export(true).unwrap().0
    }

    /// What is stored about folders and places, to see that nothing changed.
    fn rows(&self) -> Vec<String> {
        let conn = self.sql();
        let sql = "SELECT json_array(hex(id), hex(parent_id), name, position, updated_at, deleted_at)
                FROM folder
            UNION ALL
            SELECT json_array(hex(id), hex(folder_id), hex(feed_id), position, updated_at, deleted_at)
                FROM folder_feed
            ORDER BY 1";
        let mut statement = conn.prepare(sql).unwrap();
        let rows = statement.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn add_folder_row(&self, id: Uuid, parent: Option<Uuid>, name: &str, position: &str) {
        // Sync may bring a folder before its parent.
        let conn = self.sql();
        conn.pragma_update(None, "foreign_keys", false).unwrap();
        let sql = "INSERT INTO folder (id, parent_id, name, position, updated_at, device_id)
            VALUES (?1, ?2, ?3, ?4, '', x'01')";
        let parent = parent.map(Uuid::into_bytes);
        conn.execute(sql, params![id.as_bytes(), parent, name, position])
            .unwrap();
    }

    fn add_place_row(&self, id: &[u8], folder: Option<Uuid>, feed: Uuid, position: &str) {
        let sql =
            "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
            VALUES (?1, ?2, ?3, ?4, '', x'01')";
        let folder = folder.map(Uuid::into_bytes);
        self.sql()
            .execute(sql, params![id, folder, feed.as_bytes(), position])
            .unwrap();
    }

    fn removed(&self, name: &str) -> RemovedFolder {
        self.store.remove_folder(self.id(name)).unwrap()
    }
}

fn outlines(body: &str) -> Vec<Outline> {
    let file = format!("<opml version='2.0'><body>{body}</body></opml>");
    let import = opml::read(file.as_bytes()).unwrap();
    assert_eq!(import.skipped, 0);
    import.outlines
}

/// A feed in a file, called by its name.
fn line(name: &str) -> String {
    format!("<outline text='{name}' xmlUrl='https://{name}.example/feed'/>")
}

fn inside(name: &str, body: &str) -> String {
    format!("<outline text='{name}'>{body}</outline>")
}

/// `A(a b B(c)) d`, with a second place for `a` in `B`.
fn library() -> TestStore {
    let t = TestStore::new();
    let inner = inside("B", &(line("c") + &line("a")));
    t.import(&(inside("A", &(line("a") + &line("b") + &inner)) + &line("d")));
    assert_eq!(t.shown(), "A(a b B(c a)) d");
    t
}

// OPML

#[test]
fn an_import_is_exported_as_it_was() {
    let deep = inside(
        "1",
        &inside("2", &inside("3", &inside("4", &inside("5", &line("x"))))),
    );
    let body = [
        line("a"),
        inside(
            "Same",
            &(line("b") + &inside("Same", &line("a")) + &line("c")),
        ),
        deep,
        line("d"),
        inside("Same", &line("a")),
        inside("", &line("e")),
        inside("Empty", ""),
        "<outline xmlUrl='https://nameless.example/feed'/>".to_owned(),
        "<outline text=' Site ' xmlUrl='https://f.example/feed' htmlUrl='https://f.example/'/>"
            .to_owned(),
    ]
    .concat();
    let expected = outlines(&body);
    let t = TestStore::new();
    let added = t.store.add_outlines(&expected).unwrap();
    assert_eq!(
        added,
        Added {
            added: 8,
            present: 0
        }
    );
    assert_eq!(t.export(), expected);
    let file = opml::write(&t.export());
    assert_eq!(opml::read(file.as_bytes()).unwrap().outlines, expected);

    // The titles of the feeds change nothing where the file has a name.
    for info in t.store.feed_infos().unwrap() {
        let site = url("https://site.example/");
        t.store
            .fill_feed(info.feed.id, "Own title", Some(&site))
            .unwrap();
    }
    let named = |outlines: &[Outline]| {
        let all = format!("{outlines:?}");
        (
            all.matches("Own title").count(),
            all.replace("Own title", ""),
        )
    };
    let (titles, rest) = named(&t.export());
    assert_eq!(titles, 1, "only the one without a name");
    assert_eq!(rest.replace("Some(\"\")", "None"), named(&expected).1);
}

#[test]
fn importing_a_file_twice_changes_nothing() {
    let t = TestStore::new();
    let same = inside("Same", &line("a")) + &inside("Same", &(line("b") + &line("a")));
    let body = same + &line("c") + &inside("", &inside("", &line("c")));
    assert_eq!(
        t.import(&body),
        Added {
            added: 3,
            present: 0
        }
    );
    let (rows, shown) = (t.rows(), t.shown());
    assert_eq!(
        t.import(&body),
        Added {
            added: 0,
            present: 3
        }
    );
    assert_eq!((t.rows(), t.shown()), (rows, shown));
}

#[test]
fn a_second_file_adds_to_the_folders_that_are_there() {
    let t = library();
    t.store.set_feed_name(t.feed_id("b"), Some("Mine")).unwrap();
    let more = inside("B", &(line("new") + &line("c"))) + &line("b") + &inside("C", &line("a"));
    let body = line("top") + &inside("A", &more) + &inside("A", &line("d"));
    assert_eq!(
        t.import(&body),
        Added {
            added: 2,
            present: 4
        }
    );
    // The second "A" of the file is no folder that was there.
    assert_eq!(t.shown(), "A(a Mine B(c a new) C(a)) d top A(d)");
}

#[test]
fn a_folder_matches_only_one_with_exactly_its_name_in_its_place() {
    let t = library();
    t.import(&(inside("B", &line("x")) + &inside("a", "") + &inside("A ", "")));
    assert_eq!(t.shown(), "A(a b B(c a)) d B(x) a() A ()");
}

#[test]
fn a_feed_without_a_place_keeps_the_one_at_the_top_level() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    assert_eq!(
        t.import(&inside("F", &line("a"))),
        Added {
            added: 0,
            present: 1
        }
    );
    assert_eq!(t.shown(), "a F(a)");
    assert_eq!(t.id("a"), feed);
}

#[test]
fn a_removed_feed_comes_back_only_at_the_places_of_the_file() {
    let t = library();
    let feed = t.feed_id("a");
    let state = FetchState {
        etag: Some("old".into()),
        next_at: Some(Timestamp::now() + Duration::from_secs(9_000)),
        ..FetchState::default()
    };
    t.store.set_fetch_state(feed, &state).unwrap();
    t.store.set_feed_important(feed, true).unwrap();
    t.store.set_feed_private(feed, true).unwrap();
    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.store.unread().unwrap().unchecked, 3);

    assert_eq!(
        t.import(&inside("New", &line("a"))),
        Added {
            added: 1,
            present: 0
        }
    );
    assert_eq!(t.shown(), "A(b B(c)) d New(a)");
    assert_eq!(t.feed_id("a"), feed);
    assert_eq!(t.store.fetch_state(feed).unwrap(), FetchState::default());
    assert_eq!(t.store.unread().unwrap().unchecked, 4);
    // Only "private" stays: forgetting it would show the address to others.
    let info = t.info(feed);
    assert_eq!((info.important, info.private), (false, true));
}

/// With all that was counted, and what would let a new owner of its address say that nothing changed.
fn stop(t: &TestStore, feed: Uuid) -> FetchState {
    let state = FetchState {
        etag: Some("old".into()),
        last_modified: Some("yesterday".into()),
        next_at: Some(Timestamp::now() + Duration::from_secs(9_000)),
        failures: 12,
        last_error: Some(FeedError::Gone),
        failing: Failing {
            since: Some(days_ago(40)),
            days: 12,
            gone_days: 3,
            counted_at: Some(days_ago(1)),
        },
        stopped_at: Some(days_ago(3)),
        ..FetchState::default()
    };
    t.store.set_fetch_state(feed, &state).unwrap();
    state
}

fn starts_anew(t: &TestStore, feed: Uuid) {
    let state = t.store.fetch_state(feed).unwrap();
    assert_eq!((state.failing, state.stopped_at), Default::default());
    assert_eq!(
        (state.next_at, state.etag, state.last_modified),
        Default::default()
    );
    assert_eq!(t.info(feed).stopped, None);
}

#[test]
fn a_stopped_feed_that_is_followed_again_starts_anew() {
    let t = library();
    let feed = t.feed_id("a");
    let link = t.info(feed).feed.url;
    for is_removed in [true, false] {
        for is_import in [true, false] {
            stop(&t, feed);
            if is_removed {
                t.store.remove_feed(feed).unwrap();
            }
            if is_import {
                t.import(&line("a"));
            } else {
                assert_eq!(t.store.add_feed(&link, "a", None).unwrap(), feed);
            }
            starts_anew(&t, feed);
        }
    }
}

/// Its address may have another owner by now, and the icon is that of the site.
#[test]
fn a_stopped_feed_that_is_followed_again_keeps_only_a_site_that_is_named_now() {
    let site = |name: &str| url(&format!("https://{name}.example/"));
    let (old, new) = (site("old"), site("new"));
    for is_stopped in [true, false] {
        for is_removed in [true, false] {
            for is_import in [true, false] {
                for named in [None, Some(&new)] {
                    let t = TestStore::new();
                    let link = url("https://a.example/feed");
                    let feed = t.store.add_feed(&link, "a", Some(&old)).unwrap();
                    if is_stopped {
                        stop(&t, feed);
                    } else {
                        // Only a pause.
                        let paused = FetchState {
                            failures: 3,
                            last_error: Some(FeedError::Server),
                            paused_until: Some(Timestamp::now() + Duration::from_secs(9_000)),
                            ..FetchState::default()
                        };
                        t.store.set_fetch_state(feed, &paused).unwrap();
                    }
                    if is_removed {
                        t.store.remove_feed(feed).unwrap();
                    }
                    if is_import {
                        let line = Outline::Feed(NewFeed {
                            url: link,
                            name: None,
                            site: named.cloned(),
                        });
                        t.store.add_outlines(&[line]).unwrap();
                    } else {
                        t.store.add_feed(&link, "a", named).unwrap();
                    }
                    let expected = if is_stopped {
                        named
                    } else if is_import {
                        // It changes nothing that is known and may still be right.
                        Some(&old)
                    } else {
                        named.or(Some(&old))
                    };
                    assert_eq!(
                        t.info(feed).site.as_ref(),
                        expected,
                        "stopped {is_stopped}, removed {is_removed}, import {is_import}, {named:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn undo_brings_a_stopped_feed_back_as_it_was() {
    let t = library();
    let feed = t.feed_id("a");
    let state = stop(&t, feed);
    t.store.remove_feed(feed).unwrap();
    t.store.restore_feed(feed).unwrap();
    assert_eq!(t.store.fetch_state(feed).unwrap(), state);
    assert!(t.info(feed).stopped.is_some());
}

/// Importing a file each day must not ask all feeds again, nor take back the days that were counted.
#[test]
fn a_feed_that_only_fails_stays_as_it_is_when_it_is_imported_again() {
    let t = library();
    let feed = t.feed_id("a");
    let state = FetchState {
        stopped_at: None,
        ..stop(&t, feed)
    };
    t.store.set_fetch_state(feed, &state).unwrap();
    t.import(&line("a"));
    assert_eq!(t.store.fetch_state(feed).unwrap(), state);
}

#[test]
fn an_imported_feed_is_asked_at_once() {
    let t = library();
    for feed in t.store.feeds().unwrap() {
        assert_eq!(t.store.fetch_state(feed.id).unwrap().next_at, None);
        assert_eq!(feed.title, "", "the feed gives its own title later");
    }
}

/// Its articles are still there, and are found by the name that it has now.
#[test]
fn a_feed_that_comes_back_is_found_by_its_new_name() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    let article = t.created(item(feed, "one"));
    while t.store.catch_up(100).unwrap() {}
    t.store.remove_feed(feed).unwrap();
    t.import("<outline text='Lighthouse' xmlUrl='https://a.example/feed'/>");
    while t.store.catch_up(100).unwrap() {}
    let found = t
        .store
        .search(&Query::parse("lighthouse").unwrap(), None)
        .unwrap();
    assert_eq!(
        found.items.iter().map(|item| item.id).collect::<Vec<_>>(),
        [article]
    );
}

/// Outlines may come from elsewhere than a file.
#[test]
fn outlines_are_cleaned_like_those_of_a_file() {
    let t = TestStore::new();
    let feed = |link: &str, site: &str| {
        Outline::Feed(NewFeed {
            url: url(link),
            name: Some("a\u{202e}\nb".into()),
            site: Some(url(site)),
        })
    };
    let folder = Outline::Folder {
        name: "x".repeat(600),
        children: vec![
            feed("https://a.example/feed", "http://a.example/feed/"),
            feed("https://b.example/feed", "https://b.example/?token=secret"),
            feed("https://c.example/feed", "https://me:pass@c.example/"),
        ],
    };
    t.store.add_outlines(&[folder]).unwrap();
    let infos = t.store.feed_infos().unwrap();
    let sites: Vec<_> = infos.iter().map(|info| info.site.clone()).collect();
    assert_eq!(sites, [None, None, Some(url("https://c.example/"))]);
    assert!(infos.iter().all(|info| info.title == "a b"));
    assert_eq!(t.shown(), format!("{}(a b a b a b)", "x".repeat(500)));
}

#[test]
fn outlines_below_the_last_level_are_refused_as_a_whole() {
    let t = TestStore::new();
    let nested = |levels: usize| {
        (0..levels).fold(vec![], |children, _| {
            let name = "F".into();
            vec![Outline::Folder { name, children }]
        })
    };
    is_not_allowed(t.store.add_outlines(&nested(33)));
    assert!(t.rows().is_empty());
    t.store.add_outlines(&nested(32)).unwrap();
    assert_eq!(t.export(), nested(32));
}

#[test]
fn a_large_import_is_quick_and_keeps_its_order() {
    let t = TestStore::new();
    let folders: Vec<_> = (0..300)
        .map(|n| {
            let feeds = (0..7).map(|k| line(&format!("f{}", n * 7 + k)));
            inside(&format!("F{n}"), &feeds.collect::<String>())
        })
        .collect();
    let expected = outlines(&folders.concat());
    let start = std::time::Instant::now();
    assert_eq!(t.store.add_outlines(&expected).unwrap().added, 2_100);
    println!("import: {:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_secs(20));
    assert_eq!(t.export(), expected);
}

/// The app can tell by the length of the text. Nothing is left out: another reader may take it.
#[test]
fn several_imports_can_give_an_export_that_is_too_large_to_read() {
    let t = TestStore::new();
    let name = "x".repeat(500);
    let feed = format!("<outline text='{name}' xmlUrl='https://a.example/feed'/>");
    for file in 0..2 {
        let folders = (0..2_400).map(|n| inside(&format!("{file} {n}"), &feed));
        t.import(&folders.collect::<String>());
    }
    let file = opml::write(&t.export());
    assert!(file.len() > MAX_FILE);
    assert_eq!(opml::read(file.as_bytes()), Err(OpmlError::TooLarge));
    assert_eq!(file.matches("xmlUrl").count(), 4_800);
}

// Private feeds in exports

#[test]
fn private_feeds_are_exported_only_when_asked() {
    let t = TestStore::new();
    let secret = |link: &str| format!("<outline text='S' xmlUrl='{link}'/>");
    let tokens = [
        "https://paid.example/feed?token=SECRET",
        "https://me:SECRET@login.example/feed",
        "https://part.example/private/SECRET",
        "https://long.example/SECRETa1b2c3d4e5f6a7b8c9",
    ];
    let inner = inside("Paid", &tokens.map(secret).concat());
    // One of them stands in two folders, and counts once.
    t.import(
        &(line("open")
            + &line("marked")
            + &inside("Mixed", &(line("b") + &inner))
            + &secret(tokens[0])),
    );
    t.store.set_feed_private(t.feed_id("marked"), true).unwrap();
    // One that is gone is in no export, and is not counted.
    t.import(&secret("https://gone.example/feed?token=SECRET"));
    let gone = t.store.feed_infos().unwrap().last().unwrap().feed.id;
    t.store.remove_feed(gone).unwrap();

    let (shared, left_out) = t.store.export(false).unwrap();
    assert_eq!(left_out, 5);
    let expected = outlines(&(line("open") + &inside("Mixed", &(line("b") + &inside("Paid", "")))));
    assert_eq!(shared, expected);
    let file = opml::write(&shared);
    for word in ["SECRET", "marked", "paid.example", "gone"] {
        assert!(!file.contains(word), "{word}");
    }

    let (all, left_out) = t.store.export(true).unwrap();
    assert_eq!(left_out, 0);
    let file = opml::write(&all);
    assert_eq!(file.matches("SECRET").count(), 5);
    assert!(file.contains("marked") && !file.contains("gone"));
}

/// The user's word counts for more than how an address looks, both ways.
#[test]
fn a_choice_about_private_decides_about_the_export() {
    let t = TestStore::new();
    t.import("<outline text='S' xmlUrl='https://a.example/feed?token=x'/>");
    let feed = t.feed_id("S");
    assert_eq!(t.store.export(false).unwrap(), (vec![], 1));
    t.store.set_feed_private(feed, false).unwrap();
    assert_eq!(t.store.export(false).unwrap().1, 0);
    // A damaged choice is none.
    t.change("UPDATE subscription SET private = 9e9");
    assert_eq!(t.store.export(false).unwrap(), (vec![], 1));
}

/// Until the two are merged, both have the address that the user called private.
#[test]
fn another_spelling_of_a_private_feed_is_private_in_an_export() {
    let club = "https://club.example/feed";
    for (other, is_shared) in [
        ("http://club.example/feed", false),
        ("https://club.example/feed/", false),
        ("https://club.example/feed#x", false),
        ("https://club.example/feed?", false),
        ("https://club.example/feed//", false),
        ("https://club.example/feed?utm_source=rss", false),
        ("https://www.club.example/feed", false),
        ("https://club.example/feed?a=1", true),
        ("https://club.example/other", true),
        ("https://club.example:8443/feed", true),
        ("https://other.example/feed", true),
    ] {
        for (private, open) in [(club, other), (other, club)] {
            let t = TestStore::new();
            let private = t.store.add_feed(&url(private), "Private", None).unwrap();
            t.store.set_feed_private(private, true).unwrap();
            let open = t.store.add_feed(&url(open), "Open", None).unwrap();
            // The user's word about one is not one about the other.
            t.store.set_feed_private(open, false).unwrap();
            let (outlines, left_out) = t.store.export(false).unwrap();
            assert_eq!(outlines.len(), usize::from(is_shared), "{other}");
            assert_eq!(left_out, 2 - u32::from(is_shared), "{other}");
            assert_eq!(t.store.export(true).unwrap().0.len(), 2);
            // One that is removed is not counted, and still has the same address.
            t.store.remove_feed(private).unwrap();
            let (outlines, left_out) = t.store.export(false).unwrap();
            assert_eq!(outlines.len(), usize::from(is_shared), "{other}");
            assert_eq!(left_out, 1 - u32::from(is_shared), "{other}");
        }
    }
}

/// Only the user takes a mark away, and only from what nobody can see any more.
#[test]
fn a_feed_that_is_not_private_takes_the_mark_from_removed_spellings() {
    let secret = "https://club.example/feed?token=x";
    for (old, new) in [
        ("http://club.example/feed", "https://club.example/feed"),
        ("https://club.example/feed/", "https://club.example/feed"),
        (
            "https://www.club.example/feed?utm_source=rss",
            "https://club.example/feed",
        ),
        // These are private without a mark.
        ("http://club.example/feed?token=x", secret),
        (
            "https://me:pw@club.example/feed",
            "https://club.example/feed",
        ),
    ] {
        let t = TestStore::new();
        let add = |link: &str| t.store.add_feed(&url(link), "Club", None).unwrap();
        let is_out = || t.store.export(false).unwrap() == (vec![], 1);
        let removed = add(old);
        t.store.set_feed_private(removed, true).unwrap();
        let other = add("https://club.example/other");
        t.store.set_feed_private(other, true).unwrap();
        for feed in [removed, other] {
            t.store.remove_feed(feed).unwrap();
        }
        let feed = add(new);
        assert!(is_out());
        // Neither an import nor a mark does it.
        t.import(&format!("<outline text='Club' xmlUrl='{new}'/>"));
        assert!(is_out());
        t.store.set_feed_private(feed, true).unwrap();
        assert!(is_out());
        t.store.set_feed_private(feed, false).unwrap();
        let (shared, left_out) = t.store.export(false).unwrap();
        assert_eq!((shared.len(), left_out), (1, 0), "{old}");
        // Another address keeps its mark.
        add("https://club.example/other");
        assert!(t.info(other).private);
    }
}

/// Or a file could keep a feed of the user out of every export, without a word.
#[test]
fn a_login_without_a_mark_keeps_out_only_its_own_feed() {
    let (open, login) = ("https://open.example/feed", "https://x:y@open.example/feed");
    let t = TestStore::new();
    let feed = t.store.add_feed(&url(open), "Open", None).unwrap();
    t.import(&format!("<outline text='X' xmlUrl='{login}'/>"));
    let only_open = || {
        let (shared, left_out) = t.store.export(false).unwrap();
        let file = opml::write(&shared);
        assert!(file.contains(open) && !file.contains("x:y"), "{file}");
        left_out
    };
    assert_eq!(only_open(), 1);
    let imported = t.feed_id("X");
    t.store.remove_feed(imported).unwrap();
    assert_eq!(only_open(), 0);
    t.store.set_feed_private(feed, false).unwrap();
    t.store.restore_feed(imported).unwrap();
    assert!(t.info(imported).private, "nobody spoke about this one");
    // With a mark, or with a secret that is not in the login, it is as with any other.
    t.store.set_feed_private(imported, true).unwrap();
    assert_eq!(t.store.export(false).unwrap(), (vec![], 2));
    t.store.remove_feed(imported).unwrap();
    assert_eq!(t.store.export(false).unwrap(), (vec![], 1));
    t.store.set_feed_private(feed, false).unwrap();
    assert_eq!(only_open(), 0);

    let t = TestStore::new();
    let open = t
        .store
        .add_feed(&url("https://a.example/feed?token=x"), "A", None);
    t.store.set_feed_private(open.unwrap(), false).unwrap();
    t.import("<outline text='B' xmlUrl='https://x:y@a.example/feed?token=x'/>");
    assert_eq!(t.store.export(false).unwrap(), (vec![], 2));
}

/// The same with a secret in a parameter that does not count when addresses are compared.
#[test]
fn a_tracking_parameter_without_a_mark_keeps_out_only_its_own_feed() {
    let open = "https://open.example/feed";
    for (query, parameter) in [
        ("", "utm_token=x"),
        ("", "utm_key=1"),
        ("?a=1", "a=1&UTM_secret=x"),
    ] {
        let t = TestStore::new();
        let own = format!("{open}{query}");
        t.store.add_feed(&url(&own), "Open", None).unwrap();
        let imported = format!("{open}?{parameter}").replace('&', "&amp;");
        t.import(&format!("<outline text='X' xmlUrl='{imported}'/>"));
        let (shared, left_out) = t.store.export(false).unwrap();
        let file = opml::write(&shared);
        assert!(file.contains(&own) && left_out == 1, "{parameter}: {file}");
        assert!(!file.to_lowercase().contains("utm_"), "{file}");
        // With a mark it is as with any other.
        t.store.set_feed_private(t.feed_id("X"), true).unwrap();
        assert_eq!(t.store.export(false).unwrap(), (vec![], 2), "{parameter}");
    }
}

/// Not only as the address of a feed.
#[test]
fn a_private_address_does_not_leave_as_something_else() {
    let marked = "https://club.example/feed";
    let hidden = [
        marked,
        "http://www.club.example/feed/?utm_source=rss",
        "feed:https://club.example/feed",
        "club.example/feed",
        "http://192.168.1.20/x",
        "http://[::1]:8080/",
        "http://nas.local:8080/",
        "//localhost/x",
        // The user allowed this one for a feed.
        "http://nas.lan:8080/other",
        // Private by itself, and removed.
        "https://gone.example/feed",
    ];
    // Ordinary names, though some could be read as an address at home.
    let shown = [
        "Club",
        "club.example",
        "10",
        "2026",
        "127.1",
        "localhost",
        "https://club.example/",
        "nas.lan",
    ];
    let t = TestStore::new();
    let club = t.store.add_feed(&url(marked), "Club", None).unwrap();
    let gone = t
        .store
        .add_feed(&url("https://gone.example/feed"), "Gone", None)
        .unwrap();
    for feed in [club, gone] {
        t.store.set_feed_private(feed, true).unwrap();
    }
    t.store.remove_feed(gone).unwrap();
    let nas = t
        .store
        .add_feed(&url("http://nas.lan:8080/feed"), "Nas", None)
        .unwrap();
    t.store.allow_host(nas, "nas.lan", 8080).unwrap();
    let names = [&hidden[..], &shown[..]].concat();
    for (n, name) in names.iter().enumerate() {
        let site = ::url::Url::parse(name).ok().filter(|site| site.has_host());
        let link = url(&format!("https://open{n}.example/feed"));
        let feed = t.store.add_feed(&link, name, site.as_ref()).unwrap();
        let folder = t.folder(None, name);
        t.store.move_node(feed, Some(folder), None).unwrap();
        // The next name is used, when the first one must not be seen.
        let link = url(&format!("https://named{n}.example/feed"));
        let feed = t.store.add_feed(&link, "Its title", None).unwrap();
        t.store.set_feed_name(feed, Some(name)).unwrap();
        t.store.move_node(feed, Some(folder), None).unwrap();
    }

    let (outlines, left_out) = t.store.export(false).unwrap();
    assert_eq!((outlines.len(), left_out), (names.len(), 2));
    for (n, (own, outline)) in names.iter().zip(&outlines).enumerate() {
        let Outline::Folder { name, children } = outline else {
            panic!("{outline:?}");
        };
        let [Outline::Feed(open), Outline::Feed(named)] = &children[..] else {
            panic!("{children:?}");
        };
        if n < hidden.len() {
            assert_eq!(
                (&**name, &open.name, &open.site),
                ("", &None, &None),
                "{own}"
            );
            assert_eq!(named.name.as_deref(), Some("Its title"), "{own}");
        } else {
            assert_eq!(
                (name, &open.name),
                (&(*own).to_owned(), &Some((*own).into()))
            );
            assert_eq!(open.site.is_some(), own.contains("//"), "{own}");
            assert_eq!(&named.name, &open.name);
        }
    }
    // With the private feeds in it, there is nothing to hide any more.
    let file = opml::write(&t.export());
    for address in hidden
        .into_iter()
        .filter(|address| address.starts_with("http"))
    {
        assert!(file.matches(address).count() > 1, "{address}");
    }
}

/// Names without a scheme, such as those that an import gives. Most look like addresses only by chance.
#[test]
fn a_secret_does_not_leave_in_a_name_without_a_scheme() {
    let open = "https://open.example/feed";
    let secrets = [
        "open.example/feed?utm_token=SEKRET",
        "open.example/feed?utm_key=SEKRET",
        "OPEN.example/feed/?UTM_Secret=SEKRET",
        "www.open.example/feed?utm_source=x&utm_auth=SEKRET",
        "feed:open.example/feed?utm_token=SEKRET#top",
        "me:SEKRET@open.example/feed",
        "SEKRET@open.example/feed",
        "me:SEKRET@open.example/feed?utm_token=SEKRET",
    ];
    let shown = [
        "open.example/feed",
        "open.example/feed?utm_source=x",
        "me@home",
        "me@open.example",
        "token=x",
        "Private",
    ];
    for name in [&secrets[..], &shown[..]].concat() {
        let is_secret = name.contains("SEKRET");
        // The feed with the secret is there, was removed, or never was.
        let states: &[&str] = match is_secret {
            true => &["followed", "removed", "unknown"],
            false => &["unknown"],
        };
        for &state in states {
            let t = TestStore::new();
            let add = |link: &str, title: &str| t.store.add_feed(&url(link), title, None).unwrap();
            // The open feed has that name too: a spelling of its own address is never shown for it.
            let feed = add(open, name);
            let other = add("https://other.example/feed", "Other");
            t.store.set_feed_name(other, Some(name)).unwrap();
            let folder = t.folder(None, name);
            t.store.move_node(other, Some(folder), None).unwrap();
            if state != "unknown" {
                let link = format!("https://{}", name.trim_start_matches("feed:"));
                let private = add(&link, "Secret");
                assert_ne!(private, feed);
                if state == "removed" {
                    t.store.remove_feed(private).unwrap();
                }
            }
            let (shared, left_out) = t.store.export(false).unwrap();
            let file = opml::write(&shared);
            let case = format!("{name}, {state}: {file}");
            assert_eq!(left_out, u32::from(state == "followed"), "{case}");
            assert!(
                file.contains(open) && file.contains("other.example"),
                "{case}"
            );
            assert!(!file.contains("SEKRET"), "{case}");
            let names = file.matches(&format!("\"{name}\"")).count();
            assert_eq!(names > 0, !is_secret, "{case}");
        }
    }
}

/// The user allowed that host because it is on the home network.
#[test]
fn a_feed_on_an_allowed_host_is_in_no_export() {
    let t = TestStore::new();
    let feed = t
        .store
        .add_feed(&url("http://nas.lan/feed"), "Nas", None)
        .unwrap();
    assert_eq!(t.store.export(false).unwrap().1, 0);
    t.store.allow_host(feed, "nas.lan", 80).unwrap();
    assert_eq!(t.store.export(false).unwrap(), (vec![], 1));
    t.store.set_feed_private(feed, false).unwrap();
    assert_eq!(t.store.export(false).unwrap(), (vec![], 1));
    assert!(t.info(feed).at_home);
    assert_eq!(t.store.export(true).unwrap().0.len(), 1);
    // It is the same machine for another feed.
    let other = url("http://nas.lan/other");
    let other = t.store.add_feed(&other, "Other", None).unwrap();
    assert_eq!(t.store.export(false).unwrap(), (vec![], 2));
    assert!(t.info(other).at_home);
}

#[test]
fn a_followed_spelling_keeps_its_own_mark() {
    let t = TestStore::new();
    let (old, new) = ("http://club.example/feed", "https://club.example/feed");
    let marked = t.store.add_feed(&url(old), "Old", None).unwrap();
    t.store.set_feed_private(marked, true).unwrap();
    let feed = t.store.add_feed(&url(new), "New", None).unwrap();
    t.store.set_feed_private(feed, false).unwrap();
    assert!(t.info(marked).private);
    assert_eq!(t.store.export(false).unwrap(), (vec![], 2));
    // The merge keeps it for the one that stays, whatever was chosen there.
    t.store.settle_address(marked, &url(new)).unwrap();
    assert!(t.info(feed).private);
    assert_eq!(t.store.export(false).unwrap(), (vec![], 1));
    // One word is then enough for both.
    t.store.set_feed_private(feed, false).unwrap();
    assert_eq!(t.store.export(false).unwrap().1, 0);
    // A removed feed takes no word, and changes nothing elsewhere.
    t.store.set_feed_private(feed, true).unwrap();
    t.store.remove_feed(feed).unwrap();
    is_not_found(t.store.set_feed_private(feed, false));
    t.store.restore_feed(feed).unwrap();
    assert!(t.info(feed).private);
}

/// The site answered from the other address, about which the user said nothing.
#[test]
fn a_private_feed_stays_out_of_exports_when_its_addresses_merge() {
    let (old, new) = ("http://club.example/feed", "https://club.example/feed/");
    for is_followed in [true, false] {
        let t = TestStore::new();
        let marked = t.store.add_feed(&url(old), "Club", None).unwrap();
        t.store.set_feed_private(marked, true).unwrap();
        // Its old address is the name of a folder, and does not leave as that either.
        t.folder(None, old);
        if is_followed {
            t.store.add_feed(&url(new), "Club", None).unwrap();
        }
        t.created(item(marked, "one"));
        let stays = t.store.settle_address(marked, &url(new)).unwrap();
        assert_eq!(stays != marked, is_followed);
        assert_eq!(t.store.feed(stays).unwrap().unwrap().url, url(new));
        assert!(t.info(stays).private);
        let is_out = |left_out| {
            let (shared, count) = t.store.export(false).unwrap();
            assert!(!opml::write(&shared).contains("club.example"));
            assert_eq!(count, left_out);
        };
        is_out(1);
        // Followed again at the old address, it is the same feed.
        t.store.add_feed(&url(old), "Club", None).unwrap();
        is_out(2);
        t.store.remove_feed(stays).unwrap();
        is_out(1);
    }
}

#[test]
fn a_private_feed_that_comes_back_is_private_still() {
    let link = url("https://a.example/feed");
    for by_hand in [true, false] {
        let t = TestStore::new();
        let feed = t.new_feed("a");
        let come_back = || {
            t.store.remove_feed(feed).unwrap();
            if by_hand {
                t.store.add_feed(&link, "a", None).unwrap();
            } else {
                t.import(&line("a"));
            }
            t.info(feed).private
        };
        t.store.set_feed_private(feed, true).unwrap();
        assert!(come_back() && come_back());
        assert_eq!(t.store.export(false).unwrap(), (vec![], 1));
        t.store.set_feed_private(feed, false).unwrap();
        assert!(!come_back());
        assert_eq!(t.store.export(false).unwrap().1, 0);
    }
    // That one with a token is not private was a choice too, and starts anew.
    let t = TestStore::new();
    let link = url("https://a.example/feed?token=x");
    let feed = t.store.add_feed(&link, "a", None).unwrap();
    t.store.set_feed_private(feed, false).unwrap();
    t.store.remove_feed(feed).unwrap();
    t.store.add_feed(&link, "a", None).unwrap();
    assert!(t.info(feed).private);
}

#[test]
fn an_address_at_home_is_in_no_export() {
    for (host, is_shared) in [
        ("192.168.1.20:8080", false),
        ("10.0.0.1", false),
        ("127.0.0.1:3000", false),
        // The same one in the short form.
        ("127.1", false),
        ("169.254.1.1", false),
        ("[::1]:8080", false),
        ("[fd00::1]", false),
        ("[::ffff:192.168.1.20]", false),
        ("1.1.1.1", true),
        ("[2606:4700::1111]", true),
        ("localhost:3000", false),
        ("LOCALHOST.", false),
        ("app.localhost", false),
        ("nas.local:8080", false),
        ("nas.local.", false),
        ("home.example", true),
        // Only DNS could tell.
        ("nas.lan", true),
        ("notlocalhost", true),
        ("local", true),
        ("local.example", true),
        ("localhost.example", true),
    ] {
        let t = TestStore::new();
        let link = url(&format!("http://{host}/feed"));
        let feed = t.store.add_feed(&link, "Home", None).unwrap();
        for _ in 0..2 {
            let (outlines, left_out) = t.store.export(false).unwrap();
            assert_eq!(outlines.len(), usize::from(is_shared), "{host}");
            assert_eq!(left_out, u32::from(!is_shared), "{host}");
            // So the list of feeds can say which one that is.
            assert_eq!(t.info(feed).at_home, !is_shared, "{host}");
            // The app never showed it as private, so this is no word about that.
            t.store.set_feed_private(feed, false).unwrap();
        }
        assert_eq!(t.store.export(true).unwrap().0.len(), 1);
    }
}

/// The same names as `opml::read` leaves out, so that a file gives back what it was made from.
#[test]
fn an_export_has_no_secret_in_a_name() {
    let t = TestStore::new();
    let feed = |link: &str, title: &str| t.store.add_feed(&url(link), title, None).unwrap();
    feed(
        "https://p.example/feed",
        "https://p.example/feed?token=SECRET",
    );
    feed("https://q.example/SECRET", "http://q.example/SECRET/");
    let named = feed("https://r.example/feed", "Its title");
    let name = Some("https://me:SECRET@r.example/");
    t.store.set_feed_name(named, name).unwrap();
    let folder = t.folder(None, "https://me:SECRET@x.example/");
    t.store.move_node(named, Some(folder), None).unwrap();

    let (shared, _) = t.store.export(false).unwrap();
    let file = opml::write(&shared);
    // The only one left is the address itself, which does not look private.
    assert_eq!(file.matches("SECRET").count(), 1, "{file}");
    assert!(file.contains("Its title"), "{file}");
    assert_eq!(opml::read(file.as_bytes()).unwrap().outlines, shared);
}

/// As one may be stored that an older version of the app took from a feed. The UI gets none either.
#[test]
fn neither_an_export_nor_the_list_has_a_secret_in_a_site() {
    let t = TestStore::new();
    t.import(&(line("a") + &line("b") + &line("c") + &line("d")));
    for (feed, site) in [
        ("a", "https://a.example/?token=SECRET"),
        ("b", "https://me:SECRET@b.example/"),
        ("c", "https://c.example/"),
        ("d", "https://d.example/home#access_token=SECRET"),
    ] {
        let sql = "UPDATE feed SET site = ?2 WHERE url = ?1";
        let link = format!("https://{feed}.example/feed");
        assert_eq!(t.sql().execute(sql, [&*link, site]).unwrap(), 1);
    }
    let file = opml::write(&t.store.export(false).unwrap().0);
    assert!(!file.contains("SECRET"), "{file}");
    assert!(file.contains(r#"htmlUrl="https://b.example/""#), "{file}");
    assert!(file.contains(r#"htmlUrl="https://c.example/""#), "{file}");
    assert!(
        file.contains(r#"htmlUrl="https://d.example/home""#),
        "{file}"
    );
    let sites = ["a", "b", "c", "d"].map(|name| t.info(t.feed_id(name)).site);
    let shown = ["b.example/", "c.example/", "d.example/home"];
    let shown = shown.map(|site| Some(url(&format!("https://{site}"))));
    assert_eq!(sites[0], None);
    assert_eq!(sites[1..], shown);
}

#[test]
fn a_damaged_feed_does_not_stop_an_export() {
    let t = library();
    t.change("UPDATE feed SET url = 'SECRET' WHERE url LIKE '%//b.%'");
    let (left, _) = t.store.export(false).unwrap();
    assert_eq!(opml::write(&left).matches("xmlUrl").count(), 4);
}

// Changes

#[test]
fn a_new_folder_stands_at_the_end() {
    let t = library();
    let top = t.folder(None, " New\u{202e}\nname ");
    t.folder(Some(top), "Inner");
    t.folder(Some(t.id("B")), "Last");
    assert_eq!(t.shown(), "A(a b B(c a Last())) d New name(Inner())");
}

#[test]
fn the_name_of_a_folder_is_cleaned_and_never_empty() {
    let t = library();
    let folder = t.id("A");
    let rows = t.rows();
    for name in ["", "  ", "\n", "\u{200b}", "\u{202e} \u{2800}"] {
        is_not_allowed(t.store.create_folder(None, name));
        is_not_allowed(t.store.rename_folder(folder, name));
    }
    assert_eq!(t.rows(), rows);
    t.store
        .rename_folder(folder, &format!(" {}", "é".repeat(600)))
        .unwrap();
    assert_eq!(t.id(&"é".repeat(500)), folder);
    is_not_found(t.store.rename_folder(t.id("d"), "Name"));
    is_not_found(t.store.rename_folder(Uuid::now_v7(), "Name"));
}

/// Otherwise an export would change what the app shows.
#[test]
fn the_name_of_a_feed_is_cleaned_like_that_of_a_folder() {
    let t = library();
    let feed = t.feed_id("d");
    t.store
        .set_feed_name(feed, Some(" My\u{202e}\nfeed "))
        .unwrap();
    assert_eq!(t.info(feed).title, "My feed");
    t.store.set_feed_name(feed, Some("\u{200b}")).unwrap();
    assert!(!t.info(feed).named);
}

#[test]
fn a_node_moves_to_the_start_the_end_and_between_two() {
    let t = library();
    let moves = |name: &str, folder: Option<&str>, before: Option<&str>| {
        let (id, folder) = (t.id(name), folder.map(|name| t.id(name)));
        let before = before.map(|name| *t.ids(name).last().unwrap());
        t.store.move_node(id, folder, before).unwrap();
        assert!(t.ids(name).contains(&id), "the ID stays");
        t.shown()
    };
    assert_eq!(moves("d", None, Some("A")), "d A(a b B(c a))");
    assert_eq!(moves("d", None, None), "A(a b B(c a)) d");
    assert_eq!(moves("d", Some("B"), Some("a")), "A(a b B(c d a))");
    assert_eq!(moves("B", None, Some("A")), "B(c d a) A(a b)");
    assert_eq!(moves("b", Some("A"), None), "B(c d a) A(a b)");
    // Before itself is where it stands.
    assert_eq!(moves("d", Some("B"), Some("d")), "B(c d a) A(a b)");
    assert_eq!(moves("A", Some("B"), Some("c")), "B(A(a b) c d a)");
}

#[test]
fn a_move_changes_one_row() {
    let t = library();
    let changed = |change: &dyn Fn()| {
        let before: HashSet<_> = t.rows().into_iter().collect();
        change();
        t.rows().iter().filter(|row| !before.contains(*row)).count()
    };
    let (a, d) = (t.id("A"), t.id("d"));
    assert_eq!(changed(&|| t.store.move_node(d, None, Some(a)).unwrap()), 1);
    assert_eq!(
        changed(&|| t.store.move_node(d, Some(a), Some(t.id("b"))).unwrap()),
        1
    );
    // Between two with equal positions, the second one moves on as well.
    t.change("UPDATE folder_feed SET position = 'V'");
    // Those are in the order of their IDs.
    assert_eq!(t.shown(), "A(d a b B(c a))");
    let (c, b) = (t.id("c"), t.id("b"));
    assert_eq!(
        changed(&|| t.store.move_node(c, Some(a), Some(b)).unwrap()),
        2
    );
    assert_eq!(t.shown(), "A(d a c b B(a))");
}

#[test]
fn a_place_that_was_left_can_be_taken_again() {
    let t = library();
    let (feed, folder) = (t.id("d"), t.id("A"));
    for _ in 0..3 {
        t.store.move_node(feed, Some(folder), None).unwrap();
        assert_eq!(t.shown(), "A(a b B(c a) d)");
        t.store.move_node(feed, None, None).unwrap();
        assert_eq!(t.shown(), "A(a b B(c a)) d");
    }
    // Another one may stand there too, once it was removed.
    let place = t.ids("a")[1];
    t.store.remove_place(place).unwrap();
    t.store.move_node(t.id("a"), Some(t.id("B")), None).unwrap();
    assert_eq!(t.shown(), "A(b B(c a)) d");
}

#[test]
fn a_folder_never_moves_into_itself_or_below_the_last_level() {
    let t = library();
    let (a, b) = (t.id("A"), t.id("B"));
    let mut deep = t.folder(None, "1");
    let top = deep;
    for level in 2..=31 {
        deep = t.folder(Some(deep), &level.to_string());
    }
    let last = t.folder(Some(deep), "32");
    let rows = t.rows();
    is_not_allowed(t.store.move_node(a, Some(a), None));
    is_not_allowed(t.store.move_node(a, Some(b), None));
    is_not_allowed(t.store.move_node(top, Some(last), None));
    is_not_allowed(t.store.move_node(b, Some(last), None));
    // It fits, but not with the folder inside it.
    is_not_allowed(t.store.move_node(a, Some(deep), None));
    is_not_allowed(t.store.create_folder(Some(last), "33"));
    assert_eq!(t.rows(), rows);
    t.store.move_node(b, Some(deep), None).unwrap();
    t.store.move_node(t.id("d"), Some(last), None).unwrap();
}

#[test]
fn unknown_nodes_and_neighbours_are_not_found() {
    let t = library();
    let (a, b, d) = (t.id("A"), t.id("B"), t.id("d"));
    let rows = t.rows();
    let unknown = Uuid::now_v7();
    is_not_found(t.store.move_node(unknown, None, None));
    is_not_found(t.store.move_node(d, Some(unknown), None));
    is_not_found(t.store.move_node(d, Some(d), None));
    is_not_found(t.store.move_node(d, None, Some(unknown)));
    is_not_found(t.store.move_node(d, Some(b), Some(a)));
    is_not_found(t.store.create_folder(Some(unknown), "F"));
    is_not_found(t.store.create_folder(Some(d), "F"));
    is_not_found(t.store.remove_folder(d));
    is_not_found(t.store.remove_folder(unknown));
    is_not_found(t.store.remove_place(a));
    is_not_found(t.store.remove_place(unknown));
    assert_eq!(t.rows(), rows);
}

/// The place where it stands already is the one that stays, and the other comes back with its ID.
#[test]
fn a_feed_that_moves_to_where_it_stands_is_there_once() {
    let t = library();
    let [first, second] = t.ids("a")[..] else {
        panic!("two places are expected");
    };
    let folder = t.id("B");
    t.store
        .move_node(first, Some(folder), Some(t.id("c")))
        .unwrap();
    assert_eq!(t.shown(), "A(b B(c a)) d");
    assert_eq!(t.id("a"), second);
    // As Undo does.
    t.store
        .move_node(first, Some(t.id("A")), Some(t.id("b")))
        .unwrap();
    assert_eq!(t.shown(), "A(a b B(c a)) d");
    assert_eq!(t.ids("a"), [first, second]);
}

#[test]
fn the_last_place_of_a_feed_stays() {
    let t = library();
    let [first, second] = t.ids("a")[..] else {
        panic!("two places are expected");
    };
    t.store.remove_place(first).unwrap();
    let rows = t.rows();
    is_not_allowed(t.store.remove_place(second));
    let new = t.new_feed("new");
    is_not_allowed(t.store.remove_place(new));
    assert_eq!(t.rows(), rows);
    assert_eq!(t.shown(), "A(b B(c a)) d new");
}

#[test]
fn a_removed_feed_shows_nowhere_until_it_is_restored() {
    let t = library();
    let (feed, places) = (t.feed_id("a"), t.ids("a"));
    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.shown(), "A(b B(c)) d");
    is_not_found(t.store.move_node(places[0], None, None));
    is_not_found(t.store.remove_place(places[0]));
    // What happens around it in the meantime does no harm.
    t.store
        .move_node(t.id("d"), Some(t.id("A")), Some(t.id("b")))
        .unwrap();
    t.store.restore_feed(feed).unwrap();
    assert_eq!(t.shown(), "A(a d b B(c a))");
    assert_eq!(t.ids("a"), places);
}

/// The screens know such a place by the ID of the feed, also after it moved: Undo sends it again.
#[test]
fn a_feed_without_a_place_moves_by_its_own_id() {
    let t = library();
    let (x, y) = (t.new_feed("x"), t.new_feed("y"));
    assert_eq!(t.shown(), "A(a b B(c a)) d x y");
    assert_eq!((t.id("x"), t.id("y")), (x, y));
    let folder = t.id("B");
    t.store.move_node(x, Some(folder), Some(t.id("c"))).unwrap();
    assert_eq!(t.shown(), "A(a b B(x c a)) d y");
    assert_eq!((t.id("x"), t.id("y")), (x, y));
    t.store.move_node(x, None, Some(y)).unwrap();
    assert_eq!(t.shown(), "A(a b B(c a)) d x y");
    assert_eq!(t.id("x"), x);
    // One can also be what another one stands before.
    let z = t.new_feed("z");
    t.store.move_node(t.id("d"), None, Some(z)).unwrap();
    assert_eq!(t.shown(), "A(a b B(c a)) x y d z");
}

/// Added again, it starts at the end, also when a row with its ID is left from before.
#[test]
fn a_feed_that_starts_anew_stands_at_the_end() {
    let t = library();
    let x = t.new_feed("x");
    t.store.move_node(x, Some(t.id("B")), None).unwrap();
    t.store.remove_feed(x).unwrap();
    let y = t.new_feed("y");
    assert_eq!(t.new_feed("x"), x);
    // The clock of Windows may give both the same moment.
    let sql = "UPDATE subscription SET added_at = '9999' WHERE feed_id = ?1";
    t.sql().execute(sql, [x.as_bytes()]).unwrap();
    assert_eq!(t.shown(), "A(a b B(c a)) d y x");
    t.store.move_node(y, None, Some(t.id("A"))).unwrap();
    assert_eq!(t.shown(), "y A(a b B(c a)) d x");
    assert_eq!(t.id("x"), x);
}

#[test]
fn two_addresses_of_one_feed_keep_their_places() {
    let t = library();
    let top = |link: &str| t.store.add_feed(&url(link), "Two", None).unwrap();
    let old = top("http://two.example/feed");
    let new = top("https://two.example/feed");
    t.store.move_node(new, Some(t.id("A")), None).unwrap();
    let settled = t
        .store
        .settle_address(old, &url("https://two.example/feed"));
    assert_eq!(settled.unwrap(), new);
    assert_eq!(t.shown(), "A(a b B(c a) Two) d Two");
    // Each can be moved and taken away as any other.
    t.store
        .move_node(t.ids("Two")[1], None, Some(t.id("A")))
        .unwrap();
    assert_eq!(t.shown(), "Two A(a b B(c a) Two) d");
    t.store.remove_place(t.ids("Two")[1]).unwrap();
    assert_eq!(t.shown(), "Two A(a b B(c a)) d");
}

// Removing a folder

#[test]
fn what_a_folder_held_takes_its_place() {
    let t = library();
    t.store.move_node(t.id("d"), None, Some(t.id("A"))).unwrap();
    let last = t.new_feed("e");
    t.store.move_node(last, None, None).unwrap();
    let removed = t.removed("A");
    assert_eq!(t.shown(), "d a b B(c a) e");
    t.store.restore_folder(&removed).unwrap();
    assert_eq!(t.shown(), "d A(a b B(c a)) e");
    // Once is enough.
    t.store.restore_folder(&removed).unwrap();
    assert_eq!(t.shown(), "d A(a b B(c a)) e");
}

#[test]
fn a_feed_that_stands_above_already_keeps_that_place() {
    let t = library();
    let (ids, folder) = (t.ids("a"), t.id("B"));
    let removed = t.removed("B");
    assert_eq!(t.shown(), "A(a b c) d");
    assert_eq!(t.id("a"), ids[0]);
    t.store.restore_folder(&removed).unwrap();
    assert_eq!(t.shown(), "A(a b B(c a)) d");
    assert_eq!((t.ids("a"), t.id("B")), (ids, folder));
}

#[test]
fn undo_leaves_what_the_user_moved_or_removed_since() {
    let t = library();
    let removed = t.removed("A");
    assert_eq!(t.shown(), "a b B(c a) d");
    let new = t.folder(None, "New");
    t.store.move_node(t.id("b"), Some(new), None).unwrap();
    t.store.remove_feed(t.feed_id("a")).unwrap();
    t.new_feed("a");
    // The order beside each other is no reason to leave one.
    t.store.move_node(t.id("B"), None, None).unwrap();
    t.store.restore_folder(&removed).unwrap();
    assert_eq!(t.shown(), "A(B(c)) d New(b) a");

    let t = library();
    let removed = t.removed("B");
    t.store.remove_place(t.id("a")).unwrap_err();
    t.store.move_node(t.id("a"), None, None).unwrap();
    t.store.restore_folder(&removed).unwrap();
    assert_eq!(t.shown(), "A(b B(c)) d a", "its second place went with it");
}

#[test]
fn undo_puts_a_folder_at_the_top_level_when_the_one_above_is_gone() {
    let t = library();
    let inner = t.removed("B");
    let outer = t.removed("A");
    assert_eq!(t.shown(), "a b c d");
    t.store.restore_folder(&inner).unwrap();
    assert_eq!(t.shown(), "a b d B(c a)");
    t.store.restore_folder(&outer).unwrap();
    assert_eq!(t.shown(), "A(a b) d B(c a)");

    // In the usual order all is as before.
    let t = library();
    let (inner, outer) = (t.removed("B"), t.removed("A"));
    t.store.restore_folder(&outer).unwrap();
    t.store.restore_folder(&inner).unwrap();
    assert_eq!(t.shown(), "A(a b B(c a)) d");
}

#[test]
fn undo_never_puts_a_folder_below_the_last_level() {
    let t = library();
    let removed = t.removed("B");
    let mut deep = t.folder(None, "1");
    for level in 2..=31 {
        deep = t.folder(Some(deep), &level.to_string());
    }
    t.store.move_node(t.id("A"), Some(deep), None).unwrap();
    let shown = t.shown();
    is_not_allowed(t.store.restore_folder(&removed));
    assert_eq!(t.shown(), shown);
}

#[test]
fn removing_folders_never_unsubscribes() {
    let t = library();
    let hidden = t.feed_id("c");
    t.store.remove_feed(hidden).unwrap();
    let feeds = t.store.feeds().unwrap();
    for name in ["A", "B"] {
        t.removed(name);
        assert_eq!(t.store.feeds().unwrap(), feeds);
    }
    assert_eq!(t.shown(), "a b d");
    // Also one that was removed keeps its place.
    t.store.restore_feed(hidden).unwrap();
    assert_eq!(t.shown(), "a b c d");
}

#[test]
fn an_error_halfway_changes_nothing() {
    let t = library();
    let removed = t.removed("B");
    let (rows, feeds) = (t.rows(), t.store.feeds().unwrap());
    t.sql()
        .execute_batch(
            "CREATE TRIGGER full BEFORE UPDATE ON folder_feed WHEN NEW.position <> OLD.position
                 BEGIN SELECT RAISE(ABORT, 'full'); END;
             CREATE TRIGGER full_too BEFORE INSERT ON folder_feed
                 BEGIN SELECT RAISE(ABORT, 'full'); END;",
        )
        .unwrap();
    t.store.remove_folder(t.id("A")).unwrap_err();
    t.store.restore_folder(&removed).unwrap_err();
    t.store
        .move_node(t.id("d"), Some(t.id("A")), None)
        .unwrap_err();
    t.store
        .add_outlines(&outlines(&inside("New", &line("new"))))
        .unwrap_err();
    assert_eq!((t.rows(), t.store.feeds().unwrap()), (rows, feeds));
}

/// Those are in the order of their IDs, which only sync or damage can make.
#[test]
fn an_undone_removal_keeps_the_order_of_equal_positions() {
    for name in ["A", "B", "C"] {
        for body in ["", "a"] {
            let t = TestStore::new();
            for (n, name) in (1..).zip(["A", "B", "C"]) {
                t.add_folder_row(Uuid::from_u128(n), None, name, "V");
            }
            if !body.is_empty() {
                let feed = t.new_feed(body);
                t.store.move_node(feed, Some(t.id(name)), None).unwrap();
            }
            let before = t.shown();
            let removed = t.removed(name);
            t.store.restore_folder(&removed).unwrap();
            assert_eq!(t.shown(), before);
        }
    }
}

/// The merge gives the place to the feed that stays, with another ID.
#[test]
fn a_restored_folder_holds_a_feed_that_was_merged_meanwhile() {
    let t = TestStore::new();
    let (old, new) = ("http://z.example/feed", "https://z.example/feed");
    t.import(
        &(inside(
            "A",
            &inside("F", &format!("<outline text='z' xmlUrl='{old}'/>")),
        ) + &line("d")),
    );
    let feed = t.feed_id("z");
    t.store.add_feed(&url(new), "Z", None).unwrap();
    let removed = t.removed("F");
    // The one that stays also keeps the place that it had.
    assert_ne!(t.store.settle_address(feed, &url(new)).unwrap(), feed);
    assert_eq!(t.shown(), "A(z) d z");
    t.store.restore_folder(&removed).unwrap();
    assert_eq!(t.shown(), "A(F(z)) d z");

    // A place that the user took away is not replaced by whatever stands there now.
    let removed = t.removed("F");
    let place = t.id("z");
    t.store.move_node(place, None, None).unwrap();
    t.store.move_node(t.id("d"), Some(t.id("A")), None).unwrap();
    t.store.restore_folder(&removed).unwrap();
    assert_eq!(t.shown(), "A(d F()) z");
}

/// The feed that stays was already there: above the folder, inside it, or both.
#[test]
fn a_restored_folder_holds_a_merged_feed_once() {
    let (old, new) = ("http://z.example/feed", "https://z.example/feed/");
    let feed = |name: &str, link: &str| format!("<outline text='{name}' xmlUrl='{link}'/>");
    let (o, n) = (feed("o", old), feed("n", new));
    for (inner, outer, merged, expected) in [
        // It has a place of its own above, and keeps that.
        (
            line("a") + &o + &line("b"),
            n.clone(),
            "a b n",
            "F(a n b) n",
        ),
        (o.clone() + &n, String::new(), "n", "F(n)"),
        (n.clone() + &o, String::new(), "n", "F(n)"),
        (o.clone() + &n, n.clone(), "n", "F(n) n"),
        // The old one was in both places.
        (o.clone(), o.clone(), "n", "F(n) n"),
        (o.clone(), o.clone() + &n, "n", "F(n) n"),
    ] {
        let t = TestStore::new();
        t.import(&(inside("F", &inner) + &outer));
        // For the cases in which the file does not have it at the top.
        let has_place = (inner + &outer).contains(new);
        t.store.add_feed(&url(new), "n", None).unwrap();
        assert!(has_place || t.shown().ends_with(" n"));
        let removed = t.removed("F");
        let id = t.feed_id("o");
        let stays = t.store.settle_address(id, &url(new)).unwrap();
        // Without a name it got that of the old one.
        t.store.set_feed_name(stays, Some("n")).unwrap();
        assert_eq!(t.shown(), merged);
        t.store.restore_folder(&removed).unwrap();
        assert_eq!(t.shown(), expected);
    }
}

#[test]
fn an_old_place_of_a_removed_feed_cannot_be_moved() {
    let t = library();
    let (place, feed) = (t.ids("a")[1], t.feed_id("a"));
    t.store.remove_place(place).unwrap();
    t.store.remove_feed(feed).unwrap();
    let rows = t.rows();
    is_not_found(t.store.move_node(place, None, None));
    assert_eq!(t.rows(), rows);
}

/// Always the same numbers, so that a failure comes back.
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = self.0.wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % count
    }

    fn one_of<T: Copy>(&mut self, all: &[T]) -> Option<T> {
        (!all.is_empty()).then(|| all[self.below(all.len())])
    }
}

fn beside(nodes: &[Node], folder: Option<Uuid>) -> Vec<Uuid> {
    let id_of = |node: &Node| match node {
        Node::Folder { id, .. } | Node::Feed { id, .. } => *id,
    };
    let Some(folder) = folder else {
        return nodes.iter().map(id_of).collect();
    };
    let mut found = vec![];
    walk(nodes, &mut |node| match node {
        Node::Folder { id, children, .. } if *id == folder => {
            found = children.iter().map(id_of).collect();
        }
        _ => {}
    });
    found
}

/// After each of many changes, a node stands exactly where it was put, an undone removal leaves no
/// trace, and every feed is still there, once in each folder.
#[test]
fn many_changes_in_a_row_keep_the_tree_whole() {
    let mut random = Random(7);
    let t = library();
    for name in ["e", "f", "g", "h"] {
        t.new_feed(name);
    }
    let feeds: HashSet<_> = t
        .store
        .feeds()
        .unwrap()
        .iter()
        .map(|feed| feed.id)
        .collect();
    for step in 0..400 {
        let tree = t.store.tree().unwrap();
        let (mut folders, mut all) = (vec![], vec![]);
        walk(&tree, &mut |node| match node {
            Node::Folder { id, .. } => {
                folders.push(*id);
                all.push(*id);
            }
            Node::Feed { id, .. } => all.push(*id),
        });
        let target = random.one_of(&folders).filter(|_| random.below(4) > 0);
        match random.below(8) {
            0 if folders.len() < 12 => drop(t.store.create_folder(target, "N").unwrap()),
            1 => {
                if let Some(folder) = random.one_of(&folders) {
                    let removed = t.store.remove_folder(folder).unwrap();
                    if random.below(3) > 0 {
                        t.store.restore_folder(&removed).unwrap();
                        assert_eq!(t.store.tree().unwrap(), tree, "{step}");
                    }
                }
            }
            2 => drop(t.store.add_outlines(&outlines(&inside("A", &line("a"))))),
            _ => {
                let id = random.one_of(&all).unwrap();
                let there = beside(&tree, target);
                let before = random.one_of(&there).filter(|before| *before != id);
                if t.store.move_node(id, target, before).is_ok() {
                    let now = beside(&t.store.tree().unwrap(), target);
                    let mut expected = there;
                    expected.retain(|other| *other != id);
                    if now != expected {
                        let at = before
                            .and_then(|before| expected.iter().position(|other| *other == before));
                        expected.insert(at.unwrap_or(expected.len()), id);
                    }
                    assert_eq!(now, expected, "{step}");
                } else {
                    assert_eq!(t.store.tree().unwrap(), tree, "{step}");
                }
            }
        }
        let mut seen = HashSet::new();
        let tree = t.store.tree().unwrap();
        let mut check = |nodes: &[Node]| {
            let own: Vec<_> = nodes
                .iter()
                .filter_map(|node| match node {
                    Node::Feed { feed_id, .. } => Some(*feed_id),
                    Node::Folder { .. } => None,
                })
                .collect();
            assert_eq!(
                own.iter().collect::<HashSet<_>>().len(),
                own.len(),
                "{step}"
            );
            seen.extend(own);
        };
        check(&tree);
        walk(&tree, &mut |node| {
            if let Node::Folder { children, .. } = node {
                check(children);
            }
        });
        assert_eq!(seen, feeds, "{step}");
    }
}

// Damaged data, as sync may bring it

/// Every live folder is shown once, and every feed at least once. The next change stores the tree as
/// it was shown.
fn check_shown(t: &TestStore, expected: &str) {
    assert_eq!(t.shown(), expected);
    let extra = t.folder(None, "Extra");
    assert_eq!(t.shown(), format!("{expected} Extra()").trim_start());
    t.store.remove_folder(extra).unwrap();
    assert_eq!(t.shown(), expected);
    // Nothing is left to repair: the next one changes only itself.
    let before: HashSet<_> = t.rows().into_iter().collect();
    t.folder(None, "Another");
    assert_eq!(
        t.rows().iter().filter(|row| !before.contains(*row)).count(),
        1
    );
}

#[test]
fn a_circle_is_broken_at_its_lowest_id() {
    let t = TestStore::new();
    let ids: Vec<_> = (1..=4).map(Uuid::from_u128).collect();
    // A stands in B, B in C and C in A. D is below them.
    for (n, parent, name) in [(1, 2, "B"), (2, 0, "C"), (0, 1, "A"), (3, 1, "D")] {
        t.add_folder_row(ids[n], Some(ids[parent]), name, "V");
    }
    let feed = t.new_feed("a");
    t.store.move_node(feed, Some(ids[1]), None).unwrap();
    assert_eq!(t.shown(), "A(C(B(D() a)))");
    let t = TestStore::new();
    t.add_folder_row(ids[1], Some(ids[1]), "Self", "V");
    t.new_feed("a");
    check_shown(&t, "Self() a");
}

#[test]
fn what_stands_in_a_folder_that_is_gone_is_at_the_top_level() {
    let t = library();
    t.change("UPDATE folder SET deleted_at = 'x' WHERE name = 'A'");
    // "a" stands in both folders, and stays in the one that is there too.
    // Each keeps its position, which is now one among those of the top level.
    check_shown(&t, "a d b B(c a)");

    let t = library();
    let a = t.feed_id("a");
    t.add_place_row(Uuid::now_v7().as_bytes(), None, a, "zz");
    t.change("UPDATE folder SET deleted_at = 'x'");
    let shown = t.shown();
    assert_eq!(shown.matches('a').count(), 1, "{shown}");
    assert!(
        shown.ends_with(" a"),
        "the place that is there wins: {shown}"
    );
    check_shown(&t, &shown);
}

#[test]
fn a_folder_below_the_last_level_is_shown_at_the_top() {
    let t = TestStore::new();
    let ids: Vec<_> = (0..40).map(|_| Uuid::now_v7()).collect();
    for (n, id) in ids.iter().enumerate() {
        let parent = n.checked_sub(1).map(|n| ids[n]);
        t.add_folder_row(*id, parent, &format!("{:02}", n + 1), "V");
    }
    let nested = |range: std::ops::RangeInclusive<usize>| {
        let count = range.clone().count();
        let open: String = range.map(|n| format!("{n:02}(")).collect();
        open + &")".repeat(count)
    };
    check_shown(&t, &format!("{} {}", nested(1..=32), nested(33..=40)));
}

#[test]
fn damaged_positions_keep_the_order_that_they_show() {
    let t = TestStore::new();
    let ids: Vec<_> = (0..8).map(|_| Uuid::now_v7()).collect();
    // "V0" leaves no room after "V", and "~" is behind every position that there is.
    let positions = ["", "", "V", "V", "V0", "V0", "~", "~"];
    for (n, (id, position)) in ids.iter().zip(positions).enumerate() {
        t.add_folder_row(*id, None, &n.to_string(), position);
    }
    t.new_feed("a");
    let shown = "0() 1() 2() 3() 4() 5() 6() 7() a";
    check_shown(&t, shown);
    for (n, before) in [(7, 0), (0, 4), (5, 3)] {
        t.store.move_node(ids[n], None, Some(ids[before])).unwrap();
    }
    assert_eq!(t.shown(), "7() 1() 2() 5() 3() 0() 4() 6() a Another()");
}

#[test]
fn a_place_with_a_damaged_id_counts_as_none() {
    let t = TestStore::new();
    let (a, b) = (t.new_feed("a"), t.new_feed("b"));
    t.add_place_row(b"damaged", None, a, "zV");
    t.add_place_row(Uuid::now_v7().as_bytes(), None, b, "zW");
    assert_eq!(t.id("a"), a);
    check_shown(&t, "b a");
    // Also inside a folder, where another place cannot be then.
    let t = TestStore::new();
    let a = t.new_feed("a");
    let folder = t.folder(None, "F");
    t.change("DELETE FROM folder_feed");
    t.add_place_row(b"", Some(folder), a, "V");
    assert_eq!(t.shown(), "F() a");
    t.store.move_node(a, Some(folder), None).unwrap();
    assert_eq!(t.shown(), "F(a)");
}

#[test]
fn folders_with_other_damage_are_shown_too() {
    let t = library();
    t.change("UPDATE folder SET name = CAST(x'ff' AS TEXT) WHERE name = 'B'");
    assert_eq!(t.shown(), "A(a b (c a)) d");
    t.change("UPDATE folder SET position = CAST(x'ff' AS TEXT) WHERE name = 'A'");
    assert_eq!(t.shown(), "A(a b (c a)) d");
    let conn = t.sql();
    conn.pragma_update(None, "foreign_keys", false).unwrap();
    conn.execute("UPDATE folder SET parent_id = x'01' WHERE name <> 'A'", [])
        .unwrap();
    assert_eq!(t.shown(), "A(a b) d (c a)");
    t.store.move_node(t.id("d"), Some(t.id("A")), None).unwrap();
    // One without a usable ID can be neither shown nor changed. What it held is still there.
    conn.execute("UPDATE folder SET id = x'01' WHERE name = 'A'", [])
        .unwrap();
    let shown = t.shown();
    for name in ["a", "b", "c", "d"] {
        assert!(shown.contains(name), "{name}: {shown}");
    }
}

#[test]
fn a_feed_without_a_place_is_shown_in_the_order_of_adding() {
    let t = library();
    for name in ["z", "y", "x"] {
        t.new_feed(name);
    }
    check_shown(&t, "A(a b B(c a)) d z y x");
}
