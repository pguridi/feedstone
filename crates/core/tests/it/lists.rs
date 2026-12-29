//! The lists of feeds and folders, and what is unread in them.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::common::{TestStore, is_not_found, item, sourced, url};
use cpu_time::ThreadTime;
use feedstone_core::extract::metadata::{ArticleDate, Origin};
use feedstone_core::home::{Cursor, Moment, PAGE};
use feedstone_core::store::{FeedError, FetchState, ListId, NewItem};
use jiff::civil::date;
use jiff::{SignedDuration, Timestamp};
use rusqlite::params;
use uuid::Uuid;

fn at(minutes: i64) -> Timestamp {
    let start: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
    start + SignedDuration::from_mins(minutes)
}

fn dated(feed: Uuid, key: &str, minutes: i64) -> NewItem {
    let mut item = item(feed, key);
    item.metadata.published = sourced(
        ArticleDate {
            at: at(minutes),
            exact: true,
        },
        Origin::Feed,
    );
    item
}

impl TestStore {
    fn all(&self, list: ListId) -> Vec<Uuid> {
        let (mut found, mut cursor) = (vec![], None);
        loop {
            let page = self.store.articles_in(list, cursor).unwrap();
            found.extend(page.items.iter().map(|item| item.id));
            // As the UI does.
            let Some(next) = page.next else { break };
            cursor = Some(next.to_string().parse::<Cursor>().unwrap());
        }
        found
    }

    fn titles_in(&self, list: ListId) -> String {
        let page = self.store.articles_in(list, None).unwrap();
        let titles = page.items.iter().map(|item| item.title.clone());
        titles.map(Option::unwrap).collect::<Vec<_>>().join(" ")
    }

    /// Puts a feed into a new folder, and nowhere else.
    fn folder_with(&self, parent: Option<Uuid>, name: &str, feeds: &[Uuid]) -> Uuid {
        let folder = self.store.create_folder(parent, name).unwrap();
        for feed in feeds {
            self.store.move_node(*feed, Some(folder), None).unwrap();
        }
        folder
    }

    fn unread_in(&self, id: Uuid) -> u32 {
        let unread = self.store.unread().unwrap();
        let count = unread.feeds.get(&id).or(unread.folders.get(&id));
        *count.unwrap()
    }
}

#[test]
fn a_feed_lists_its_articles_newest_first() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    for (feed, key, minutes) in [
        (a, "old", 1),
        (b, "other", 2),
        (a, "new", 3),
        (a, "done", 4),
    ] {
        let id = t.created(dated(feed, key, minutes));
        if key == "done" {
            t.store.set_done(id, true).unwrap();
        }
    }
    assert_eq!(t.titles_in(ListId::Feed(a)), "new old");
    assert_eq!(t.titles_in(ListId::Feed(b)), "other");
}

#[test]
fn old_articles_and_those_in_priority_are_listed_too() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    let articles = vec![dated(feed, "newest", 9), dated(feed, "older", 5)];
    t.store.save_items(articles, None).unwrap();
    t.store.set_feed_important(feed, true).unwrap();
    let home = t.store.home(Timestamp::now(), date(2026, 12, 28), None);
    assert_eq!(home.unwrap().priority.len(), 1);
    let page = t.store.articles_in(ListId::Feed(feed), None).unwrap();
    let shown: Vec<_> = page
        .items
        .iter()
        .map(|item| (item.title.as_deref(), item.read))
        .collect();
    assert_eq!(shown, [(Some("newest"), false), (Some("older"), true)]);
    assert!(page.items.iter().all(|item| item.reason.is_none()));
    assert_eq!(t.unread_in(feed), 1);
}

#[test]
fn a_folder_lists_what_is_in_the_folders_inside_it() {
    let t = TestStore::new();
    let feeds = ["a", "b", "c", "d"].map(|name| t.feed(name));
    let [a, b, c, d] = feeds;
    for (n, feed) in feeds.into_iter().enumerate() {
        t.created(dated(feed, &format!("of-{n}"), n as i64));
    }
    let outer = t.folder_with(None, "Outer", &[a]);
    let inner = t.folder_with(Some(outer), "Inner", &[b, c]);
    let empty = t.folder_with(None, "Empty", &[]);
    assert_eq!(t.titles_in(ListId::Folder(outer)), "of-2 of-1 of-0");
    assert_eq!(t.titles_in(ListId::Folder(inner)), "of-2 of-1");
    assert_eq!(t.titles_in(ListId::Folder(empty)), "");
    // A feed twice in the folder gives nothing twice.
    t.store
        .add_outlines(&[outline(
            "Outer",
            vec![outline("Inner", vec![feed_outline("a")])],
        )])
        .unwrap();
    assert_eq!(t.titles_in(ListId::Folder(outer)), "of-2 of-1 of-0");
    assert_eq!(t.unread_in(outer), 3);
    assert_eq!(t.titles_in(ListId::Feed(d)), "of-3");

    t.store.remove_feed(c).unwrap();
    assert_eq!(t.titles_in(ListId::Folder(outer)), "of-1 of-0");
    is_not_found(t.store.articles_in(ListId::Feed(c), None));
    is_not_found(t.store.done_all(ListId::Feed(c), None));
    t.store.remove_folder(inner).unwrap();
    is_not_found(t.store.articles_in(ListId::Folder(inner), None));
    is_not_found(t.store.articles_in(ListId::Folder(a), None));
    is_not_found(t.store.articles_in(ListId::Feed(outer), None));
}

fn outline(
    name: &str,
    children: Vec<feedstone_core::store::Outline>,
) -> feedstone_core::store::Outline {
    feedstone_core::store::Outline::Folder {
        name: name.into(),
        children,
    }
}

fn feed_outline(name: &str) -> feedstone_core::store::Outline {
    feedstone_core::store::Outline::Feed(feedstone_core::store::NewFeed {
        url: url(&format!("https://{name}.example/feed")),
        name: None,
        site: None,
    })
}

/// The same story in several feeds, which `save_items` groups by its link.
fn story(t: &TestStore, feeds: &[Uuid], key: &str, minutes: i64) -> Uuid {
    for feed in feeds {
        t.store
            .save_items(vec![dated(*feed, key, minutes)], None)
            .unwrap();
    }
    let page = t.store.articles_in(ListId::Feed(feeds[0]), None).unwrap();
    let found = page
        .items
        .iter()
        .find(|item| item.title.as_deref() == Some(key));
    let card = found.unwrap();
    assert_eq!(card.feeds.len(), feeds.len(), "one story");
    card.id
}

#[test]
fn a_story_is_listed_and_counted_once() {
    let t = TestStore::new();
    let feeds = ["a", "b", "c"].map(|name| t.feed(name));
    let [a, b, c] = feeds;
    let both = story(&t, &[a, b], "both", 1);
    let folder = t.folder_with(None, "F", &[a, b]);
    let other = t.folder_with(None, "G", &[c]);
    let lists = [ListId::Feed(a), ListId::Feed(b), ListId::Folder(folder)];
    for list in lists {
        assert_eq!(t.all(list), [both]);
    }
    assert_eq!(
        [a, b, folder, c, other].map(|id| t.unread_in(id)),
        [1, 1, 1, 0, 0]
    );

    // The one that stands for it is in a feed that is gone.
    t.store.remove_feed(a).unwrap();
    assert_eq!(t.all(ListId::Folder(folder)), [both]);
    assert_eq!([b, folder].map(|id| t.unread_in(id)), [1, 1]);
    assert!(!t.store.unread().unwrap().feeds.contains_key(&a));
    let (_, count) = t.store.done_all(ListId::Feed(b), None).unwrap();
    assert_eq!(count, 1);
    assert!(t.all(ListId::Folder(folder)).is_empty());
    assert_eq!([b, folder].map(|id| t.unread_in(id)), [0, 0]);
}

/// More than fit into what is read first, so that both ways of finding a page are used.
fn many(t: &TestStore, feed: Uuid, name: &str, count: usize, start: i64) {
    let first = t.created(dated(feed, &format!("{name}-0"), start));
    t.repeat(first, name, 0..count);
}

/// Many tests trust `repeat` to make what the app would save, but for what notices a change.
#[test]
fn a_repeated_entry_is_like_a_saved_one() {
    let shown = |is_repeated: bool| {
        let t = TestStore::new();
        let feed = t.feed("a");
        if is_repeated {
            many(&t, feed, "a", 3, 0);
        } else {
            let items = (0..3).map(|n| dated(feed, &format!("a-{n}"), n));
            t.store.save_items(items.collect(), None).unwrap();
        }
        while t.store.catch_up(10).unwrap() {}
        let sql = "SELECT json_array(sort_date, title, site_name, page_key, lead_id, shown_id, source,
                blocks, text, is_excerpt, json_remove(entry, '$.published'), lacks_pictures, origin, item_key, link,
                normalized_link, title_key, outdated)
            FROM article JOIN item ON item.article_id = article.id
            JOIN article_content ON article_content.article_id = article.id
            JOIN search_row ON search_row.article_id = article.id
            ORDER BY sort_date";
        let conn = t.sql();
        let mut statement = conn.prepare(sql).unwrap();
        let rows = statement.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect::<Vec<String>>()
    };
    let saved = shown(false);
    assert_eq!(saved.len(), 3);
    assert_eq!(shown(true), saved);
}

#[test]
fn every_page_gives_each_article_once_while_new_ones_arrive() {
    let t = TestStore::new();
    let (quiet, busy) = (t.feed("quiet"), t.feed("busy"));
    many(&t, quiet, "q", 250, 0);
    many(&t, busy, "b", 2_100, 1_000);
    let expected = t.all(ListId::Feed(quiet));
    assert_eq!(expected.len(), 250);
    let mut found = vec![];
    let mut cursor = None;
    for n in 0.. {
        let page = t.store.articles_in(ListId::Feed(quiet), cursor).unwrap();
        assert!(page.items.len() <= PAGE as usize);
        found.extend(page.items.iter().map(|item| item.id));
        t.created(dated(quiet, &format!("late-{n}"), 9_000 + n));
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(found, expected);
    let folder = t.folder_with(None, "F", &[quiet, busy]);
    let all = t.all(ListId::Folder(folder));
    assert_eq!(all.len(), 2_353);
    assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len());
    let latest = t.store.latest(2_353).unwrap();
    assert_eq!(all, latest.iter().map(|item| item.id).collect::<Vec<_>>());
}

#[test]
fn a_page_that_ends_exactly_has_no_next_one() {
    let t = TestStore::new();
    let feed = t.feed("a");
    many(&t, feed, "a", PAGE as usize, 0);
    let page = t.store.articles_in(ListId::Feed(feed), None).unwrap();
    assert_eq!((page.items.len(), page.next), (PAGE as usize, None));
}

#[test]
fn damaged_articles_do_not_end_a_list() {
    let t = TestStore::new();
    let feed = t.feed("a");
    many(&t, feed, "a", 150, 0);
    let other = t.feed("b");
    t.created(dated(other, "b", 1));
    t.change("UPDATE article SET title = CAST(x'ff' AS TEXT) WHERE title LIKE 'a-1_0'");
    t.change("UPDATE article SET sort_date = 'x' WHERE title LIKE 'a-1_5'");
    assert_eq!(t.all(ListId::Feed(feed)).len(), 140);
    assert_eq!(t.store.skipped().articles, 0, "the last page has none");
    t.store.articles_in(ListId::Feed(feed), None).unwrap();
    assert!(t.store.skipped().articles > 0);
}

// Marking all as done

#[test]
fn marking_all_as_done_marks_all_pages_and_can_be_undone() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    many(&t, a, "a", 240, 0);
    t.created(dated(b, "other", 1));
    let list = ListId::Feed(a);
    let all = t.all(list);
    // One is done already, one is saved, and one was read.
    t.store.set_done(all[0], true).unwrap();
    t.store.set_saved(all[1], true).unwrap();
    t.store.mark_read(all[2]).unwrap();
    let (at, count) = t.store.done_all(list, None).unwrap();
    assert_eq!(count, 239);
    assert!(t.all(list).is_empty());
    assert_eq!(t.all(ListId::Feed(b)).len(), 1);
    assert_eq!(t.store.saved(None).unwrap().items[0].id, all[1]);

    // Changed since: it is news again, and then done by itself.
    t.store.set_done(all[3], false).unwrap();
    t.store.set_done(all[3], true).unwrap();
    t.store.set_done(all[4], false).unwrap();
    let at = at.to_string().parse().unwrap();
    t.store.undo_done_all(at).unwrap();
    let back: HashSet<_> = t.all(list).into_iter().collect();
    let expected = all.iter().enumerate();
    let expected = expected
        .filter(|(n, _)| ![0, 3].contains(n))
        .map(|(_, id)| *id);
    assert_eq!(back, expected.collect());
    let page = t.store.articles_in(list, None).unwrap();
    let read = page
        .items
        .iter()
        .filter(|item| item.read)
        .map(|item| item.id);
    assert_eq!(read.collect::<Vec<_>>(), [all[2]]);
    assert_eq!(
        t.store
            .done_all(ListId::Folder(t.folder_with(None, "F", &[])), None)
            .unwrap()
            .1,
        0
    );
}

/// The list is that of a feed whose article does not stand for the story.
#[test]
fn marking_all_as_done_marks_the_article_that_stands_for_a_story() {
    let t = TestStore::new();
    let (a, b, c) = (t.feed("a"), t.feed("b"), t.feed("c"));
    let lead = story(&t, &[a, b, c], "one", 1);
    let done = || -> Option<String> {
        let sql = "SELECT group_concat(lower(hex(article_id))) FROM item_state
            WHERE done_at IS NOT NULL";
        t.sql().query_row(sql, [], |row| row.get(0)).unwrap()
    };
    let (at, count) = t.store.done_all(ListId::Feed(b), None).unwrap();
    assert_eq!((count, done()), (1, Some(lead.simple().to_string())));
    assert_eq!([a, b, c].map(|feed| t.unread_in(feed)), [0; 3]);

    // It leaves, and the next one stands for the story: what was done, and its Undo, stay with that.
    let mut edited = dated(a, "one", 1);
    edited.link = Some(url("https://elsewhere.example/story"));
    t.store.save_item(edited).unwrap();
    assert_eq!([a, b, c].map(|feed| t.unread_in(feed)), [1, 0, 0]);
    assert_eq!(t.all(ListId::Feed(a)), [lead]);
    assert!(t.all(ListId::Feed(b)).is_empty());
    assert_eq!(done().unwrap().len(), 32, "one article");
    t.store.undo_done_all(at).unwrap();
    assert_eq!([a, b, c].map(|feed| t.unread_in(feed)), [1; 3]);
    assert_eq!(t.all(ListId::Feed(b)), t.all(ListId::Feed(c)));
    assert_eq!(done(), None);
}

/// The site of the first feed moves its entry to the story of the second, which the user finished by
/// hand before or after all was marked. Whichever of the two is older stands for the story then.
#[test]
fn undo_leaves_what_was_finished_by_hand_when_two_stories_join() {
    for (is_older, is_before) in [(true, true), (true, false), (false, true), (false, false)] {
        let case = format!("older: {is_older}, before: {is_before}");
        let t = TestStore::new();
        let (a, b) = (t.feed("a"), t.feed("b"));
        let save = |link: &str| {
            let mut entry = dated(a, "moves", 1);
            entry.link = Some(url(link));
            t.store.save_items(vec![entry], None).unwrap();
        };
        let mut by_hand = dated(b, "by hand", 2);
        by_hand.link = Some(url("https://a.example/new"));
        if is_older {
            save("https://a.example/old");
        }
        let by_hand = t.created(by_hand);
        if !is_older {
            save("https://a.example/old");
        }
        let finish = || t.store.set_done(by_hand, true).unwrap();
        if is_before {
            finish();
        }
        let (at, count) = t.store.done_all(ListId::Feed(a), None).unwrap();
        assert_eq!(count, 1, "{case}");
        if !is_before {
            finish();
        }
        save("https://a.example/new");
        let stories = "SELECT count(*) FROM article WHERE lead_id IS NULL";
        let stories: u32 = t.sql().query_row(stories, [], |row| row.get(0)).unwrap();
        assert_eq!(stories, 1, "{case}");
        t.store.undo_done_all(at).unwrap();
        assert_eq!([a, b].map(|feed| t.unread_in(feed)), [0, 0], "{case}");
    }
}

/// Without anything by hand, Undo brings a story back whose articles were apart.
#[test]
fn undo_brings_back_a_story_that_joined_an_open_one() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    let entry = |feed, link: &str| {
        let mut entry = dated(feed, "one", 1);
        entry.link = Some(url(link));
        t.store.save_items(vec![entry], None).unwrap();
    };
    entry(a, "https://a.example/old");
    let (at, _) = t.store.done_all(ListId::Feed(a), None).unwrap();
    entry(b, "https://a.example/new");
    entry(a, "https://a.example/new");
    assert_eq!([a, b].map(|feed| t.unread_in(feed)), [0, 0]);
    t.store.undo_done_all(at).unwrap();
    assert_eq!([a, b].map(|feed| t.unread_in(feed)), [1, 1]);
}

/// A hostile feed waits until all is marked, and then moves its entry to a story of somebody else.
#[test]
fn marking_all_as_done_closes_no_story_that_the_list_did_not_show() {
    for is_there_before in [true, false] {
        let t = TestStore::new();
        let (evil, news) = (t.feed("evil"), t.feed("news"));
        let save_news = || t.store.save_item(dated(news, "story", 2)).unwrap();
        t.created(dated(evil, "bait", 1));
        if is_there_before {
            save_news();
        }
        let (at, count) = t.store.done_all(ListId::Feed(evil), None).unwrap();
        assert_eq!(count, 1);
        let mut moved = dated(evil, "bait", 1);
        moved.link = Some(url("https://news.example/story"));
        t.store.save_item(moved).unwrap();
        save_news();
        let shown = t.all(ListId::Feed(news));
        assert_eq!((shown.len(), &shown), (1, &t.all(ListId::Feed(evil))));
        assert_eq!([evil, news].map(|feed| t.unread_in(feed)), [1, 1]);
        // Undo then finds nothing of it, also after the user finished the story.
        t.store.set_done(shown[0], true).unwrap();
        t.store.undo_done_all(at).unwrap();
        assert_eq!([evil, news].map(|feed| t.unread_in(feed)), [0, 0]);
    }
}

/// What came after the list was loaded was not on the screen.
#[test]
fn marking_all_as_done_leaves_what_came_after_the_list() {
    let t = TestStore::new();
    let (a, b, c) = (t.feed("a"), t.feed("b"), t.feed("c"));
    let folder = ListId::Folder(t.folder_with(None, "F", &[a, b]));
    let moment = |list| t.store.articles_in(list, None).unwrap().moment;
    let empty = moment(folder);
    many(&t, a, "a", 150, 0);
    let elsewhere = t.created(dated(c, "story", 400));
    let first = t.store.articles_in(folder, None).unwrap();
    // The next page belongs to the first one.
    let next = t.store.articles_in(folder, first.next).unwrap();
    assert_eq!((next.items.len(), next.moment), (50, None));

    // One is newer, one has an old date, and one makes a story that was there part of the list.
    many(&t, a, "late", 1, 500);
    many(&t, b, "early", 1, -5);
    let joined = story(&t, &[b, c], "story", 400);
    assert_eq!(joined, elsewhere);
    // As text it goes to the UI and back.
    let text = first.moment.unwrap().to_string();
    let (at, count) = t.store.done_all(folder, text.parse().ok()).unwrap();
    assert_eq!(count, 150);
    assert_eq!(t.titles_in(folder), "late-0 story early-0");
    assert_eq!(t.store.done_all(folder, empty).unwrap().1, 0);
    t.store.undo_done_all(at).unwrap();
    assert_eq!(t.all(folder).len(), 153);
    // One that was read again has them.
    assert_eq!(t.store.done_all(folder, moment(folder)).unwrap().1, 153);
    for wrong in ["", "x", "1_2", "99999999999999999999"] {
        assert!(wrong.parse::<Moment>().is_err(), "{wrong}");
    }
}

/// It is still the story that the list showed.
#[test]
fn marking_all_as_done_marks_a_story_that_another_feed_joined_since() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    t.created(dated(a, "one", 1));
    let folder = ListId::Folder(t.folder_with(None, "F", &[a, b]));
    let moment = t.store.articles_in(folder, None).unwrap().moment;
    story(&t, &[b, a], "one", 1);
    assert_eq!(t.store.done_all(folder, moment).unwrap().1, 1);
    assert!(t.all(folder).is_empty());
}

/// The entry is old, but the story that it moved to was never in this list.
#[test]
fn marking_all_as_done_closes_no_story_that_an_edit_brought_since() {
    let t = TestStore::new();
    let (evil, news) = (t.feed("evil"), t.feed("news"));
    t.created(dated(evil, "bait", 1));
    t.created(dated(news, "story", 2));
    let list = ListId::Feed(evil);
    let moment = t.store.articles_in(list, None).unwrap().moment;
    let mut moved = dated(evil, "bait", 1);
    moved.link = Some(url("https://news.example/story"));
    t.store.save_item(moved).unwrap();
    assert_eq!(t.all(list), t.all(ListId::Feed(news)));
    assert_eq!(t.store.done_all(list, moment).unwrap().1, 0);
    assert_eq!(t.unread_in(news), 1);
}

/// When two addresses turn out to be one feed, its list gets the articles of the other one.
#[test]
fn marking_all_as_done_leaves_what_another_address_brought_since() {
    let t = TestStore::new();
    let old = t.store.add_feed(&url("http://a.example/feed"), "A", None);
    let new = t.store.add_feed(&url("https://a.example/feed"), "A", None);
    let (old, new) = (old.unwrap(), new.unwrap());
    t.created(dated(old, "from-old", 1));
    t.created(dated(new, "from-new", 2));
    let list = ListId::Feed(new);
    let moment = t.store.articles_in(list, None).unwrap().moment;
    let settled = t.store.settle_address(old, &url("https://a.example/feed"));
    assert_eq!(settled.unwrap(), new);
    assert_eq!(t.titles_in(list), "from-new from-old");
    assert_eq!(t.store.done_all(list, moment).unwrap().1, 1);
    assert_eq!(t.titles_in(list), "from-old");
}

/// The user had finished these stories, and only a merge opened them again. The first list showed none.
#[test]
fn marking_all_as_done_closes_no_story_that_a_merge_opened_again() {
    let link = |feed, key: &str, link: &str| {
        let mut item = dated(feed, key, 1);
        item.link = Some(url(link));
        item
    };
    let (one, two) = ("https://news.example/one", "https://news.example/two");
    type Case<'a> = (&'a str, &'a dyn Fn(&TestStore, Uuid, Uuid));
    let cases: [Case; 2] = [
        // Its feed has the page twice then, so neither stands for the story.
        ("a lead that leaves", &|t, a, _| {
            t.store.save_item(link(a, "second", one)).unwrap();
        }),
        // An edited entry must not finish the story of another feed.
        ("a lead that was edited", &|t, _, b| {
            t.store.save_item(link(b, "third", two)).unwrap();
        }),
    ];
    for (n, (case, merge)) in cases.iter().enumerate() {
        let t = TestStore::new();
        let (a, b) = (t.feed("a"), t.feed("b"));
        let lead = t.created(link(a, "first", one));
        match n {
            0 => t.store.save_item(link(b, "other", one)).unwrap(),
            _ => t.store.save_item(link(a, "first", two)).unwrap(),
        };
        let list = ListId::Folder(t.folder_with(None, "F", &[a]));
        t.store.set_done(lead, true).unwrap();
        let shown = t.store.articles_in(list, None).unwrap();
        assert!(shown.items.is_empty(), "{case}");
        merge(&t, a, b);
        assert!(t.all(list).contains(&lead), "{case}");
        assert_eq!(t.store.done_all(list, shown.moment).unwrap().1, 0, "{case}");
    }
}

/// Bringing back one of the list is no news: the user sees it there.
#[test]
fn marking_all_as_done_closes_what_the_user_opened_again() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(dated(feed, "one", 1));
    let list = ListId::Feed(feed);
    let moment = t.store.articles_in(list, None).unwrap().moment;
    t.store.set_done(id, true).unwrap();
    t.store.set_done(id, false).unwrap();
    assert_eq!(t.store.done_all(list, moment).unwrap().1, 1);
}

/// The feed that stays gets the place of the one that goes, with all that it had elsewhere.
#[test]
fn marking_all_as_done_leaves_a_feed_that_came_into_the_folder_since() {
    let t = TestStore::new();
    let add = |link| t.store.add_feed(&url(link), "A", None).unwrap();
    let (old, new) = (add("http://a.example/feed"), add("https://a.example/feed"));
    t.created(dated(new, "one", 1));
    t.created(dated(new, "two", 2));
    let list = ListId::Folder(t.folder_with(None, "F", &[old]));
    let shown = t.store.articles_in(list, None).unwrap();
    assert!(shown.items.is_empty());
    let settled = t.store.settle_address(old, &url("https://a.example/feed"));
    assert_eq!(settled.unwrap(), new);
    assert_eq!(t.titles_in(list), "two one");
    assert_eq!(t.store.done_all(list, shown.moment).unwrap().1, 0);
}

/// What was not in the folder when it was read, in every way that brings it there later.
#[test]
fn marking_all_as_done_leaves_what_the_user_brought_back_or_moved_in() {
    /// Takes the feed out of the folder, and gives what brings it back.
    type TakeOut = fn(&TestStore, Uuid, Uuid) -> Box<dyn Fn(&TestStore)>;
    let cases: [(&str, TakeOut); 4] = [
        ("a feed that was removed", |t, _, feed| {
            t.store.remove_feed(feed).unwrap();
            Box::new(move |t| t.store.restore_feed(feed).unwrap())
        }),
        ("what was marked as done elsewhere", |t, _, feed| {
            let at = t.store.done_all(ListId::Feed(feed), None).unwrap().0;
            Box::new(move |t| t.store.undo_done_all(at).unwrap())
        }),
        ("a feed that is moved", |t, folder, feed| {
            t.folder_with(None, "G", &[feed]);
            Box::new(move |t| t.store.move_node(feed, Some(folder), None).unwrap())
        }),
        ("a folder with a folder that is moved", |t, folder, feed| {
            let outer = t.folder_with(None, "G", &[]);
            t.folder_with(Some(outer), "H", &[feed]);
            Box::new(move |t| t.store.move_node(outer, Some(folder), None).unwrap())
        }),
    ];
    for (case, take_out) in cases {
        let t = TestStore::new();
        let (a, b) = (t.feed("a"), t.feed("b"));
        t.created(dated(a, "seen", 1));
        t.created(dated(b, "unseen", 2));
        let folder = t.folder_with(None, "F", &[a, b]);
        let list = ListId::Folder(folder);
        let bring_back = take_out(&t, folder, b);
        assert_eq!(t.titles_in(list), "seen", "{case}");
        let shown = t.store.articles_in(list, None).unwrap();
        bring_back(&t);
        assert_eq!(t.titles_in(list), "unseen seen", "{case}");
        assert_eq!(t.store.done_all(list, shown.moment).unwrap().1, 1, "{case}");
        assert_eq!(t.titles_in(list), "unseen", "{case}");
        // One that was read since has it.
        let moment = t.store.articles_in(list, None).unwrap().moment;
        assert_eq!(t.store.done_all(list, moment).unwrap().1, 1, "{case}");
    }
}

/// Renaming a folder or moving it in its own list brings nothing.
#[test]
fn a_folder_that_stays_inside_brings_nothing_new() {
    let t = TestStore::new();
    let feed = t.feed("a");
    t.created(dated(feed, "one", 1));
    let outer = t.folder_with(None, "F", &[]);
    let inner = t.folder_with(Some(outer), "G", &[feed]);
    let before = t.store.create_folder(Some(outer), "H").unwrap();
    let list = ListId::Folder(outer);
    let moment = t.store.articles_in(list, None).unwrap().moment;
    t.store.rename_folder(inner, "I").unwrap();
    t.store.move_node(before, Some(outer), Some(inner)).unwrap();
    t.store.restore_feed(feed).unwrap();
    assert_eq!(t.store.done_all(list, moment).unwrap().1, 1);
}

#[test]
fn marking_all_as_done_leaves_what_is_too_damaged_to_be_shown() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let ids = ["whole", "title", "date"].map(|key| t.created(dated(feed, key, 1)));
    t.change("UPDATE article SET title = CAST(x'ff' AS TEXT) WHERE title = 'title'");
    t.change("UPDATE article SET sort_date = 'x' WHERE title = 'date'");
    let list = ListId::Feed(feed);
    assert_eq!(t.all(list), [ids[0]]);
    assert_eq!(t.store.done_all(list, None).unwrap().1, 1);
    // They still count as unread. Whatever repairs them later brings them back.
    assert_eq!(t.unread_in(feed), 2);
    t.change("UPDATE article SET title = 'title' WHERE title = CAST(x'ff' AS TEXT)");
    assert_eq!(t.all(list), [ids[1]]);
}

/// Also when the clock gives the same moment again, as that of Windows does for 16 ms.
#[test]
fn two_that_follow_each_other_are_undone_by_themselves() {
    let t = TestStore::new();
    let feeds: Vec<_> = (0..20).map(|n| t.feed(&format!("f{n}"))).collect();
    for feed in &feeds {
        t.created(item(*feed, &feed.to_string()));
    }
    let mut moments = vec![];
    for feed in &feeds {
        moments.push(t.store.done_all(ListId::Feed(*feed), None).unwrap().0);
    }
    assert_eq!(moments.iter().collect::<HashSet<_>>().len(), 20);
    // No clock gives such a moment, so nothing else can be done at it.
    assert!(moments.iter().all(|at| at.subsec_nanosecond() % 1_000 > 0));
    t.store.undo_done_all(moments[7]).unwrap();
    let left: Vec<_> = feeds
        .iter()
        .filter(|feed| !t.all(ListId::Feed(**feed)).is_empty())
        .collect();
    assert_eq!(left, [&feeds[7]]);
}

/// A small file can put a feed into thousands of folders. Not once for each article.
#[test]
fn feeds_in_very_many_folders_are_counted_quickly() {
    let t = TestStore::new();
    let feeds = [t.feed("a"), t.feed("b")];
    many(&t, feeds[0], "s", 2_000, 0);
    many(&t, feeds[1], "s", 1_000, 0);
    // The stories of the second feed are also in the first one.
    let join = "UPDATE article SET lead_id = lead.id FROM article AS lead
        WHERE lead.page_key = article.page_key AND lead.rowid < article.rowid
            AND article.lead_id IS NULL";
    assert_eq!(t.sql().execute(join, []).unwrap(), 999, "all but the first");
    t.change(
        "DELETE FROM search_row WHERE article_id IN (SELECT id FROM article WHERE lead_id > '')",
    );
    let few = t.copy();
    for (t, folders) in [(&t, 5_000), (&few, 5)] {
        let sql = "WITH RECURSIVE n(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < ?1)
            INSERT INTO folder (id, name, position, updated_at, device_id)
            SELECT unhex(printf('%032x', n)), 'F', 'V', '', x'' FROM n";
        t.sql().execute(sql, [folders]).unwrap();
        for feed in feeds {
            let sql =
                "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
                SELECT randomblob(16), id, ?1, 'V', '', x'' FROM folder";
            t.sql().execute(sql, [feed.as_bytes()]).unwrap();
        }
    }
    let unread = t.store.unread().unwrap();
    assert_eq!(feeds.map(|feed| unread.feeds[&feed]), [2_000, 1_000]);
    assert_eq!(unread.folders.len(), 5_000);
    assert!(unread.folders.values().all(|count| *count == 2_000));

    // Processor time, and compared with a thousandth of the folders, so that neither other programs nor
    // a slow computer change the result. It takes about 20 times as long, and more than 500 times when
    // the folders are gone through for each story.
    let time = |t: &TestStore| {
        let (start, mut count) = (ThreadTime::now(), 0);
        loop {
            t.store.unread().unwrap();
            count += 1;
            // On Windows this clock moves in steps of 16 ms, longer than one call takes.
            let took = start.elapsed();
            if took >= Duration::from_millis(200) {
                break took / count;
            }
        }
    };
    let (many, few) = (time(&t), time(&few));
    println!("{many:?} and {few:?}");
    assert!(many < few * 100, "{many:?} and {few:?}");
}

#[test]
fn an_old_article_stays_old_when_all_is_marked_and_undone() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    let articles = vec![dated(feed, "newest", 9), dated(feed, "older", 5)];
    t.store.save_items(articles, None).unwrap();
    let list = ListId::Feed(feed);
    let (at, count) = t.store.done_all(list, None).unwrap();
    assert_eq!(count, 2);
    t.store.undo_done_all(at).unwrap();
    assert_eq!(t.titles_in(list), "newest older");
    assert_eq!(t.unread_in(feed), 1);
    // A state that sync deleted starts empty.
    t.change("UPDATE item_state SET deleted_at = 'x', saved_at = 'x', read_at = 'x'");
    t.store.done_all(list, None).unwrap();
    assert!(t.store.saved(None).unwrap().items.is_empty());
}

// Counts

#[test]
fn unread_leaves_out_what_is_read_done_or_gone() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    let ids: Vec<_> = (0..5)
        .map(|n| t.created(dated(a, &format!("a{n}"), n)))
        .collect();
    t.created(dated(b, "b", 1));
    let outer = t.folder_with(None, "Outer", &[b]);
    let inner = t.folder_with(Some(outer), "Inner", &[a]);
    let empty = t.folder_with(None, "Empty", &[]);
    t.store.mark_read(ids[0]).unwrap();
    t.store.set_done(ids[1], true).unwrap();
    let unread = t.store.unread().unwrap();
    assert_eq!(unread.feeds, HashMap::from([(a, 3), (b, 1)]));
    assert_eq!(
        unread.folders,
        HashMap::from([(outer, 4), (inner, 3), (empty, 0)])
    );
    t.store.remove_feed(a).unwrap();
    let unread = t.store.unread().unwrap();
    assert_eq!(unread.feeds, HashMap::from([(b, 1)]));
    assert_eq!(
        unread.folders,
        HashMap::from([(outer, 1), (inner, 0), (empty, 0)])
    );
}

#[test]
fn feeds_are_unchecked_until_they_were_asked() {
    let t = TestStore::new();
    let feeds: Vec<_> = (0..3).map(|n| t.new_feed(&format!("f{n}"))).collect();
    let unchecked = || t.store.unread().unwrap().unchecked;
    assert_eq!(unchecked(), 3);
    let failed = FetchState {
        failures: 1,
        last_error: Some(FeedError::Timeout),
        ..FetchState::default()
    };
    t.store.set_fetch_state(feeds[0], &failed).unwrap();
    assert_eq!(unchecked(), 2);
    t.store
        .set_fetch_state(feeds[1], &FetchState::default())
        .unwrap();
    assert_eq!(unchecked(), 1);
    t.store.remove_feed(feeds[2]).unwrap();
    assert_eq!(unchecked(), 0);
}

// Speed

/// 1,000 feeds with 100 articles each. 5,000 stories are in two feeds, and `feed 0` has only old ones.
const LIBRARY: &str = "
    CREATE TEMP TABLE entry AS
        WITH RECURSIVE n (n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM n WHERE n < 94999)
        SELECT n AS story, n AS number, n % 1000 AS feed FROM n
        UNION ALL
        SELECT n, 100000 + n, (n + 999) % 1000 FROM n WHERE n < 5000;
    INSERT INTO article (id, first_seen, sort_date, title, page_key, lead_id)
        SELECT CAST(printf('%016d', number) AS BLOB), '2026-01-01T00:00:00.000000000Z',
            strftime('%Y-%m-%dT%H:%M:%S.000000000Z', '2026-01-01',
                (story + iif(feed < 500, 0, 200000)) || ' minutes'),
            'Story ' || story, 'https://news.example/' || story,
            iif(number = story, NULL, CAST(printf('%016d', story) AS BLOB))
        FROM entry;
    INSERT INTO item (feed_id, item_key, article_id, fingerprint)
        SELECT feed.id, number, CAST(printf('%016d', number) AS BLOB), 0
        FROM entry JOIN feed ON feed.rowid = entry.feed + 1;
    INSERT INTO article_tag (article_id, source, position, display, key)
        SELECT CAST(printf('%016d', number) AS BLOB), 'feed', value,
            'Tag ' || (story + value * 7) % 500, 'tag ' || (story + value * 7) % 500
        FROM entry, json_each('[0,1,2,3,4]');
    -- One feed has 5,000 more, the newest of all.
    INSERT INTO article (id, first_seen, sort_date, title)
        SELECT CAST('busy' || printf('%012d', number) AS BLOB), '2026-01-01T00:00:00.000000000Z',
            strftime('%Y-%m-%dT%H:%M:%S.000000000Z', '2026-12-01', number || ' minutes'), 'Busy'
        FROM entry WHERE number < 5000;
    INSERT INTO item (feed_id, item_key, article_id, fingerprint)
        SELECT (SELECT id FROM feed WHERE rowid = 1000), 'busy' || number,
            CAST('busy' || printf('%012d', number) AS BLOB), 0
        FROM entry WHERE number < 5000;
    DROP TABLE entry;";

/// Run it with `cargo test --release -p feedstone-core --test it lists:: -- --ignored --nocapture`.
#[test]
#[ignore = "measures a release build"]
fn lists_of_100_000_articles_are_quick() {
    let t = TestStore::new();
    let feeds: Vec<_> = (0..1_000).map(|n| t.feed(&format!("f{n}"))).collect();
    let outer = t.folder_with(None, "All", &[]);
    let groups: Vec<_> = (0..300)
        .map(|n| {
            t.store
                .create_folder(Some(outer), &format!("F{n}"))
                .unwrap()
        })
        .collect();
    let old = t.folder_with(None, "Old", &[]);
    let some = t.folder_with(None, "Some", &[]);
    let conn = t.sql();
    let place = |feed: Uuid, folder: Uuid| {
        let sql =
            "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
            VALUES (?1, ?2, ?3, 'V', '', x'01')";
        let id = Uuid::now_v7();
        conn.execute(
            sql,
            params![id.as_bytes(), folder.as_bytes(), feed.as_bytes()],
        )
        .unwrap();
    };
    conn.execute_batch("BEGIN").unwrap();
    for (n, feed) in feeds.iter().enumerate() {
        place(*feed, groups[n % 300]);
        if n < 499 {
            place(*feed, old);
        }
        if n < 50 {
            place(*feed, some);
        }
    }
    conn.execute_batch("COMMIT").unwrap();
    conn.execute_batch(LIBRARY).unwrap();
    let measure = |what: &str, limit: u64, run: &dyn Fn()| {
        // The best of three: another program can only make it slower.
        let took = (0..3).map(|_| {
            let start = Instant::now();
            run();
            start.elapsed()
        });
        let took = took.min().unwrap();
        println!("{what}: {took:?}");
        assert!(took < Duration::from_millis(limit), "{what}: {took:?}");
    };
    let load = |list| {
        move |t: &TestStore| assert_eq!(t.store.articles_in(list, None).unwrap().items.len(), 100)
    };
    for (what, limit, list) in [
        ("one quiet feed", 200, ListId::Feed(feeds[7])),
        ("one busy feed", 200, ListId::Feed(feeds[999])),
        ("50 feeds", 200, ListId::Folder(some)),
        ("all feeds", 200, ListId::Folder(outer)),
        ("499 feeds with old articles", 1_000, ListId::Folder(old)),
    ] {
        measure(what, limit, &|| load(list)(&t));
    }
    measure("unread", 500, &|| drop(t.store.unread().unwrap()));
    measure("tree", 200, &|| drop(t.store.tree().unwrap()));
    measure("export", 200, &|| drop(t.store.export(false).unwrap()));
    let start = Instant::now();
    let (at, count) = t.store.done_all(ListId::Folder(outer), None).unwrap();
    println!("done_all: {:?} for {count}", start.elapsed());
    assert_eq!(count, 100_000);
    assert!(start.elapsed() < Duration::from_secs(2));
    measure("everything done", 200, &|| {
        assert!(
            t.store
                .articles_in(ListId::Folder(outer), None)
                .unwrap()
                .items
                .is_empty()
        );
    });
    let start = Instant::now();
    t.store.undo_done_all(at).unwrap();
    println!("undo_done_all: {:?}", start.elapsed());
    load(ListId::Folder(outer))(&t);
}
