//! A feed that takes the place of one that stopped, and Undo.

use std::collections::HashMap;
use std::thread;

use crate::common::{TestStore, days_ago, is_not_found, item, published_ago, url};
use feedstone_core::settings::Interval;
use feedstone_core::store::{
    FeedError, FeedInfo, FeedTopic, NewFeed, NewItem, Node, Outline, Replaced, StoreError,
};
use jiff::Timestamp;
use jiff::civil::{Date, date};
use url::Url;
use uuid::Uuid;

fn new_link() -> Url {
    url("https://new.example/feed")
}

/// The topic by hand of each feed, and when it was chosen.
type Stored = HashMap<Uuid, (Option<String>, Option<String>)>;

/// What the user sees of their feeds.
type Seen = (Vec<FeedInfo>, Vec<Node>);

impl TestStore {
    fn seen(&self) -> Seen {
        (self.store.feed_infos().unwrap(), self.store.tree().unwrap())
    }

    fn topics_as_stored(&self) -> Stored {
        let sql = self.sql();
        let mut rows = sql
            .prepare("SELECT feed_id, topic, topic_at FROM subscription")
            .unwrap();
        let rows = rows.query_map([], |row| {
            Ok((Uuid::from_bytes(row.get(0)?), (row.get(1)?, row.get(2)?)))
        });
        rows.unwrap().map(Result::unwrap).collect()
    }

    /// A stopped feed in two folders between others, with a choice of each kind.
    fn dead(&self) -> Uuid {
        let s = &self.store;
        let feed = |name: &str| {
            Outline::Feed(NewFeed {
                url: url(&format!("https://{name}.example/feed")),
                name: None,
                site: None,
            })
        };
        let folder = |name: &str, feeds: &[&str]| Outline::Folder {
            name: name.into(),
            children: feeds.iter().map(|name| feed(name)).collect(),
        };
        let outlines = [
            folder("One", &["a", "dead", "b"]),
            feed("c"),
            folder("Two", &["dead", "d"]),
        ];
        s.add_outlines(&outlines).unwrap();
        let dead = self.new_feed("dead");
        s.set_feed_important(dead, true).unwrap();
        s.set_feed_name(dead, Some("My name")).unwrap();
        s.set_feed_full_page(dead, true).unwrap();
        s.set_feed_interval(dead, Some(Interval::H12)).unwrap();
        self.stop(dead, days_ago(1));
        dead
    }

    fn replace(&self, old: Uuid) -> Result<Replaced, StoreError> {
        let site = url("https://new.example/");
        self.store
            .replace_feed(old, &new_link(), "New", Some(&site))
    }

    /// Whether a feed is followed.
    fn has(&self, feed: Uuid) -> bool {
        self.store.feeds().unwrap().iter().any(|one| one.id == feed)
    }

    /// Lets each write to a table fail from now on, as a full disk or a quit in the middle would.
    fn break_writes(&self, table: &str) {
        let sql = self.sql();
        for write in ["INSERT", "UPDATE", "DELETE"] {
            sql.execute_batch(&format!(
                "CREATE TRIGGER broken_{write} BEFORE {write} ON {table}
                 BEGIN SELECT RAISE(ABORT, 'broken'); END;"
            ))
            .unwrap();
        }
    }

    fn mend_writes(&self) {
        let sql =
            "DROP TRIGGER broken_INSERT; DROP TRIGGER broken_UPDATE; DROP TRIGGER broken_DELETE;";
        self.sql().execute_batch(sql).unwrap();
    }
}

/// The feeds of a tree with `new` for `old`, and without the IDs of the places.
fn shape(tree: &[Node], old: Uuid, new: Uuid) -> String {
    let nodes = tree.iter().map(|node| match node {
        Node::Folder { name, children, .. } => format!("{name}[{}]", shape(children, old, new)),
        Node::Feed { feed_id, .. } if *feed_id == old => new.to_string(),
        Node::Feed { feed_id, .. } => feed_id.to_string(),
    });
    nodes.collect::<Vec<_>>().join(" ")
}

#[test]
fn a_replacement_takes_folders_name_and_choices() {
    let t = TestStore::new();
    let dead = t.dead();
    let before = t.info(dead);
    let tree = t.store.tree().unwrap();
    let replaced = t.replace(dead).unwrap();
    assert!(!replaced.was_there() && !t.has(dead));
    let new = t.info(replaced.new);
    assert_eq!(new.feed.url, new_link());
    assert_eq!((&*new.title, &*new.own_title), ("My name", "New"));
    assert_eq!(
        (new.important, new.full_page, new.interval, new.named),
        (true, true, before.interval, true)
    );
    assert_eq!((new.private, new.stopped), (false, None));
    let now = t.store.tree().unwrap();
    assert_eq!(
        shape(&now, dead, replaced.new),
        shape(&tree, dead, replaced.new)
    );
}

#[test]
fn undo_brings_the_old_feed_back_to_its_folders() {
    let t = TestStore::new();
    let dead = t.dead();
    let before = t.seen();
    let state = t.store.fetch_state(dead).unwrap();
    let replaced = t.replace(dead).unwrap();
    // Late, with new articles.
    t.created(item(replaced.new, "one"));
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.seen(), before);
    assert_eq!(t.store.fetch_state(dead).unwrap(), state);
    // Twice changes nothing.
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.seen(), before);
    // And it can be done again.
    let again = t.replace(dead).unwrap();
    assert_eq!((again.new, again.was_there()), (replaced.new, false));
    assert!(t.info(again.new).important);
    t.store.undo_replacement(&again).unwrap();
    assert_eq!(t.seen(), before);
}

#[test]
fn a_feed_that_is_there_already_keeps_its_choices() {
    let t = TestStore::new();
    let dead = t.dead();
    let new = t.new_feed("new");
    let folder = t.store.create_folder(None, "Own").unwrap();
    t.store.move_node(new, Some(folder), None).unwrap();
    let (before, info) = (t.seen(), t.info(new));
    let replaced = t.replace(dead).unwrap();
    assert_eq!((replaced.new, replaced.was_there()), (new, true));
    assert!(!t.has(dead));
    assert_eq!(t.info(new), info);
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.seen(), before);
}

#[test]
fn a_replacement_that_names_no_site_keeps_the_one_that_is_known() {
    let t = TestStore::new();
    let site = url("https://site.example/");
    let known = t.store.add_feed(&new_link(), "New", Some(&site)).unwrap();
    t.store.remove_feed(known).unwrap();
    let old = t.dead();
    let new = t.store.replace_feed(old, &new_link(), "New", None).unwrap();
    assert_eq!(new.new, known);
    assert_eq!(t.info(known).site, Some(site));
}

#[test]
fn a_replacement_is_private_when_either_was() {
    for (old, new, was_there) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, false, true),
        (false, true, true),
        (true, true, true),
    ] {
        let of = format!("{old} {new} {was_there}");
        let t = TestStore::new();
        let dead = t.dead();
        t.store.set_feed_private(dead, old).unwrap();
        if was_there || new {
            let feed = t.new_feed("new");
            t.store.set_feed_private(feed, new).unwrap();
            if !was_there {
                t.store.remove_feed(feed).unwrap();
            }
        }
        let before = t.seen();
        let replaced = t.replace(dead).unwrap();
        assert_eq!(replaced.was_there(), was_there, "{of}");
        assert_eq!(t.info(replaced.new).private, old || new, "{of}");
        t.store.undo_replacement(&replaced).unwrap();
        assert_eq!(t.seen(), before, "{of}");
        // Not a trace of it in a feed that is followed later for itself.
        if !was_there {
            let later = t.new_feed("new");
            assert_eq!(t.info(later).private, new, "{of}");
        }
    }
}

/// Its address holds a token, so it counts as private without a choice of the user.
#[test]
fn a_replacement_of_a_feed_with_a_token_is_private() {
    let t = TestStore::new();
    let link = url("https://dead.example/feed?token=s3cr3t-0123456789abcdef");
    let dead = t.store.add_feed(&link, "Dead", None).unwrap();
    t.stop(dead, days_ago(1));
    assert!(t.info(dead).private);
    let replaced = t.replace(dead).unwrap();
    assert!(t.info(replaced.new).private);
    assert!(!format!("{replaced:?}").contains("s3cr3t"));
}

#[test]
fn a_permission_for_a_private_host_is_never_passed_on() {
    let t = TestStore::new();
    let dead = t.dead();
    t.store.allow_host(dead, "nas.example", 8080).unwrap();
    let new = t.replace(dead).unwrap().new;
    assert_eq!(t.store.feed_options(new).unwrap().allowed_host, None);
    let old = t.store.feed_options(dead).unwrap();
    assert_eq!(old.allowed_host, Some(("nas.example".into(), 8080)));
}

#[test]
fn only_a_feed_that_stopped_and_is_followed_can_be_replaced() {
    let t = TestStore::new();
    let works = t.new_feed("works");
    let removed = t.new_feed("removed");
    t.stop(removed, days_ago(1));
    t.store.remove_feed(removed).unwrap();
    let itself = t.store.add_feed(&new_link(), "New", None).unwrap();
    t.stop(itself, days_ago(1));
    let before = t.seen();
    // The first came back while the user looked.
    for old in [works, removed, itself, Uuid::now_v7()] {
        is_not_found(t.replace(old));
        assert_eq!(t.seen(), before);
    }
}

/// Whatever fails or ends in the middle, the user sees one of the two states.
#[test]
fn a_replacement_or_undo_that_breaks_off_changes_nothing() {
    let t = TestStore::new();
    let dead = t.dead();
    let before = t.seen();
    for table in ["feed", "subscription", "folder_feed"] {
        t.break_writes(table);
        assert!(t.replace(dead).is_err(), "{table}");
        t.mend_writes();
        assert_eq!(t.seen(), before, "{table}");
        // Also after a restart.
        assert_eq!(t.reopened().feed_infos().unwrap(), before.0, "{table}");
    }
    let replaced = t.replace(dead).unwrap();
    let after = t.seen();
    // Fails when the new feed is gone already, but the old one is not back yet.
    t.sql()
        .execute_batch(
            "CREATE TRIGGER broken BEFORE UPDATE ON subscription WHEN new.deleted_at IS NULL
             BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        )
        .unwrap();
    assert!(t.store.undo_replacement(&replaced).is_err());
    t.sql().execute_batch("DROP TRIGGER broken").unwrap();
    assert_eq!(t.seen(), after);
    // It can be repeated.
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.seen(), before);
}

/// Two clicks, each with its own connection, as two processes would have.
#[test]
fn of_two_replacements_at_once_one_wins() {
    let t = TestStore::new();
    let dead = t.dead();
    let before = t.seen();
    let stores = [t.reopened(), t.reopened()];
    let links = [new_link(), url("https://other.example/feed")];
    let results: Vec<_> = thread::scope(|scope| {
        let clicks: Vec<_> = stores
            .iter()
            .zip(&links)
            .map(|(store, link)| scope.spawn(move || store.replace_feed(dead, link, "New", None)))
            .collect();
        clicks.into_iter().map(|one| one.join().unwrap()).collect()
    });
    assert_eq!(results.iter().filter(|one| one.is_ok()).count(), 1);
    assert_eq!(t.store.feeds().unwrap().len(), before.0.len());
    let replaced = results.into_iter().find_map(Result::ok).unwrap();
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.seen(), before);
}

#[test]
fn saved_and_read_articles_of_both_stay() {
    let t = TestStore::new();
    let dead = t.dead();
    let [kept, read] = ["kept", "read"].map(|key| t.created(item(dead, key)));
    t.store.set_saved(kept, true).unwrap();
    t.store.mark_read(read).unwrap();
    let saved = || {
        let page = t.store.saved(None).unwrap();
        let mut ids: Vec<_> = page.items.iter().map(|one| one.id).collect();
        ids.sort();
        ids
    };
    let replaced = t.replace(dead).unwrap();
    assert_eq!(saved(), [kept]);
    assert!(t.store.article(kept).unwrap().is_some());
    // What the user does meanwhile stays too.
    let new = t.created(item(replaced.new, "later"));
    t.store.set_saved(new, true).unwrap();
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(saved(), [kept, new]);
    let row = "SELECT read_at IS NOT NULL FROM item_state WHERE article_id = ?1";
    let is_read: bool = t
        .sql()
        .query_row(row, [read.as_bytes()], |row| row.get(0))
        .unwrap();
    assert!(is_read);
}

// What the user did before a late Undo

#[test]
fn undo_leaves_what_the_user_chose_for_a_feed_that_was_there() {
    let t = TestStore::new();
    let dead = t.dead();
    t.store.set_feed_private(dead, true).unwrap();
    let old = t.info(dead);
    let new = t.new_feed("new");
    let replaced = t.replace(dead).unwrap();
    let folder = t.store.create_folder(None, "Later").unwrap();
    t.store.move_node(new, Some(folder), None).unwrap();
    let (chosen, tree) = (t.info(new), t.store.tree().unwrap());
    t.store.undo_replacement(&replaced).unwrap();
    // Only "private" came from the replacement.
    let expected = FeedInfo {
        private: false,
        ..chosen
    };
    assert_eq!((t.info(new), t.info(dead)), (expected, old));
    let folders = |tree: &[Node]| {
        let later = tree
            .iter()
            .find(|node| matches!(node, Node::Folder { id, .. } if *id == folder));
        later.cloned()
    };
    assert_eq!(folders(&t.store.tree().unwrap()), folders(&tree));
}

#[test]
fn undo_after_the_new_feed_was_removed_only_follows_the_old_one() {
    let t = TestStore::new();
    let dead = t.dead();
    let before = t.seen();
    let replaced = t.replace(dead).unwrap();
    t.store.remove_feed(replaced.new).unwrap();
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.seen(), before);
}

/// Then it is there because of the user, and not of the replacement.
#[test]
fn undo_leaves_a_new_feed_that_the_user_followed_again() {
    let t = TestStore::new();
    let dead = t.dead();
    let replaced = t.replace(dead).unwrap();
    t.store.remove_feed(replaced.new).unwrap();
    assert_eq!(t.new_feed("new"), replaced.new);
    let own = t.info(replaced.new);
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.info(replaced.new), own);
    assert!(t.info(dead).important);
}

#[test]
fn undo_does_not_touch_an_old_feed_that_was_followed_again() {
    let t = TestStore::new();
    let dead = t.dead();
    let replaced = t.replace(dead).unwrap();
    assert_eq!(t.new_feed("dead"), dead);
    t.store.set_feed_name(dead, Some("By hand")).unwrap();
    let own = t.info(dead);
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.info(dead), own);
    assert!(!t.has(replaced.new));
}

/// The folder where both had stood.
#[test]
fn undo_after_the_folder_was_removed_shows_the_old_feed() {
    let t = TestStore::new();
    let dead = t.dead();
    let replaced = t.replace(dead).unwrap();
    let folders = t.store.tree().unwrap().into_iter();
    for folder in folders {
        if let Node::Folder { id, .. } = folder {
            t.store.remove_folder(id).unwrap();
        }
    }
    t.store.undo_replacement(&replaced).unwrap();
    let tree = shape(&t.store.tree().unwrap(), dead, dead);
    assert_eq!(tree.matches(&dead.to_string()).count(), 1, "{tree}");
    assert!(!tree.contains(&replaced.new.to_string()));
}

/// In doubt it stays private: an export would show the feed to others without a word.
#[test]
fn undo_leaves_private_what_was_changed_since() {
    type Change = fn(&TestStore, Uuid);
    let changes: [(&str, Change); 3] = [
        ("off and on", |t, new| {
            t.store.set_feed_private(new, false).unwrap();
            t.store.set_feed_private(new, true).unwrap();
        }),
        ("removed and followed again", |t, new| {
            t.store.remove_feed(new).unwrap();
            assert_eq!(t.new_feed("new"), new);
        }),
        ("something else", |t, new| {
            t.store.set_feed_name(new, Some("Later")).unwrap();
        }),
    ];
    for (name, change) in changes {
        for was_there in [false, true] {
            let t = TestStore::new();
            let dead = t.dead();
            t.store.set_feed_private(dead, true).unwrap();
            if was_there {
                t.new_feed("new");
            }
            let replaced = t.replace(dead).unwrap();
            let new = replaced.new;
            change(&t, new);
            t.store.undo_replacement(&replaced).unwrap();
            // Either it is there and private, or it is when it comes back.
            if !t.has(new) {
                t.store.restore_feed(new).unwrap();
            }
            assert!(t.info(new).private, "{name} {was_there}");
        }
    }
    // The same for one that was removed before.
    let t = TestStore::new();
    let dead = t.dead();
    let music = t.music();
    t.store.remove_feed(music).unwrap();
    let replaced = t.replace(dead).unwrap();
    t.store.set_feed_private(music, true).unwrap();
    t.store.undo_replacement(&replaced).unwrap();
    t.store.restore_feed(music).unwrap();
    let info = t.info(music);
    assert_eq!((&*info.title, info.private), ("My music", true));
    // What they turned off stays off.
    let t = TestStore::new();
    let dead = t.dead();
    t.store.set_feed_private(dead, true).unwrap();
    let new = t.new_feed("new");
    let replaced = t.replace(dead).unwrap();
    t.store.set_feed_private(new, false).unwrap();
    t.store.undo_replacement(&replaced).unwrap();
    assert!(!t.info(new).private);
}

// A removed feed that takes the place, and several replacements

impl TestStore {
    /// A feed at the new address with a choice of each kind, in a folder of its own.
    fn music(&self) -> Uuid {
        let s = &self.store;
        let feed = s.add_feed(&new_link(), "New", None).unwrap();
        let folder = s.create_folder(None, "Music").unwrap();
        s.move_node(feed, Some(folder), None).unwrap();
        s.set_feed_name(feed, Some("My music")).unwrap();
        s.set_feed_interval(feed, Some(Interval::H1)).unwrap();
        s.set_feed_private(feed, false).unwrap();
        s.allow_host(feed, "nas.example", 8080).unwrap();
        feed
    }
}

#[test]
fn a_removed_feed_that_took_the_place_comes_back_as_it_was() {
    for is_private in [false, true] {
        let t = TestStore::new();
        let dead = t.dead();
        t.store.set_feed_private(dead, is_private).unwrap();
        let music = t.music();
        t.stop(music, days_ago(3));
        let before = t.seen();
        let of_music = || {
            let state = t.store.fetch_state(music).unwrap();
            (state, t.store.feed_options(music).unwrap())
        };
        let own = of_music();
        t.store.remove_feed(music).unwrap();
        // All columns, so that a new one is not forgotten.
        let row = || -> String {
            let sql = t.sql();
            let mut row = sql
                .prepare("SELECT * FROM subscription WHERE feed_id = ?1")
                .unwrap();
            let names: Vec<String> = row.column_names().map(String::from).collect();
            let of = |row: &rusqlite::Row| {
                let all = names.iter().filter(|name| *name != "updated_at");
                let all = all.map(|name| format!("{name}: {:?}", row.get_ref(&**name).unwrap()));
                Ok(all.collect::<Vec<_>>().join(", "))
            };
            row.query_row([music.as_bytes()], of).unwrap()
        };
        let removed = row();
        let replaced = t.replace(dead).unwrap();
        assert_eq!((replaced.new, replaced.was_there()), (music, false));
        assert_eq!(t.info(music).title, "My name");
        assert_eq!(t.store.feed_options(music).unwrap().allowed_host, None);
        // Articles are found by the name of their feed.
        t.created(item(music, "one"));
        t.store.undo_replacement(&replaced).unwrap();
        assert_eq!(row(), removed);
        // Twice changes nothing.
        t.store.undo_replacement(&replaced).unwrap();
        t.store.restore_feed(music).unwrap();
        assert_eq!(t.seen(), before);
        assert_eq!(of_music(), own);
        // It is the user's now, so an Undo too many leaves it.
        t.store.undo_replacement(&replaced).unwrap();
        assert_eq!(t.seen(), before);
    }
}

#[test]
fn a_chain_of_two_replacements_is_undone_in_any_order() {
    for first in [0, 1] {
        let t = TestStore::new();
        let a = t.dead();
        let c = t.music();
        t.stop(c, days_ago(2));
        let before = t.seen();
        let b = url("https://b2.example/feed");
        let one = t.store.replace_feed(a, &b, "B", None).unwrap();
        let link = url("https://dead.example/feed");
        let two = t.store.replace_feed(c, &link, "Dead", None).unwrap();
        assert_eq!(two.new, a);
        assert_eq!(t.info(a).title, "My music");
        let noted = t.owner(a);
        assert!(noted.is_some());
        let mut done = vec![one, two];
        t.store.undo_one_of(&mut done, first).unwrap();
        t.store.undo_one_of(&mut done, 0).unwrap();
        assert_eq!(t.seen(), before, "{first}");
        // Nobody was asked whether it still is the same feed.
        assert_eq!(t.owner(a), noted, "{first}");
    }
}

#[test]
fn two_feeds_with_the_same_replacement_are_undone_in_any_order() {
    // Whether the user follows the new one, removed it, or never had it.
    for has in ["it", "removed", "none"] {
        for first in [0, 1] {
            let of = format!("{has} {first}");
            let t = TestStore::new();
            let a = t.dead();
            let b = t.new_feed("other");
            t.stop(b, days_ago(1));
            t.store.set_feed_private(a, true).unwrap();
            let music = (has != "none").then(|| t.music());
            let own = t.seen();
            if has == "removed" {
                t.store.remove_feed(music.unwrap()).unwrap();
            }
            let before = t.seen();
            let mut done = vec![t.replace(a).unwrap(), t.replace(b).unwrap()];
            let new = done[0].new;
            t.store.undo_one_of(&mut done, first).unwrap();
            // The other one still needs it.
            assert!(t.has(new), "{of}");
            assert_eq!((t.has(a), t.has(b)), (first == 0, first == 1), "{of}");
            assert!(t.info(new).private, "{of}");
            t.store.undo_one_of(&mut done, 0).unwrap();
            assert_eq!(t.seen(), before, "{of}");
            if let Some(music) = music {
                t.store.restore_feed(music).unwrap();
                assert_eq!(t.seen(), own, "{of}");
            }
        }
    }
}

/// The user followed the old one again by hand meanwhile, and it stopped again.
#[test]
fn a_feed_that_was_replaced_twice_is_undone_twice() {
    let t = TestStore::new();
    let dead = t.dead();
    let first = t.replace(dead).unwrap();
    t.store.restore_feed(dead).unwrap();
    let before = t.seen();
    let second = t.replace(dead).unwrap();
    assert!(!first.was_there() && second.was_there());
    let mut done = vec![first, second];
    t.store.undo_one_of(&mut done, 1).unwrap();
    assert_eq!(t.seen(), before);
    t.store.undo_one_of(&mut done, 0).unwrap();
    assert!(t.has(dead) && t.store.feeds().unwrap().len() == before.0.len() - 1);
}

#[test]
fn an_undo_of_one_of_several_that_fails_can_be_repeated() {
    let t = TestStore::new();
    let a = t.dead();
    let b = t.new_feed("other");
    t.stop(b, days_ago(1));
    let before = t.seen();
    let mut done = vec![t.replace(a).unwrap(), t.replace(b).unwrap()];
    let after = t.seen();
    t.break_writes("subscription");
    assert!(t.store.undo_one_of(&mut done, 0).is_err());
    t.mend_writes();
    assert_eq!((t.seen(), done.len()), (after, 2));
    t.store.undo_one_of(&mut done, 0).unwrap();
    t.store.undo_one_of(&mut done, 0).unwrap();
    assert_eq!(t.seen(), before);
}

// A topic by hand

#[test]
fn a_topic_by_hand_goes_to_the_replacement_and_back() {
    for topic in [FeedTopic::Chosen("space"), FeedTopic::None] {
        for before in [
            None,
            Some(FeedTopic::Chosen("rust")),
            Some(FeedTopic::Automatic),
        ] {
            let of = format!("{topic:?} {before:?}");
            let t = TestStore::new();
            let dead = t.dead();
            t.store.set_feed_topic(dead, topic).unwrap();
            // The new one had a topic of its own when it was removed.
            if let Some(before) = before {
                let new = t.new_feed("new");
                t.store.set_feed_topic(new, before).unwrap();
                t.store.remove_feed(new).unwrap();
            }
            let (seen, stored) = (t.seen(), t.topics_as_stored());
            let replaced = t.replace(dead).unwrap();
            assert_eq!(t.info(replaced.new).topic_choice, topic, "{of}");
            let at = |rows: &Stored, feed: Uuid| rows[&feed].1.clone().unwrap();
            assert!(
                at(&t.topics_as_stored(), replaced.new) > at(&stored, dead),
                "{of}"
            );
            t.store.undo_replacement(&replaced).unwrap();
            assert_eq!(t.seen(), seen, "{of}");
            let mut after = t.topics_as_stored();
            if before.is_none() {
                after.remove(&replaced.new);
            }
            assert_eq!(after, stored, "{of}");
        }
    }
}

/// The user follows it already, so it keeps its choices.
#[test]
fn a_followed_feed_keeps_its_own_topic() {
    let t = TestStore::new();
    let dead = t.dead();
    let new = t.new_feed("new");
    for (feed, topic) in [(dead, "space"), (new, "rust")] {
        t.choose_topic(feed, topic);
    }
    let stored = t.topics_as_stored();
    assert_eq!(t.replace(dead).unwrap().new, new);
    assert_eq!(t.info(new).topics, ["rust"]);
    assert_eq!(t.topics_as_stored(), stored);
}

#[test]
fn a_replacement_gets_no_topic_that_ended_with_the_owner() {
    let t = TestStore::new();
    let dead = t.dead();
    t.choose_topic(dead, "space");
    t.get_new_owner(dead);
    t.stop(dead, days_ago(1));
    let new = t.replace(dead).unwrap().new;
    assert!(t.info(new).topics.is_empty());
    assert_eq!(t.topics_as_stored()[&new], (None, None));
}

/// Its address may have another owner, but the user chose the topic for what they follow now.
#[test]
fn a_replacement_that_had_stopped_gets_the_topic_too() {
    let t = TestStore::new();
    let (dead, new) = t.two_stopped(false);
    t.choose_topic(dead, "space");
    assert_eq!(t.replace(dead).unwrap().new, new);
    assert!(t.owner(new).is_some());
    assert_eq!(t.info(new).topics, ["space"]);
}

// Turns

const FIRST: Date = date(2026, 12, 27);
const SECOND: Date = date(2026, 12, 28);
/// How many random sets of replacements are tried.
const SETS: u64 = 40;

impl TestStore {
    fn open_home(&self, day: Date) {
        self.store.home(Timestamp::now(), day, None).unwrap();
    }
}

/// Whether the user follows the new one already, or not.
#[test]
fn turns_go_on_with_the_replacement_and_back() {
    for is_there in [false, true] {
        let t = TestStore::new();
        t.store.set_topics(&["space"]).unwrap();
        let dead = t.dead();
        t.store.set_feed_important(dead, false).unwrap();
        t.choose_topic(dead, "space");
        if is_there {
            let new = t.new_feed("new");
            t.choose_topic(new, "space");
        }
        t.pick_once(dead, FIRST);
        let picks = t.picks_of(FIRST);
        let replaced = t.replace(dead).unwrap();
        let after = t.copy();
        let never = after.follow_known("nasa");
        let place = after.last_place(SECOND, [never, replaced.new]);
        assert_eq!(place, never, "{is_there}");
        // Also twice.
        for _ in 0..2 {
            t.store.undo_replacement(&replaced).unwrap();
            assert_eq!(t.picks_of(FIRST), picks, "{is_there}");
        }
    }
}

/// One feed takes the place of another, and then a third one its place. Or one takes the place of two.
#[test]
fn turns_find_their_way_back_in_any_order() {
    for is_chain in [true, false] {
        for first in [0, 1] {
            let t = TestStore::new();
            t.store.set_topics(&["space"]).unwrap();
            let feeds = [t.new_feed("one"), t.new_feed("two")];
            for feed in feeds {
                t.choose_topic(feed, "space");
                t.pick_once(feed, FIRST);
            }
            let picks = t.picks_of(FIRST);
            let replace = |old: Uuid, link: &str| {
                t.stop(old, days_ago(1));
                t.store.replace_feed(old, &url(link), "New", None).unwrap()
            };
            let (own, new) = ("https://two.example/feed", "https://new.example/feed");
            let one = replace(feeds[0], if is_chain { own } else { new });
            let mut done = vec![one, replace(feeds[1], new)];
            let turns = t.picks_of(FIRST);
            assert!(turns.values().all(|(feed, _)| *feed == Some(done[1].new)));
            t.store.undo_one_of(&mut done, first).unwrap();
            t.store.undo_one_of(&mut done, 0).unwrap();
            assert_eq!(t.picks_of(FIRST), picks, "{is_chain} {first}");
        }
    }
}

#[test]
fn a_damaged_pick_stops_no_replacement() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let old = t.new_feed("old");
    t.choose_topic(old, "space");
    t.posts(old, 1, 0..3);
    t.open_home(FIRST);
    t.damage_a_pick();
    t.stop(old, days_ago(1));
    let replaced = t.replace(old).unwrap();
    let of = |feed: Uuid| {
        let picks = t.picks_of(FIRST).into_values();
        picks.filter(|(turn, _)| *turn == Some(feed)).count()
    };
    assert_eq!(of(replaced.new), 3);
    t.store.undo_replacement(&replaced).unwrap();
    assert!(of(old) >= 2);
}

/// The refresh picked the story again since then, for a newspaper that has it too.
#[test]
fn undo_leaves_a_pick_that_another_feed_got() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let [list, news] = ["list", "news"].map(|name| t.new_feed(name));
    t.choose_topic(list, "space");
    t.choose_topic(news, "rust");
    let told = [(list, "list.example"), (news, "news.example")].map(|(feed, site)| {
        t.created(NewItem {
            link: Some(url("https://news.example/story")),
            origin: Some(url(&format!("https://{site}/"))),
            ..published_ago(item(feed, site), 1)
        })
    });
    t.open_home(FIRST);
    assert_eq!(t.picks_of(FIRST)[&told[0]].0, Some(list));
    t.stop(list, days_ago(1));
    let replaced = t.replace(list).unwrap();
    assert_eq!(t.picks_of(FIRST)[&told[0]].0, Some(replaced.new));
    t.store.set_topics(&["rust"]).unwrap();
    t.store.close_day(FIRST).unwrap();
    let picks = t.picks_of(FIRST);
    assert_eq!(picks[&told[0]].0, Some(news));
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.picks_of(FIRST), picks);
}

/// The user follows the old one again. Then a new day copies its picks, and a copy has another ID.
#[test]
fn undo_gives_back_the_turns_of_later_days_too() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let old = t.new_feed("old");
    t.choose_topic(old, "space");
    t.posts(old, 1, 0..3);
    t.open_home(FIRST);
    t.stop(old, days_ago(1));
    let replaced = t.replace(old).unwrap();
    t.store.restore_feed(old).unwrap();
    t.open_home(SECOND);
    t.store.undo_replacement(&replaced).unwrap();
    for day in [FIRST, SECOND] {
        let picks = t.picks_of(day);
        assert_eq!(picks.len(), 3);
        assert!(picks.values().all(|(feed, _)| *feed == Some(old)), "{day}");
    }
}

/// Chains, circles and several for one place, with new days in between. Each pick is of its own feed again.
#[test]
fn random_replacements_give_all_turns_back_in_any_order() {
    for seed in 1..=SETS {
        let mut state = seed * 0x9e37_79b9;
        let mut random = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as usize % below
        };
        let t = TestStore::new();
        t.store.set_topics(&["space"]).unwrap();
        let names = ["a", "b", "c", "d"];
        let owners: HashMap<_, _> = names
            .iter()
            .flat_map(|name| {
                let feed = t.new_feed(name);
                t.choose_topic(feed, "space");
                t.posts(feed, 1, 0..2).into_iter().map(move |id| (id, feed))
            })
            .collect();
        let mut day = FIRST;
        t.open_home(day);
        let mut done = vec![];
        for _ in 0..2 + random(4) {
            let feeds = t.store.feeds().unwrap();
            let old = &feeds[random(feeds.len())];
            let link = url(&format!("https://{}.example/feed", names[random(4)]));
            if old.url == link {
                continue;
            }
            t.stop(old.id, days_ago(1));
            done.push(t.store.replace_feed(old.id, &link, "New", None).unwrap());
            if random(2) == 0 {
                day = day.tomorrow().unwrap();
                t.open_home(day);
            }
        }
        while !done.is_empty() {
            let at = random(done.len());
            t.store.undo_one_of(&mut done, at).unwrap();
        }
        while day >= FIRST {
            for (id, (feed, _)) in t.picks_of(day) {
                assert_eq!(feed, Some(owners[&id]), "set {seed}, {day}");
            }
            day = day.yesterday().unwrap();
        }
    }
}

/// The clock was ahead when it was given, and the address got another owner while the feed was away.
#[test]
fn undo_does_not_bring_back_a_topic_that_ended_with_the_owner() {
    let t = TestStore::new();
    let dead = t.dead();
    let new = t.new_feed("new");
    t.set_owner(new, "2031-01-01T00:00:00.000000000Z");
    t.choose_topic(new, "rust");
    assert_eq!(t.info(new).topics, ["rust"]);
    t.stop(new, days_ago(1));
    t.store.remove_feed(new).unwrap();
    let replaced = t.replace(dead).unwrap();
    t.store.undo_replacement(&replaced).unwrap();
    // And the Undo of its removal.
    t.store.restore_feed(new).unwrap();
    let info = t.info(new);
    assert!(info.topics.is_empty() && info.lost_topics);
}

// A followed feed that has stopped

/// The caller has asked it before.
#[test]
fn a_followed_feed_that_stopped_works_again_when_it_takes_the_place() {
    let t = TestStore::new();
    let dead = t.dead();
    let new = t.new_feed("new");
    t.stop_with(new, FeedError::Gone);
    let replaced = t.replace(dead).unwrap();
    assert_eq!((replaced.new, replaced.was_there()), (new, true));
    assert_eq!(t.info(new).stopped, None);
}

/// It may belong to somebody else now, and only the user can tell.
#[test]
fn a_followed_feed_that_waits_for_an_answer_never_takes_the_place() {
    let t = TestStore::new();
    let dead = t.dead();
    let new = t.new_feed("new");
    t.stop_with(new, FeedError::OtherFeed);
    let before = t.seen();
    is_not_found(t.replace(dead));
    assert_eq!(t.seen(), before);
}

// A new owner of the address

impl TestStore {
    /// A stopped feed, and another that stopped too. The user follows that one or has removed it.
    fn two_stopped(&self, was_there: bool) -> (Uuid, Uuid) {
        let (dead, new) = (self.dead(), self.new_feed("new"));
        self.stop(new, days_ago(1));
        if !was_there {
            self.store.remove_feed(new).unwrap();
        }
        (dead, new)
    }

    fn set_owner(&self, feed: Uuid, at: &str) {
        let sql = "UPDATE feed SET new_owner_at = ?2 WHERE id = ?1";
        let sql = self.sql().execute(sql, (feed.as_bytes(), at));
        assert_eq!(sql.unwrap(), 1);
    }
}

const EARLIER: &str = "2026-02-01T10:00:00.000000000Z";

/// Nobody was asked whether the feed is still the same, and its new words are here already.
#[test]
fn undo_leaves_the_new_owner_that_the_replacement_noted() {
    for was_there in [false, true] {
        for earlier in [None, Some(EARLIER)] {
            let of = format!("{was_there} {earlier:?}");
            let t = TestStore::new();
            let (dead, new) = t.two_stopped(was_there);
            if let Some(at) = earlier {
                t.set_owner(new, at);
            }
            let replaced = t.replace(dead).unwrap();
            let noted = t.owner(new);
            assert!(noted.as_deref() > earlier, "{of}");
            t.store.undo_replacement(&replaced).unwrap();
            assert_eq!(t.owner(new), noted, "{of}");
        }
    }
}

#[test]
fn undo_leaves_a_new_owner_that_was_noted_since() {
    type Change = fn(&TestStore, Uuid);
    let changes: [(&str, Change); 3] = [
        ("follow it anyway", |t, new| {
            t.set_owner(new, "2999-01-01T00:00:00.000000000Z");
        }),
        ("removed", |t, new| t.store.remove_feed(new).unwrap()),
        ("removed and followed again", |t, new| {
            t.store.remove_feed(new).unwrap();
            assert_eq!(t.new_feed("new"), new);
        }),
    ];
    for (name, change) in changes {
        for was_there in [false, true] {
            let t = TestStore::new();
            let (dead, new) = t.two_stopped(was_there);
            let replaced = t.replace(dead).unwrap();
            change(&t, new);
            let noted = t.owner(new);
            t.store.undo_replacement(&replaced).unwrap();
            assert!(noted.is_some());
            assert_eq!(t.owner(new), noted, "{name} {was_there}");
        }
    }
}

/// The second one notes another only when the feed stopped once more in between.
#[test]
fn several_undos_leave_the_last_new_owner() {
    for stops_again in [false, true] {
        for first in [0, 1] {
            let of = format!("{stops_again} {first}");
            let t = TestStore::new();
            let a = t.dead();
            let b = t.new_feed("other");
            t.stop(b, days_ago(1));
            t.store.set_feed_private(b, true).unwrap();
            let new = t.new_feed("new");
            t.set_owner(new, EARLIER);
            t.stop(new, days_ago(1));
            let one = t.replace(a).unwrap();
            let noted = t.owner(new);
            assert!(noted.as_deref() > Some(EARLIER), "{of}");
            if stops_again {
                t.stop(new, days_ago(0));
            }
            let mut done = vec![one, t.replace(b).unwrap()];
            let last = t.owner(new);
            assert_eq!(last > noted, stops_again, "{of}");
            for at in [first, 0] {
                t.store.undo_one_of(&mut done, at).unwrap();
                assert_eq!(t.owner(new), last, "{of}");
            }
        }
    }
}

/// The replacement forgets the old site together with the old owner. A feed that stays followed keeps both of
/// now, and a removed one gets back what it had.
#[test]
fn undo_gives_back_the_old_site_only_to_a_removed_feed() {
    let old = url("https://old.example/");
    for was_there in [false, true] {
        for stops_again in [false, true] {
            for first in [0, 1] {
                let of = format!("{was_there} {stops_again} {first}");
                let t = TestStore::new();
                let a = t.dead();
                let b = t.new_feed("other");
                t.stop(b, days_ago(1));
                let new = t.store.add_feed(&new_link(), "New", Some(&old)).unwrap();
                t.stop(new, days_ago(1));
                if !was_there {
                    t.store.remove_feed(new).unwrap();
                }
                let one = t.replace(a).unwrap();
                let named = url("https://new.example/");
                assert_eq!(t.info(new).site.as_ref(), Some(&named), "{of}");
                if stops_again {
                    t.stop(new, days_ago(0));
                }
                let mut done = vec![one, t.replace(b).unwrap()];
                t.store.undo_one_of(&mut done, first).unwrap();
                assert_eq!(t.info(new).site.as_ref(), Some(&named), "{of}");
                t.store.undo_one_of(&mut done, 0).unwrap();
                let expected = if was_there { &named } else { &old };
                assert_eq!(t.site(new).as_deref(), Some(expected.as_str()), "{of}");
            }
        }
    }
}

/// The feed names another site by now, whether the replacement named one or not.
#[test]
fn undo_leaves_a_site_that_came_later() {
    let site = |name: &str| url(&format!("https://{name}.example/"));
    for named in [Some(site("new")), None] {
        let t = TestStore::new();
        let (dead, link) = (t.dead(), new_link());
        let new = t.store.add_feed(&link, "New", Some(&site("old"))).unwrap();
        t.stop(new, days_ago(1));
        let replaced = t.store.replace_feed(dead, &link, "New", named.as_ref());
        let replaced = replaced.unwrap();
        assert_eq!(t.info(new).site, named);
        let noted = t.owner(new);
        let later = site("later");
        match named {
            // The user adds the same link again.
            Some(_) => {
                t.store.add_feed(&link, "New", Some(&later)).unwrap();
            }
            // A later answer.
            None => t.store.fill_feed(new, "New", Some(&later)).unwrap(),
        }
        t.store.undo_replacement(&replaced).unwrap();
        assert_eq!(t.site(new).as_deref(), Some(later.as_str()));
        assert!(noted.is_some());
        assert_eq!(t.owner(new), noted);
    }
}
