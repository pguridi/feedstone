//! Home, reading states, subscriptions and settings, tested through real SQLite files.

mod common;

use common::{TestStore, url};
use feedstone_core::extract::metadata::{ArticleDate, Origin, Sourced};
use feedstone_core::extract::tags::clean_tags;
use feedstone_core::home::{Cursor, Home, PAGE, Page, Reason};
use feedstone_core::settings::{
    Background, Font, Language, Layout, ReaderSettings, Settings, Theme,
};
use feedstone_core::store::{
    ArticleSummary, FeedError, FeedInfo, FetchState, NewItem, Saved, Store, StoreError,
};
use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

const TODAY: Date = date(2026, 12, 27);
const TOMORROW: Date = date(2026, 12, 28);

impl TestStore {
    fn important_feed(&self, name: &str) -> Uuid {
        let feed = self.feed(name);
        self.store.set_feed_important(feed, true).unwrap();
        feed
    }

    fn save(&self, item: NewItem) -> Uuid {
        match self.store.save_item(item).unwrap() {
            Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => id,
            Saved::LeftOut => panic!("one item is within the limits"),
        }
    }

    fn articles(&self, feed: Uuid, name: &str, numbers: std::ops::Range<usize>) -> Vec<Uuid> {
        numbers.map(|n| self.save(item(feed, name, n))).collect()
    }

    fn home(&self, day: Date) -> Home {
        self.store.home(now(), day, None).unwrap()
    }

    fn done(&self, id: Uuid) {
        self.store.set_done(id, true).unwrap();
    }

    fn info(&self, feed: Uuid) -> FeedInfo {
        let infos = self.store.feed_infos().unwrap();
        infos.into_iter().find(|one| one.feed.id == feed).unwrap()
    }
}

fn now() -> Timestamp {
    "2026-12-27T12:00:00Z".parse().unwrap()
}

/// An article titled `<name>-<n>`, where a higher number is newer.
fn item(feed_id: Uuid, name: &str, n: usize) -> NewItem {
    let start: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
    let published = ArticleDate {
        at: start + SignedDuration::from_mins(n as i64),
        exact: true,
    };
    let mut item = common::item(feed_id, &format!("{name}-{n}"));
    item.metadata.published = sourced(published);
    item
}

fn sourced<T>(value: T) -> Option<Sourced<T>> {
    common::sourced(value, Origin::Feed)
}

fn ids(list: &[ArticleSummary]) -> Vec<Uuid> {
    list.iter().map(|one| one.id).collect()
}

fn newest_first(ids: &[Uuid]) -> Vec<Uuid> {
    ids.iter().rev().copied().collect()
}

// The daily set.

#[test]
fn the_daily_set_is_the_10_newest_of_important_feeds() {
    let t = TestStore::new();
    let good = t.articles(t.important_feed("good"), "good", 0..12);
    let other = t.articles(t.feed("other"), "other", 100..103);
    let home = t.home(TODAY);
    assert_eq!(ids(&home.priority), newest_first(&good[2..]));
    let rest = [newest_first(&other), newest_first(&good[..2])].concat();
    assert_eq!(ids(&home.rest.items), rest);
    assert!(home.can_show_more);
    let reasons = |list: &[ArticleSummary]| list.iter().map(|one| one.reason).collect::<Vec<_>>();
    assert_eq!(reasons(&home.priority), [Some(Reason::ImportantFeed); 10]);
    assert_eq!(reasons(&home.rest.items), [None; 5]);
}

#[test]
fn a_refresh_does_not_change_the_set_of_the_day() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let first = t.articles(feed, "a", 0..3);
    assert_eq!(t.home(TODAY).priority.len(), 3);
    let new = t.articles(feed, "a", 3..6);
    t.done(first[0]);
    for store in [&t.store, &t.reopened()] {
        let home = store.home(now(), TODAY, None).unwrap();
        assert_eq!(ids(&home.priority), newest_first(&first[1..]));
        assert_eq!(ids(&home.rest.items), newest_first(&new));
    }
}

#[test]
fn a_day_that_starts_with_old_picks_only_does_not_change_either() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let old = t.articles(feed, "a", 0..2);
    t.home(TODAY);
    t.home(TOMORROW);
    t.articles(feed, "a", 2..4);
    assert_eq!(ids(&t.home(TOMORROW).priority), newest_first(&old));
}

#[test]
fn an_empty_set_is_filled_on_the_same_day() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let articles = t.articles(feed, "a", 0..2);
    let home = t.home(TODAY);
    assert!(home.priority.is_empty() && !home.can_show_more);
    t.store.set_feed_important(feed, true).unwrap();
    assert_eq!(ids(&t.home(TODAY).priority), newest_first(&articles));
}

#[test]
fn unfinished_picks_stay_for_3_days() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let old = t.articles(feed, "a", 0..4);
    t.home(TODAY);
    t.done(old[0]);
    let new = t.articles(feed, "a", 4..20);

    // Three stay, so seven are added.
    let expected = [newest_first(&new[9..]), newest_first(&old[1..])].concat();
    for day in [TOMORROW, date(2026, 12, 29)] {
        assert_eq!(ids(&t.home(day).priority), expected, "{day}");
    }
    let home = t.home(date(2026, 12, 30));
    let picks = ids(&home.priority);
    assert_eq!(picks.len(), 10);
    for id in &old[1..] {
        assert!(!picks.contains(id));
        assert!(ids(&home.rest.items).contains(id));
    }
}

#[test]
fn a_pick_that_expired_is_not_picked_again() {
    let t = TestStore::new();
    let articles = t.articles(t.important_feed("a"), "a", 0..2);
    t.home(TODAY);
    let home = t.home(date(2027, 1, 5));
    assert!(home.priority.is_empty() && !home.can_show_more);
    assert_eq!(ids(&home.rest.items), newest_first(&articles));
}

#[test]
fn a_clock_that_goes_back_one_day_gives_no_second_set() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    t.articles(feed, "a", 0..15);
    let set = ids(&t.home(TOMORROW).priority);
    t.done(set[0]);
    for day in [TODAY, TOMORROW] {
        assert_eq!(ids(&t.home(day).priority), set[1..], "{day}");
    }
}

#[test]
fn a_clock_that_was_years_ahead_does_not_stop_the_daily_set() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let articles = t.articles(feed, "a", 0..30);
    let set = ids(&t.home(TODAY).priority);
    let wrong = ids(&t.home(date(2031, 5, 5)).priority);
    assert_eq!(wrong, newest_first(&articles[10..20]));

    // The set of today is back as it was, and the picks of the wrong day are free again.
    let home = t.home(TODAY);
    assert_eq!(ids(&home.priority), set);
    assert_eq!(ids(&home.rest.items), newest_first(&articles[..20]));
    set.iter().for_each(|id| t.done(*id));
    assert_eq!(ids(&t.home(TOMORROW).priority), wrong);
}

#[test]
fn show_more_adds_up_to_10() {
    let t = TestStore::new();
    let articles = t.articles(t.important_feed("a"), "a", 0..25);
    t.home(TODAY);
    let more = t.store.more_priority(now(), TODAY).unwrap();
    assert_eq!(ids(&more.priority), newest_first(&articles[5..]));
    assert_eq!(ids(&more.rest.items), newest_first(&articles[..5]));
    assert!(more.can_show_more);
    assert_eq!(t.home(TODAY), more);

    let all = t.store.more_priority(now(), TODAY).unwrap();
    assert_eq!(ids(&all.priority), newest_first(&articles));
    assert!(!all.can_show_more);
    // Nothing is added while so many are unfinished.
    t.articles(t.feed("a"), "a", 25..30);
    assert_eq!(t.home(TOMORROW).priority.len(), 25);
}

// Reading states.

const CHANGES: [fn(&Store, Uuid); 3] = [
    |store, id| store.mark_read(id).unwrap(),
    |store, id| store.set_done(id, true).unwrap(),
    |store, id| store.set_saved(id, true).unwrap(),
];

#[test]
fn done_leaves_both_lists_and_can_be_undone() {
    let t = TestStore::new();
    let pick = t.articles(t.important_feed("a"), "a", 0..1)[0];
    let other = t.articles(t.feed("b"), "b", 0..1)[0];
    let before = t.home(TODAY);
    t.done(pick);
    t.done(other);
    let home = t.home(TODAY);
    assert!(home.priority.is_empty() && home.rest.items.is_empty());
    assert!(t.store.article(pick).unwrap().unwrap().done);

    for id in [pick, other] {
        t.store.set_done(id, false).unwrap();
        assert!(!t.store.article(id).unwrap().unwrap().done);
    }
    assert_eq!(t.home(TODAY), before);
}

#[test]
fn read_done_and_saved_are_separate() {
    let t = TestStore::new();
    let id = t.articles(t.feed("a"), "a", 0..1)[0];
    t.store.mark_read(id).unwrap();
    let card = &t.home(TODAY).rest.items[0];
    assert!(card.read && !card.saved);
    t.store.set_saved(id, true).unwrap();
    t.done(id);
    t.store.set_done(id, false).unwrap();
    let card = &t.home(TODAY).rest.items[0];
    assert!(card.read && card.saved);
    t.store.set_saved(id, false).unwrap();
    let card = &t.home(TODAY).rest.items[0];
    assert!(card.read && !card.saved);
}

#[test]
fn a_deleted_state_comes_back_empty() {
    for (n, change) in CHANGES.iter().enumerate() {
        let t = TestStore::new();
        let id = t.articles(t.feed("a"), "a", 0..1)[0];
        CHANGES.iter().for_each(|change| change(&t.store, id));
        // As a sync would do it one day.
        let deleted = t.sql().execute("UPDATE item_state SET deleted_at = ''", []);
        assert_eq!(deleted.unwrap(), 1);
        assert!(!t.home(TODAY).rest.items[0].read);
        change(&t.store, id);
        let read = t.store.latest(1).unwrap()[0].read;
        let article = t.store.article(id).unwrap().unwrap();
        let state = [read, article.done, article.saved];
        assert_eq!(state, [n == 0, n == 1, n == 2]);
    }
}

#[test]
fn saved_articles_are_listed_even_when_done() {
    let t = TestStore::new();
    let articles = t.articles(t.feed("a"), "a", 0..4);
    // In another order than their dates.
    for n in [3, 0, 2] {
        t.store.set_saved(articles[n], true).unwrap();
    }
    t.done(articles[2]);
    let saved = t.store.saved(None).unwrap();
    assert_eq!(ids(&saved.items), [articles[3], articles[2], articles[0]]);
    assert!(saved.items.iter().all(|one| one.saved));
    assert_eq!(saved.next, None);
}

// Pages.

/// Follows the cursors, as text, until the end.
fn all_pages(first: Page, load: impl Fn(Cursor) -> Page) -> Vec<Vec<Uuid>> {
    let mut pages = vec![ids(&first.items)];
    let mut next = first.next;
    while let Some(cursor) = next {
        let page = load(cursor.to_string().parse().unwrap());
        pages.push(ids(&page.items));
        next = page.next;
    }
    pages
}

#[test]
fn pages_stay_stable_while_articles_arrive_and_leave() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let mut articles = t.articles(feed, "a", 0..240);
    // Articles of one moment, across the end of the first page.
    for n in 0..20 {
        let mut same = item(feed, "same", 1000 + n);
        same.metadata.published = item(feed, "a", 150).metadata.published;
        articles.push(t.save(same));
    }
    let first = t.home(TODAY).rest;
    let last_shown = first.items.last().unwrap().id;
    t.articles(feed, "new", 5000..5005);
    t.done(last_shown);
    let pages = all_pages(first, |cursor| {
        t.store.home(now(), TODAY, Some(cursor)).unwrap().rest
    });
    let sizes: Vec<_> = pages.iter().map(Vec::len).collect();
    assert_eq!(sizes, [100, 100, 60]);
    let mut shown = pages.concat();
    shown.sort();
    articles.sort();
    assert_eq!(shown, articles);
}

#[test]
fn a_full_last_page_has_no_next_one() {
    let t = TestStore::new();
    let articles = t.articles(t.feed("a"), "a", 0..PAGE as usize);
    for id in &articles {
        t.store.set_saved(*id, true).unwrap();
    }
    assert_eq!(t.home(TODAY).rest.next, None);
    assert_eq!(t.store.saved(None).unwrap().next, None);
    let one_more = t.articles(t.feed("a"), "a", 200..201)[0];
    t.store.set_saved(one_more, true).unwrap();
    let pages = all_pages(t.store.saved(None).unwrap(), |cursor| {
        t.store.saved(Some(cursor)).unwrap()
    });
    assert_eq!(pages[1], [articles[0]]);
}

#[test]
fn a_hostile_cursor_is_refused() {
    let id = Uuid::now_v7();
    for text in [
        String::new(),
        "_".into(),
        id.to_string(),
        format!("2026-12-27T00:00:00Z_{id}' OR 1=1 --"),
        format!("'; DROP TABLE article;--_{id}"),
        format!("{}_{id}", "9".repeat(100_000)),
    ] {
        assert!(text.parse::<Cursor>().is_err(), "{text:.80}");
    }
}

// What a list shows.

#[test]
fn an_article_has_what_the_ui_shows() {
    let t = TestStore::new();
    let feed = t.feed("the-feed");
    let mut full = item(feed, "a", 1);
    full.metadata.site_name = sourced("The site".into());
    full.metadata.authors = sourced(vec!["Zoe".into(), "Ana".into()]);
    full.tags = clean_tags(["Rust".to_string()]);
    full.is_excerpt = true;
    let full = t.save(full);
    let bare = t.save(item(feed, "a", 0));

    let cards = t.home(TODAY).rest.items;
    assert_eq!(cards, t.store.latest(2).unwrap());
    assert_eq!(cards[0].title.as_deref(), Some("a-1"));
    assert_eq!(cards[0].author.as_deref(), Some("Zoe"));
    assert_eq!(cards[0].tags[0].display, "Rust");
    assert_eq!((&*cards[0].site, &*cards[1].site), ("The site", "the-feed"));
    assert_eq!(cards[1].author, None);

    let article = |id| t.store.article(id).unwrap().unwrap();
    assert_eq!(article(full).site, "The site");
    assert_eq!(article(bare).site, "the-feed");
    assert!(article(full).is_excerpt && !article(bare).is_excerpt);
}

#[test]
fn an_article_is_an_excerpt_only_while_it_shows_one() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let with = |words: usize, is_excerpt| {
        let mut new = item(feed, "a", 0);
        new.text = "word ".repeat(words);
        new.is_excerpt = is_excerpt;
        new
    };
    let is_excerpt = |id| t.store.article(id).unwrap().unwrap().is_excerpt;
    let load_page = |id, words| {
        let page = with(words, false);
        let version = t.store.article(id).unwrap().unwrap().feed_version;
        let saved = t.store.save_page(
            id,
            version,
            page.metadata,
            page.tags,
            page.blocks,
            page.text,
        );
        saved.unwrap();
    };
    let id = t.save(with(20, true));
    assert!(is_excerpt(id));
    // The page says less, so the feed's text is shown.
    load_page(id, 5);
    assert!(is_excerpt(id));
    // The page says the same: there is no more.
    load_page(id, 20);
    assert!(!is_excerpt(id));
    load_page(id, 200);
    assert!(!is_excerpt(id));
    // An edit in the feed keeps the page.
    let mut edited = with(20, true);
    edited.metadata.title = sourced("Edited".into());
    t.save(edited);
    assert!(!is_excerpt(id));
}

#[test]
fn a_full_text_that_is_kept_does_not_become_an_excerpt() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let mut full = item(feed, "a", 0);
    full.text = "word ".repeat(100);
    let id = t.save(full);
    // The feed now sends only the start, and the store keeps the full text.
    let mut cut = item(feed, "a", 0);
    cut.is_excerpt = true;
    cut.blocks.clear();
    cut.text = "word ".repeat(5);
    assert_eq!(t.store.save_item(cut).unwrap(), Saved::Updated(id));
    assert!(!t.store.article(id).unwrap().unwrap().is_excerpt);
}

// Damage. One bad row must not empty a list or stop the app.

#[test]
fn damaged_articles_are_left_out_of_every_list() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let articles = t.articles(feed, "a", 0..130);
    for id in &articles {
        t.store.set_saved(*id, true).unwrap();
    }
    t.home(TODAY);
    // One pick, one article of the first page of the rest and the one after that page.
    for n in [125, 60, 19] {
        let title = "UPDATE article SET title = CAST(x'ff' AS TEXT) WHERE title = ?1";
        let changed = t.sql().execute(title, [format!("a-{n}")]).unwrap();
        assert_eq!(changed, 1);
    }
    let home = t.home(TODAY);
    assert_eq!(home.priority.len(), 9);
    assert_eq!(t.store.skipped().articles, 3);
    let rest = all_pages(home.rest, |cursor| {
        t.store.home(now(), TODAY, Some(cursor)).unwrap().rest
    });
    assert_eq!(rest.concat().len(), 118);
    let saved = all_pages(t.store.saved(None).unwrap(), |cursor| {
        t.store.saved(Some(cursor)).unwrap()
    });
    assert_eq!(saved.concat().len(), 127);
}

#[test]
fn a_damaged_day_counts_as_no_day() {
    let t = TestStore::new();
    t.articles(t.important_feed("a"), "a", 0..15);
    let before = t.home(TODAY);
    for day in ["'someday'", "CAST(x'ff' AS TEXT)"] {
        let damage = format!("UPDATE daily_set SET day = {day}");
        assert_eq!(t.sql().execute(&damage, []).unwrap(), 1);
        assert_eq!(t.home(TODAY), before);
    }
}

#[test]
fn a_change_repairs_a_damaged_state() {
    for column in ["read_at", "done_at", "saved_at"] {
        for change in CHANGES {
            let t = TestStore::new();
            let id = t.articles(t.feed("a"), "a", 0..1)[0];
            for change in CHANGES {
                change(&t.store, id);
            }
            let damage = format!("UPDATE item_state SET {column} = CAST(x'ff' AS TEXT)");
            assert_eq!(t.sql().execute(&damage, []).unwrap(), 1);
            change(&t.store, id);
            // The user did all three, and none is lost.
            let article = t.store.article(id).unwrap().unwrap();
            assert!(article.saved && article.done && t.store.latest(1).unwrap()[0].read);
            let good = "SELECT count(*) FROM item_state
                WHERE min(read_at, done_at, saved_at) > '2026' AND max(read_at, done_at, saved_at) < '3'";
            let good: u32 = t.sql().query_row(good, [], |row| row.get(0)).unwrap();
            assert_eq!(good, 1, "{column}");
        }
    }
}

#[test]
fn a_page_of_damaged_articles_does_not_end_a_list() {
    let t = TestStore::new();
    let articles = t.articles(t.feed("a"), "a", 0..250);
    for id in &articles {
        t.store.set_saved(*id, true).unwrap();
    }
    for (damage, count) in [
        (
            "SET title = CAST(x'ff' AS TEXT) WHERE title BETWEEN 'a-100' AND 'a-249'",
            150,
        ),
        ("SET sort_date = 'zzz' WHERE title = 'a-99'", 1),
        (
            "SET sort_date = CAST(x'ff' AS TEXT) WHERE title = 'a-98'",
            1,
        ),
    ] {
        let changed = t.sql().execute(&format!("UPDATE article {damage}"), []);
        // Also "a-11" and others are between those names.
        assert!(changed.unwrap() >= count);
    }
    let readable = |id: &Uuid| {
        let latest = t.store.latest(1000).unwrap();
        latest.iter().any(|one| one.id == *id)
    };
    let expected: Vec<_> = newest_first(&articles)
        .into_iter()
        .filter(readable)
        .collect();
    assert!(!expected.is_empty());
    let home = t.home(TODAY);
    assert_eq!(t.store.skipped().articles, articles.len() - expected.len());
    let rest = all_pages(home.rest, |cursor| {
        t.store.home(now(), TODAY, Some(cursor)).unwrap().rest
    });
    assert_eq!(rest.concat(), expected);
    let saved = all_pages(t.store.saved(None).unwrap(), |cursor| {
        t.store.saved(Some(cursor)).unwrap()
    });
    assert_eq!(saved.concat(), expected);
}

#[test]
fn a_damaged_feed_does_not_hide_the_others() {
    let t = TestStore::new();
    let (bad, good) = (t.feed("bad"), t.feed("good"));
    let site = "UPDATE feed SET site = 'nowhere' WHERE title = 'bad'";
    t.sql().execute(site, []).unwrap();
    // The site is not needed to show the feed.
    assert_eq!(t.info(bad).site, None);
    assert_eq!(t.store.skipped().feeds, 0);
    let address = "UPDATE feed SET url = 'nowhere' WHERE title = 'bad'";
    t.sql().execute(address, []).unwrap();
    let infos = t.store.feed_infos().unwrap();
    let left: Vec<_> = infos.iter().map(|one| one.feed.id).collect();
    assert_eq!(left, [good]);
    assert_eq!(t.store.skipped().feeds, 1);
}

// Feeds.

#[test]
fn removing_a_feed_hides_its_articles_and_keeps_saved_ones() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let articles = t.articles(feed, "a", 0..12);
    let other = t.articles(t.feed("b"), "b", 0..1);
    t.home(TODAY);
    t.store.set_saved(articles[0], true).unwrap();
    t.store.remove_feed(feed).unwrap();

    let home = t.home(TODAY);
    assert!(home.priority.is_empty() && !home.can_show_more);
    assert_eq!(ids(&home.rest.items), other);
    assert_eq!(ids(&t.store.saved(None).unwrap().items), [articles[0]]);
    // Not refreshed any more.
    let left: Vec<_> = t.store.feeds().unwrap().iter().map(|one| one.id).collect();
    assert_eq!(left, [t.feed("b")]);
    let infos = t.store.feed_infos().unwrap();
    assert_eq!(infos.len(), 1);
}

#[test]
fn restoring_a_feed_brings_everything_back() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let articles = t.articles(feed, "a", 0..15);
    t.home(TODAY);
    t.store.mark_read(articles[14]).unwrap();
    t.store.set_saved(articles[13], true).unwrap();
    t.done(articles[12]);
    let before = (t.home(TODAY), t.info(feed));
    t.store.remove_feed(feed).unwrap();
    t.reopened().restore_feed(feed).unwrap();
    assert_eq!((t.home(TODAY), t.info(feed)), before);
    assert!(before.1.important);
}

#[test]
fn restoring_a_feed_that_is_there_changes_nothing() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let row = || -> (String, bool) {
        let read = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?));
        let sql = "SELECT updated_at, important FROM subscription";
        t.sql().query_row(sql, [], read).unwrap()
    };
    let before = row();
    t.store.restore_feed(feed).unwrap();
    assert_eq!(row(), before);
}

#[test]
fn subscribing_again_keeps_states_but_starts_without_importance() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let articles = t.articles(feed, "a", 0..3);
    t.store.mark_read(articles[0]).unwrap();
    t.done(articles[1]);
    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.feed("a"), feed);
    assert!(!t.info(feed).important);
    let home = t.home(TODAY);
    let shown: Vec<_> = home
        .rest
        .items
        .iter()
        .map(|one| (one.id, one.read))
        .collect();
    assert_eq!(shown, [(articles[2], false), (articles[0], true)]);
    // Adding a feed that was never removed changes nothing.
    t.store.set_feed_important(feed, true).unwrap();
    t.feed("a");
    assert!(t.info(feed).important);
}

#[test]
fn a_feed_has_what_the_ui_shows() {
    let t = TestStore::new();
    let link = url("https://a.example/feed");
    let site = url("https://a.example/");
    let feed = t.store.add_feed(&link, "A", Some(&site)).unwrap();
    let articles = t.articles(feed, "a", 0..4);
    t.articles(t.feed("b"), "b", 0..9);
    t.store.mark_read(articles[0]).unwrap();
    t.done(articles[1]);
    t.store.set_saved(articles[2], true).unwrap();

    let info = t.info(feed);
    assert_eq!((&info.feed.url, &*info.feed.title), (&link, "A"));
    assert_eq!(info.site, Some(site));
    assert_eq!(
        (info.unread, info.important, info.last_error),
        (2, false, None)
    );
    assert_eq!(t.info(t.feed("b")).site, None);

    let failed = |last_error| FetchState {
        last_error,
        ..FetchState::default()
    };
    for error in [
        FeedError::NotAFeed,
        FeedError::InvalidLink,
        FeedError::BlockedAddress,
        FeedError::NotFound,
        FeedError::Network,
        FeedError::Timeout,
        FeedError::TooLarge,
        FeedError::Refused,
        FeedError::Server,
        FeedError::Storage,
        FeedError::Unknown,
    ] {
        let state = failed(Some(error));
        t.store.set_fetch_state(feed, &state).unwrap();
        assert_eq!(t.info(feed).last_error, Some(error));
    }
    // From a newer version of the app.
    t.sql()
        .execute("UPDATE fetch_state SET last_error = 'on_fire'", [])
        .unwrap();
    assert_eq!(t.info(feed).last_error, Some(FeedError::Unknown));
    t.store.set_fetch_state(feed, &failed(None)).unwrap();
    assert_eq!(t.info(feed).last_error, None);
}

#[test]
fn unknown_and_removed_ids_are_not_found() {
    let t = TestStore::new();
    let unknown = Uuid::now_v7();
    let removed = t.feed("b");
    t.store.remove_feed(removed).unwrap();
    for (n, result) in [
        t.store.set_done(unknown, true),
        t.store.set_done(unknown, false),
        t.store.set_saved(unknown, true),
        t.store.remove_feed(unknown),
        t.store.remove_feed(removed),
        t.store.restore_feed(unknown),
        t.store.set_feed_important(unknown, true),
        t.store.set_feed_important(removed, true),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            matches!(result, Err(StoreError::NotFound)),
            "{n}: {result:?}"
        );
    }
}

// Settings.

fn changed_settings() -> Settings {
    Settings {
        language: Language::Pt,
        theme: Theme::Dark,
        layout: Layout::ThreePanes,
        reader: ReaderSettings {
            font: Font::SerifAlt,
            size: 20.0,
            width: 70.0,
            spacing: 1.5,
            background: Background::Sepia,
        },
    }
}

#[test]
fn settings_survive_reopening() {
    let t = TestStore::new();
    assert_eq!(t.store.settings().unwrap(), Settings::default());
    let saved = t.store.save_settings(&changed_settings()).unwrap();
    assert_eq!(saved, changed_settings());
    assert_eq!(t.reopened().settings().unwrap(), changed_settings());
}

#[test]
fn settings_have_the_form_of_the_contract() {
    let json = serde_json::to_value(changed_settings()).unwrap();
    let expected = serde_json::json!({
        "language": "pt", "theme": "dark", "layout": "three_panes",
        "reader": { "font": "serif_alt", "size": 20.0, "width": 70.0, "spacing": 1.5,
            "background": "sepia" },
    });
    assert_eq!(json, expected);
}

#[test]
fn reader_settings_stay_within_their_limits() {
    let t = TestStore::new();
    let with = |size, width, spacing| Settings {
        reader: ReaderSettings {
            size,
            width,
            spacing,
            ..ReaderSettings::default()
        },
        ..Settings::default()
    };
    for (given, kept) in [
        (with(1.0, 1.0, 0.0), with(14.0, 48.0, 1.3)),
        (with(1e300, 1e9, 99.0), with(26.0, 90.0, 2.0)),
        (with(f64::NAN, f64::NAN, f64::NAN), Settings::default()),
        (with(f64::INFINITY, 60.0, 1.5), with(26.0, 60.0, 1.5)),
    ] {
        assert_eq!(t.store.save_settings(&given).unwrap(), kept);
        assert_eq!(t.store.settings().unwrap(), kept);
    }
}

#[test]
fn damaged_settings_fall_back_to_defaults() {
    let t = TestStore::new();
    t.store.save_settings(&changed_settings()).unwrap();
    let deep = "[".repeat(100_000);
    let default = Settings::default();
    // One bad value does not lose the others.
    let partly = Settings {
        theme: Theme::Dark,
        reader: ReaderSettings {
            size: 26.0,
            ..ReaderSettings::default()
        },
        ..Settings::default()
    };
    for (stored, expected) in [
        ("\u{0}", &default),
        ("", &default),
        ("not JSON", &default),
        ("null", &default),
        ("[1, 2]", &default),
        (&deep, &default),
        (
            r#"{"reader": 5, "theme": {"dark": null, "x": 1}}"#,
            &default,
        ),
        (
            r#"{"language": "tlh", "theme": "dark", "layout": 7, "new": true,
                "reader": {"font": "comic", "size": 900, "width": "wide", "spacing": null}}"#,
            &partly,
        ),
    ] {
        let changed = t.sql().execute("UPDATE setting SET value = ?1", [stored]);
        assert_eq!(changed.unwrap(), 1);
        assert_eq!(&t.store.settings().unwrap(), expected, "{stored:.80}");
    }
    t.store.save_settings(&changed_settings()).unwrap();
    assert_eq!(t.store.settings().unwrap(), changed_settings());
}

#[test]
fn moving_a_slider_writes_little() {
    let t = TestStore::new();
    let mut settings = changed_settings();
    let writes = || -> (u32, String) {
        let row = "SELECT count(*), max(updated_at) FROM setting";
        let read = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?));
        t.sql().query_row(row, [], read).unwrap()
    };
    for step in 0..50 {
        settings.reader.size = 14.0 + f64::from(step) / 10.0;
        t.store.save_settings(&settings).unwrap();
    }
    let after = writes();
    assert_eq!(after.0, 1);
    // Saving the same again writes nothing.
    t.store.save_settings(&settings).unwrap();
    assert_eq!(writes(), after);
}

// Speed.

#[test]
#[cfg_attr(debug_assertions, ignore = "measures a release build")]
fn home_loads_fast_with_20_000_articles() {
    let t = TestStore::new();
    let feeds: Vec<_> = (0..20).map(|n| t.feed(&format!("feed-{n}"))).collect();
    let articles: Vec<_> = (0..20_000)
        .map(|n| t.save(item(feeds[n % 20], "a", n)))
        .collect();
    let measure = |what: &str, load: &dyn Fn()| {
        // The best of three, because the computer may be busy.
        let times = (0..3).map(|_| {
            let start = std::time::Instant::now();
            load();
            start.elapsed()
        });
        let best = times.min().unwrap();
        println!("{what}: {best:?}");
        assert!(best.as_millis() < 200, "{what}: {best:?}");
    };
    let home = || drop(t.home(TODAY));
    measure("no important feed", &home);
    t.store.set_feed_important(feeds[0], true).unwrap();
    measure("one important feed", &home);
    measure("nothing saved", &|| drop(t.store.saved(None).unwrap()));
    measure("feeds", &|| drop(t.store.feed_infos().unwrap()));
    measure("settings", &|| {
        t.store.save_settings(&changed_settings()).unwrap();
        t.store.save_settings(&Settings::default()).unwrap();
    });
    let done = "INSERT INTO item_state (id, article_id, done_at, updated_at, device_id)
        SELECT randomblob(16), id, '', '', x'' FROM article WHERE id <> ?1";
    let oldest = [articles[0].as_bytes().as_slice()];
    t.sql().execute(done, oldest).unwrap();
    measure("almost everything done", &home);
}
