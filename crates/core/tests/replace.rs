//! A feed that takes the place of one that stopped, and Undo.

mod common;

use std::thread;

use common::{TestStore, days_ago, is_not_found, item, url};
use feedstone_core::settings::Interval;
use feedstone_core::store::{FeedInfo, NewFeed, Node, Outline, Replaced, StoreError};
use url::Url;
use uuid::Uuid;

fn new_link() -> Url {
    url("https://new.example/feed")
}

/// What the user sees of their feeds.
type Seen = (Vec<FeedInfo>, Vec<Node>);

impl TestStore {
    fn seen(&self) -> Seen {
        (self.store.feed_infos().unwrap(), self.store.tree().unwrap())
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
    assert!(!replaced.was_there && !t.has(dead));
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
    assert_eq!((again.new, again.was_there), (replaced.new, false));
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
    assert_eq!((replaced.new, replaced.was_there), (new, true));
    assert!(!t.has(dead));
    assert_eq!(t.info(new), info);
    t.store.undo_replacement(&replaced).unwrap();
    assert_eq!(t.seen(), before);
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
        assert_eq!(replaced.was_there, was_there, "{of}");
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
    t.store.set_feed_important(new, true).unwrap();
    t.store.set_feed_name(new, Some("Later")).unwrap();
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
