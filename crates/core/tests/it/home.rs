//! Home, reading states, subscriptions and settings, tested through real SQLite files.

use std::collections::{HashMap, HashSet};

use crate::common::{self, TestStore, days_ago, published_ago, url};
use feedstone_core::blocks::{Block, BlockKind};
use feedstone_core::extract::metadata::{ArticleDate, Origin, Sourced};
use feedstone_core::extract::tags::clean_tags;
use feedstone_core::home::{Cursor, Home, PAGE, Page, Reason};
use feedstone_core::settings::{
    Background, Font, Interval, Language, Layout, ReaderSettings, ReadingLanguage, Settings, Theme,
};
use feedstone_core::store::{
    ArticleSummary, Failing, FeedError, FetchState, NewItem, NewPage, Saved, Stopped, Store,
    StoreError,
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

    fn articles(&self, feed: Uuid, name: &str, numbers: std::ops::Range<usize>) -> Vec<Uuid> {
        let first = self.save(item(feed, name, numbers.start));
        let ids = self.repeat(first, name, numbers);
        // Before the days of these tests, whatever the computer's clock says.
        self.first_seen("2026-12-01T00:00:00.000000000Z");
        ids
    }

    /// Saves a page with nothing but this, for the entry that is stored.
    fn load_page(&self, id: Uuid, blocks: Vec<Block>, text: String) {
        let entry = self.store.article(id).unwrap().unwrap().feed_version;
        let saved = self.store.save_page(
            id,
            NewPage {
                blocks,
                text,
                // On the site of the feed.
                final_url: url("https://a.example/post"),
                ..common::page(entry)
            },
        );
        saved.unwrap();
    }

    fn first_seen(&self, at: &str) {
        let sql = "UPDATE article SET first_seen = ?1";
        self.sql().execute(sql, [at]).unwrap();
    }

    fn home(&self, day: Date) -> Home {
        self.store.home(now(), day, None).unwrap()
    }

    fn next_rest(&self, cursor: Cursor) -> Page {
        self.store.home(now(), TODAY, Some(cursor)).unwrap().rest
    }

    fn next_saved(&self, cursor: Cursor) -> Page {
        self.store.saved(Some(cursor)).unwrap()
    }

    fn more(&self, day: Date) -> Home {
        self.store.more_priority(now(), day).unwrap()
    }

    /// Home, after the first refresh of the day.
    fn closed_home(&self, day: Date) -> Home {
        self.home(day);
        self.store.close_day(day).unwrap();
        self.home(day)
    }

    fn done(&self, id: Uuid) {
        self.store.set_done(id, true).unwrap();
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
fn looking_at_home_picks_nothing() {
    let t = TestStore::new();
    let articles = t.articles(t.important_feed("a"), "a", 0..3);
    let seen = t.store.look_at_home(TODAY).unwrap();
    assert!(seen.priority.is_empty());
    assert_eq!(ids(&seen.rest.items), newest_first(&articles));
    // What was picked before stays.
    let home = t.home(TODAY);
    assert_eq!(ids(&home.priority), newest_first(&articles));
    t.articles(t.important_feed("b"), "b", 3..5);
    let seen = t.store.look_at_home(TODAY).unwrap();
    assert_eq!(ids(&seen.priority), ids(&home.priority));
    assert_eq!(seen.rest.items.len(), 2);
}

#[test]
fn the_set_stays_open_until_the_first_refresh_ends() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let mut articles = t.articles(feed, "a", 0..1);
    assert_eq!(ids(&t.home(TODAY).priority), articles);
    // More arrive while Home loads, and the first ones are already done.
    articles.extend(t.articles(feed, "a", 1..4));
    t.done(articles[0]);
    assert_eq!(ids(&t.home(TODAY).priority), newest_first(&articles[1..]));
    articles.extend(t.articles(feed, "a", 4..20));
    let set = ids(&t.home(TODAY).priority);
    // Nothing left it, and what is done counts.
    assert_eq!(set.len(), 9);
    assert!(articles[1..4].iter().all(|id| set.contains(id)));
    t.articles(feed, "a", 20..25);
    assert_eq!(ids(&t.home(TODAY).priority), set);
}

#[test]
fn a_later_refresh_does_not_change_the_set_of_the_day() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let first = t.articles(feed, "a", 0..3);
    assert_eq!(t.closed_home(TODAY).priority.len(), 3);
    let new = t.articles(feed, "a", 3..6);
    t.done(first[0]);
    for store in [&t.store, &t.reopened()] {
        // Each refresh of the day closes it again.
        store.close_day(TODAY).unwrap();
        let home = store.home(now(), TODAY, None).unwrap();
        assert_eq!(ids(&home.priority), newest_first(&first[1..]));
        assert_eq!(ids(&home.rest.items), newest_first(&new));
        assert!(home.can_show_more);
    }
}

#[test]
fn the_end_of_the_first_refresh_fills_the_set_once_more() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let mut articles = t.articles(feed, "a", 0..1);
    t.home(TODAY);
    // These arrive after the last load of Home.
    articles.extend(t.articles(feed, "a", 1..5));
    t.store.close_day(TODAY).unwrap();
    assert_eq!(ids(&t.home(TODAY).priority), newest_first(&articles));
}

#[test]
fn a_day_that_closed_before_home_was_opened_still_gets_its_set() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    t.store.close_day(TODAY).unwrap();
    // Nobody looked, so nothing was picked, and an empty day stays open.
    assert!(t.home(TODAY).priority.is_empty());
    t.articles(feed, "a", 0..4);
    assert_eq!(t.home(TODAY).priority.len(), 4);
    t.articles(feed, "a", 4..6);
    let set = t.closed_home(TODAY).priority;
    assert_eq!(set.len(), 6);
    t.articles(feed, "a", 6..8);
    assert_eq!(t.home(TODAY).priority, set);
    // Other days are not closed.
    assert_eq!(t.home(TOMORROW).priority.len(), 8);
}

#[test]
fn a_refresh_that_brings_nothing_leaves_the_day_open() {
    for loads_midway in [false, true] {
        let t = TestStore::new();
        let feed = t.important_feed("a");
        t.closed_home(TODAY);
        // A later refresh brings the first articles of the day.
        let mut articles = t.articles(feed, "a", 0..1);
        if loads_midway {
            assert_eq!(ids(&t.home(TODAY).priority), articles);
        }
        articles.extend(t.articles(feed, "a", 1..8));
        t.store.close_day(TODAY).unwrap();
        assert_eq!(ids(&t.home(TODAY).priority), newest_first(&articles));
    }
}

#[test]
fn a_day_that_starts_with_old_picks_only_does_not_change_either() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let old = t.articles(feed, "a", 0..2);
    t.home(TODAY);
    t.closed_home(TOMORROW);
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
fn a_wrong_clock_leaves_the_set_of_the_day_as_it_was() {
    let day = TestStore::new();
    let articles = day.articles(day.important_feed("a"), "a", 0..35);
    // Picks from the day before are part of it.
    for id in &articles[..5] {
        day.done(*id);
    }
    day.home(date(2026, 12, 26));
    day.done(articles[34]);
    let before = day.closed_home(TODAY);
    assert_eq!(before.priority.len(), 10);
    for wrong in [
        date(2026, 12, 26),
        date(2026, 12, 25),
        date(2026, 12, 24),
        date(2026, 11, 27),
        date(1970, 1, 1),
        date(2026, 12, 28),
        date(2026, 12, 30),
        date(2031, 5, 5),
        Date::MAX,
        Date::MIN,
    ] {
        for more in [false, true] {
            let t = day.copy();
            t.home(wrong);
            t.store.close_day(wrong).unwrap();
            if more {
                t.more(wrong);
            }
            t.home(wrong);
            assert_eq!(t.home(TODAY), before, "{wrong}");
        }
    }
}

#[test]
fn a_clock_that_was_ahead_does_not_use_up_picks() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let articles = t.articles(feed, "a", 0..20);
    // The very first day that the app sees is wrong.
    let wrong = date(2031, 5, 5);
    let set = ids(&t.home(wrong).priority);
    assert_eq!(t.more(wrong).priority.len(), 20);
    assert_eq!(ids(&t.home(TODAY).priority), set);
    set.iter().for_each(|id| t.done(*id));
    assert_eq!(
        ids(&t.home(TOMORROW).priority),
        newest_first(&articles[..10])
    );
}

#[test]
fn a_clock_that_was_behind_does_not_use_up_picks() {
    for wrong in [date(2026, 12, 24), date(2026, 11, 27), date(1970, 1, 1)] {
        let t = TestStore::new();
        t.articles(t.important_feed("a"), "a", 0..20);
        t.first_seen("2026-12-27T08:00:00.000000000Z");
        // Home is opened before the clock is set.
        let set = ids(&t.home(wrong).priority);
        assert_eq!(ids(&t.home(TODAY).priority), set, "{wrong}");
        // From here on they are picks like any other.
        assert!(t.more(TODAY).priority.len() == 20 && !t.home(TODAY).can_show_more);
        assert!(t.home(date(2027, 1, 5)).priority.is_empty());
    }
}

#[test]
fn articles_from_a_clock_that_was_ahead_are_not_picked_again() {
    for first_seen in ["2031-05-05T08:00:00.000000000Z", "someday"] {
        let t = TestStore::new();
        t.articles(t.important_feed("a"), "a", 0..5);
        t.first_seen(first_seen);
        assert_eq!(t.home(TODAY).priority.len(), 5);
        let home = t.home(date(2027, 1, 5));
        assert!(
            home.priority.is_empty() && !home.can_show_more,
            "{first_seen}"
        );
    }
}

#[test]
fn travelling_west_shows_yesterdays_set_again() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    t.articles(feed, "a", 0..30);
    let first = t.closed_home(TODAY);
    first.priority.iter().for_each(|one| t.done(one.id));
    let second = t.closed_home(TOMORROW);
    assert_eq!(second.priority.len(), 10);
    assert!(t.home(TODAY).priority.is_empty());
    assert_eq!(t.home(TOMORROW), second);
}

#[test]
fn show_more_adds_up_to_10() {
    let t = TestStore::new();
    let articles = t.articles(t.important_feed("a"), "a", 0..25);
    t.home(TODAY);
    let more = t.more(TODAY);
    assert_eq!(ids(&more.priority), newest_first(&articles[5..]));
    assert_eq!(ids(&more.rest.items), newest_first(&articles[..5]));
    assert!(more.can_show_more);
    assert_eq!(t.home(TODAY), more);

    let all = t.more(TODAY);
    assert_eq!(ids(&all.priority), newest_first(&articles));
    assert!(!all.can_show_more);
    // Nothing is added while so many are unfinished.
    t.articles(t.feed("a"), "a", 25..30);
    assert_eq!(t.home(TOMORROW).priority.len(), 25);
}

#[test]
fn show_more_as_the_first_call_of_a_day_only_starts_it() {
    let t = TestStore::new();
    t.articles(t.important_feed("a"), "a", 0..40);
    t.home(TODAY).priority.iter().for_each(|one| t.done(one.id));
    // The window was open past midnight.
    let home = t.more(TOMORROW);
    assert_eq!(home.priority.len(), 10);
    assert_eq!(t.home(TOMORROW), home);
    assert_eq!(t.more(TOMORROW).priority.len(), 20);
}

#[test]
fn only_a_call_without_a_cursor_starts_or_fills_a_day() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let mut articles = t.articles(feed, "a", 0..120);
    t.home(TODAY).priority.iter().for_each(|one| t.done(one.id));
    let first = t.home(TODAY).rest;
    // Midnight passes before the next page is loaded.
    let next = t.store.home(now(), TOMORROW, first.next).unwrap();
    assert!(next.priority.is_empty());
    articles.truncate(110);
    let shown = [ids(&first.items), ids(&next.rest.items)].concat();
    assert_eq!(shown, newest_first(&articles));
    // The next day is as if that call had not happened.
    assert_eq!(
        ids(&t.home(TOMORROW).priority),
        newest_first(&articles[100..])
    );
}

#[test]
fn the_reason_is_given_only_while_it_is_true() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let id = t.articles(feed, "a", 0..1)[0];
    let reason = || {
        let priority = t.home(TODAY).priority;
        assert_eq!(ids(&priority), [id]);
        priority[0].reason
    };
    assert_eq!(reason(), Some(Reason::ImportantFeed));
    t.store.set_feed_important(feed, false).unwrap();
    assert_eq!(reason(), None);
    t.store.set_feed_important(feed, true).unwrap();
    assert_eq!(reason(), Some(Reason::ImportantFeed));
    // Added again, it is a feed like any other.
    t.store.remove_feed(feed).unwrap();
    t.feed("a");
    assert_eq!(reason(), None);
}

// The daily set with chosen topics. Its articles are from the last hours of the real clock.

const LATER: Date = date(2026, 12, 29);

/// The text of a pick's reason, as it is stored.
const SPACE: &str = r#"{"topic":"space"}"#;
const IMPORTANT: &str = r#""important_feed""#;

impl TestStore {
    /// Two feeds about space, which is chosen. The first one has articles from yesterday.
    fn space(&self) -> (Vec<Uuid>, Uuid) {
        self.store.set_topics(&["space"]).unwrap();
        let old = self.posts(self.follow_known("nasa"), 30, 0..20);
        (old, self.follow_known("esa"))
    }

    fn open(&self, day: Date) -> HashSet<Uuid> {
        self.open_after(day, 0)
    }

    /// Opens Home so many minutes from now.
    fn open_after(&self, day: Date, minutes: i64) -> HashSet<Uuid> {
        let at = Timestamp::now() + SignedDuration::from_mins(minutes);
        let priority = self.store.home(at, day, None).unwrap().priority;
        priority.iter().map(|one| one.id).collect()
    }

    fn close(&self, day: Date) -> HashSet<Uuid> {
        self.store.close_day(day).unwrap();
        self.open(day)
    }

    fn show_more(&self, day: Date) -> HashSet<Uuid> {
        let priority = self
            .store
            .more_priority(Timestamp::now(), day)
            .unwrap()
            .priority;
        priority.iter().map(|one| one.id).collect()
    }
}

fn count(set: &HashSet<Uuid>, of: &[Uuid]) -> usize {
    of.iter().filter(|id| set.contains(id)).count()
}

#[test]
fn the_refresh_changes_the_set_once() {
    let t = TestStore::new();
    let (old, feed) = t.space();
    assert_eq!(count(&t.open(TODAY), &old), 10);
    // While it runs, the set is full.
    let new = t.posts(feed, 1, 0..20);
    assert_eq!(count(&t.open(TODAY), &old), 10);
    let set = t.close(TODAY);
    assert_eq!((count(&set, &old), count(&set, &new)), (5, 5));
    let home = t.store.home(Timestamp::now(), TODAY, None).unwrap();
    let dates: Vec<_> = home.priority.iter().map(|one| one.sort_date).collect();
    assert!(dates.is_sorted_by(|a, b| a >= b) && home.can_show_more);
}

#[test]
fn a_second_refresh_changes_nothing() {
    let t = TestStore::new();
    let (_, feed) = t.space();
    t.open(TODAY);
    let mut set = t.close(TODAY);
    let done = *set.iter().next().unwrap();
    t.done(done);
    set.remove(&done);
    t.posts(feed, 1, 0..20);
    assert_eq!(t.close(TODAY), set);
    assert_eq!(t.close(TODAY), set);
    assert_eq!(t.open_after(TODAY, 600), set);
}

#[test]
fn what_was_opened_saved_or_finished_stays() {
    let t = TestStore::new();
    let (_, feed) = t.space();
    let set: Vec<_> = t.open(TODAY).into_iter().collect();
    for (change, id) in CHANGES.iter().zip(&set) {
        change(&t.store, *id);
    }
    let new = t.posts(feed, 1, 0..20);
    t.close(TODAY);
    let picks: HashSet<_> = t.picks_of(TODAY).into_keys().collect();
    assert_eq!(picks.len(), 10);
    assert_eq!(count(&picks, &set[..3]), 3);
    // Those three count as turns of their feed.
    assert_eq!(count(&picks, &new), 5);
}

#[test]
fn picks_of_earlier_days_stay() {
    let t = TestStore::new();
    let (old, feed) = t.space();
    let set: Vec<_> = t.open(TODAY).into_iter().collect();
    set[..4].iter().for_each(|id| t.done(*id));
    let second = t.open(TOMORROW);
    assert_eq!((count(&second, &set), count(&second, &old)), (6, 10));
    let new = t.posts(feed, 1, 0..20);
    let second = t.close(TOMORROW);
    assert_eq!((count(&second, &set), count(&second, &new)), (6, 4));
}

#[test]
fn show_more_before_the_refresh_keeps_the_set() {
    let t = TestStore::new();
    let (_, feed) = t.space();
    t.open(TODAY);
    let set = t.show_more(TODAY);
    assert_eq!(set.len(), 20);
    t.posts(feed, 1, 0..20);
    assert_eq!(t.close(TODAY), set);
}

#[test]
fn a_refresh_before_the_first_open_changes_nothing_later() {
    let t = TestStore::new();
    let (old, feed) = t.space();
    let new = t.posts(feed, 1, 0..20);
    assert!(t.store.look_at_home(TODAY).unwrap().priority.is_empty());
    t.store.close_day(TODAY).unwrap();
    let set = t.open_after(TODAY, 4);
    assert_eq!((count(&set, &old), count(&set, &new)), (5, 5));
    t.posts(t.follow_known("universe_today"), 1, 0..20);
    assert_eq!(t.close(TODAY), set);
    assert_eq!(t.close(TODAY), set);
}

/// It fills free places, but takes nothing back.
#[test]
fn a_set_that_began_after_a_refresh_takes_new_picks_until_the_next_one() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let feed = t.follow_known("esa");
    let first = t.posts(feed, 1, 0..3);
    t.store.close_day(TODAY).unwrap();
    assert_eq!(t.open(TODAY).len(), 3);
    let new = t.posts(t.follow_known("nasa"), 1, 0..20);
    let set = t.close(TODAY);
    assert_eq!((count(&set, &first), count(&set, &new)), (3, 7));
}

/// Without a network no refresh ends.
#[test]
fn offline_the_set_stays() {
    let t = TestStore::new();
    let (old, _) = t.space();
    let set = t.open(TODAY);
    for hours in [1, 5, 12] {
        assert_eq!(t.open_after(TODAY, hours * 60), set);
    }
    // The network is there at noon.
    let new = t.posts(t.follow_known("esa"), 1, 0..20);
    let set = t.close(TODAY);
    assert_eq!((count(&set, &old), count(&set, &new)), (5, 5));
}

#[test]
fn an_article_that_was_taken_back_can_be_picked_again() {
    let t = TestStore::new();
    let (old, feed) = t.space();
    let first = t.open(TODAY);
    t.posts(feed, 1, 0..5);
    let second = t.close(TODAY);
    let back: Vec<_> = first.difference(&second).copied().collect();
    assert_eq!(back.len(), 5);
    let all = t.show_more(TODAY);
    let all = all.union(&t.show_more(TODAY)).copied().collect();
    assert_eq!((count(&all, &back), count(&all, &old)), (5, 20));
    // And those that nobody picked again are no picks of an earlier day.
    let next = t.open(TOMORROW);
    assert_eq!(next, all);
}

#[test]
fn the_reason_moves_to_the_next_day() {
    let t = TestStore::new();
    let (old, _) = t.space();
    let set = t.open(TODAY);
    let feed = t.article(old[0]).feed_id;
    let expected = (Some(feed), Some(SPACE.to_owned()));
    t.store.set_topics(&[]).unwrap();
    assert_eq!(t.open(TOMORROW), set);
    let picks = t.picks_of(TOMORROW);
    assert_eq!(picks.len(), 10);
    assert!(picks.values().all(|pick| *pick == expected), "{picks:?}");
    let home = t.store.home(Timestamp::now(), TOMORROW, None).unwrap();
    let reasons = home.priority.iter().map(|one| one.reason);
    assert!(
        reasons
            .into_iter()
            .all(|one| one == Some(Reason::Topic("space")))
    );
}

#[test]
fn the_reason_moves_with_a_merged_story() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let (list, news) = (t.feed("list"), t.follow_known("nasa"));
    let told = |feed, site: &str, link: &str| NewItem {
        link: Some(url(link)),
        origin: Some(url(&format!("https://{site}/"))),
        ..published_ago(common::item(feed, site), 1)
    };
    let story = "https://news.example/story";
    let lead = t.created(told(list, "list.example", story));
    let other = t.created(told(news, "news.example", story));
    assert_eq!(t.open(TODAY), HashSet::from([lead]));
    let pick = t.picks_of(TODAY).remove(&lead).unwrap();
    assert_eq!(pick, (Some(news), Some(SPACE.into())));
    // The list tells another story by now.
    t.save(told(list, "list.example", "https://news.example/other"));
    assert_eq!(t.picks_of(TODAY), HashMap::from([(other, pick)]));
}

#[test]
fn show_more_counts_from_zero() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let important = t.important_feed("a");
    let mine = t.posts(important, 1, 0..30);
    assert_eq!(count(&t.open(TODAY), &mine), 10);
    t.close(TODAY);
    let space = t.posts(t.follow_known("esa"), 1, 0..30);
    let all = t.show_more(TODAY);
    // From what the day has, all ten would be about space.
    assert_eq!((count(&all, &mine), count(&all, &space)), (15, 5));
}

#[test]
fn topics_chosen_after_closing_fill_free_places() {
    let t = TestStore::new();
    let mine = t.posts(t.important_feed("a"), 1, 0..4);
    let space = t.posts(t.follow_known("esa"), 1, 0..30);
    t.open(TODAY);
    let closed = t.close(TODAY);
    assert_eq!(closed, mine.iter().copied().collect());
    t.store.set_topics(&["space"]).unwrap();
    let set = t.open(TODAY);
    assert_eq!((count(&set, &mine), count(&set, &space)), (4, 6));
    // Later refreshes find no free place, and take nothing back.
    t.posts(t.follow_known("nasa"), 1, 0..30);
    assert_eq!(t.close(TODAY), set);
    t.done(space[29]);
    let rest = t.open(TODAY);
    assert_eq!(t.close(TODAY), rest);
}

/// Home is behind the settings meanwhile, and refreshes end there too.
#[test]
fn topics_chosen_one_by_one_give_the_day_of_all_at_once() {
    for is_closed in [true, false] {
        let t = TestStore::new();
        let mine = t.posts(t.important_feed("a"), 1, 0..2);
        for (id, feed) in [("esa", 1), ("rust_blog", 2)] {
            t.posts(t.follow_known(id), feed, 0..30);
        }
        t.open(TODAY);
        if is_closed {
            t.close(TODAY);
        }
        let clicks: [&[&[&str]]; 4] = [
            &[&["space", "programming"]],
            &[&["space"], &["space", "programming"]],
            &[&["programming"], &["space", "programming"]],
            // A wrong one is taken back.
            &[&["space"], &["space", "news"], &["space", "programming"]],
        ];
        for refreshes in [false, true] {
            let days = clicks.map(|clicks| {
                let mut t = t.copy();
                for ids in clicks {
                    t.store.set_topics(ids).unwrap();
                    assert_eq!(t.store.look_at_home(TODAY).unwrap().priority.len(), 2);
                    if refreshes {
                        t.store.close_day(TODAY).unwrap();
                        assert_eq!(t.picks_of(TODAY).len(), 2);
                    }
                    // The app ends, and starts again.
                    t = t.copy();
                }
                let set = t.open(TODAY);
                assert_eq!((set.len(), count(&set, &mine)), (10, 2));
                (set, t.close(TODAY))
            });
            assert!(
                days.iter().all(|day| *day == days[0]),
                "{is_closed} {refreshes}"
            );
        }
    }
}

#[test]
fn a_topic_that_is_taken_back_leaves_the_day_as_it_was() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    t.posts(feed, 1, 0..2);
    t.posts(t.follow_known("esa"), 1, 0..30);
    t.open(TODAY);
    let set = t.close(TODAY);
    // They would get the free places, if the day were open again.
    t.posts(feed, 1, 2..5);
    for refreshes in [false, true] {
        let t = t.copy();
        for ids in [&["space"][..], &[]] {
            t.store.set_topics(ids).unwrap();
            if refreshes {
                t.store.close_day(TODAY).unwrap();
            }
        }
        assert_eq!(t.open(TODAY), set);
        assert_eq!(t.close(TODAY), set);
    }
}

/// It would open the day again after each closing, until the clock gets there.
#[test]
fn a_topic_chosen_by_a_clock_that_was_ahead_does_not_open_the_day() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    t.change("UPDATE interest SET updated_at = '2031-01-01T00:00:00.000000000Z'");
    let feed = t.follow_known("esa");
    t.posts(feed, 1, 0..3);
    t.open(TODAY);
    let set = t.close(TODAY);
    assert_eq!(set.len(), 3);
    t.posts(feed, 1, 3..6);
    assert_eq!(t.open(TODAY), set);
}

#[test]
fn topics_given_to_feeds_one_by_one_give_the_day_of_all_at_once() {
    let t = TestStore::new();
    t.store.set_topics(&["space", "programming"]).unwrap();
    t.posts(t.important_feed("a"), 1, 0..2);
    let [first, second] = ["first", "second"].map(|name| {
        let feed = t.feed(name);
        t.posts(feed, 1, 0..30);
        feed
    });
    assert_eq!(t.open(TODAY).len(), 2);
    let days = [false, true].map(|refreshes| {
        let t = t.copy();
        t.choose_topic(first, "space");
        if refreshes {
            t.store.close_day(TODAY).unwrap();
            assert_eq!(t.picks_of(TODAY).len(), 2);
        }
        t.choose_topic(second, "programming");
        t.close(TODAY)
    });
    assert_eq!(days[0].len(), 10);
    assert_eq!(days[0], days[1]);
}

/// Then "Show more" follows the topics.
#[test]
fn topics_chosen_on_a_full_day_change_nothing_by_themselves() {
    let t = TestStore::new();
    t.posts(t.important_feed("a"), 1, 0..10);
    t.open(TODAY);
    let closed = t.close(TODAY);
    let space = t.posts(t.follow_known("esa"), 1, 0..10);
    t.store.set_topics(&["space"]).unwrap();
    assert_eq!(t.open(TODAY), closed);
    assert_eq!(t.close(TODAY), closed);
    assert_eq!(count(&t.show_more(TODAY), &space), 10);
}

#[test]
fn a_night_asleep_after_midnight_still_gets_the_morning() {
    let t = TestStore::new();
    let (old, feed) = t.space();
    // At half past twelve, with nobody there. The next open is in the morning, or by a clock that went back.
    for minutes in [7 * 60, 6, -60] {
        let t = t.copy();
        t.store.close_day(TODAY).unwrap();
        assert_eq!(count(&t.open_after(TODAY, minutes), &old), 10);
        let new = t.posts(feed, 1, 0..20);
        let set = t.close(TODAY);
        assert_eq!(count(&set, &new), 5, "{minutes}");
        t.posts(t.follow_known("universe_today"), 1, 0..20);
        assert_eq!(t.close(TODAY), set, "{minutes}");
    }
}

/// The app runs through midnight, or the clock is wrong for a while.
#[test]
fn the_set_of_a_day_changes_at_most_once() {
    let t = TestStore::new();
    let (_, feed) = t.space();
    t.open(TODAY);
    t.posts(feed, 1, 0..20);
    let set = t.close(TODAY);
    let picks = t.picks_of(TODAY);
    // A refresh that began before midnight ends after it.
    let tomorrow = t.open(TOMORROW);
    t.posts(t.follow_known("universe_today"), 1, 0..20);
    t.store.close_day(TODAY).unwrap();
    assert_eq!(t.open(TOMORROW), tomorrow);
    for wrong in [
        date(2026, 12, 20),
        LATER,
        date(2031, 5, 5),
        Date::MIN,
        Date::MAX,
    ] {
        t.open(wrong);
        t.store.close_day(wrong).unwrap();
        t.show_more(wrong);
        t.store.close_day(TODAY).unwrap();
        assert_eq!(t.open(TODAY), set, "{wrong}");
        assert_eq!(t.picks_of(TODAY), picks, "{wrong}");
    }
}

#[test]
fn without_topics_again_the_choice_is_that_of_before() {
    let t = TestStore::new();
    let (old, _) = t.space();
    let set = t.open(TODAY);
    let space = Some(Reason::Topic("space"));
    let feed = t.important_feed("a");
    let mine = t.posts(feed, 30, 0..15);
    t.store.set_topics(&[]).unwrap();
    // The refresh takes nothing back.
    assert_eq!(t.close(TODAY), set);
    let home = t.store.home(Timestamp::now(), TODAY, None).unwrap();
    assert!(home.priority.iter().all(|one| one.reason == space));
    let home = t.store.more_priority(Timestamp::now(), TODAY).unwrap();
    let all: HashSet<_> = home.priority.iter().map(|one| one.id).collect();
    assert_eq!((count(&all, &old), count(&all, &mine)), (10, 10));
    // Those of today say why only while it is true, and leave no trace of a turn.
    t.store.set_feed_important(feed, false).unwrap();
    let home = t.store.home(Timestamp::now(), TODAY, None).unwrap();
    for one in home.priority {
        let expected = if old.contains(&one.id) { space } else { None };
        assert_eq!(one.reason, expected);
    }
    let picks = t.picks_of(TODAY);
    assert!(
        mine.iter()
            .filter_map(|id| picks.get(id))
            .all(|pick| *pick == (None, None))
    );
}

/// A refresh ended before the first open, and the topics are gone before the next.
#[test]
fn a_day_that_began_with_topics_closes_without_them() {
    let t = TestStore::new();
    let (_, feed) = t.space();
    t.store.close_day(TODAY).unwrap();
    t.store.set_topics(&[]).unwrap();
    let mine = t.posts(t.important_feed("a"), 1, 0..3);
    let set = t.close(TODAY);
    assert_eq!(set, mine.iter().copied().collect());
    t.posts(feed, 1, 0..3);
    t.store.close_day(TODAY).unwrap();
    t.posts(t.important_feed("b"), 1, 0..3);
    assert_eq!(t.close(TODAY), set);
}

/// What the day got without topics takes turns with what comes after.
#[test]
fn picks_from_before_the_topics_count_as_turns() {
    let t = TestStore::new();
    let feed = t.important_feed("a");
    let mine = t.posts(feed, 1, 0..3);
    assert_eq!(t.open(TODAY).len(), 3);
    let more = t.posts(feed, 1, 3..30);
    let space = t.posts(t.follow_known("esa"), 1, 0..30);
    t.store.set_topics(&["space"]).unwrap();
    let set = t.open(TODAY);
    let counts = [&mine, &more, &space].map(|of| count(&set, of));
    assert_eq!(counts, [3, 2, 5]);
}

/// Home was opened offline, and the picks pass the limit of three days before the refresh ends.
#[test]
fn an_old_pick_stays_where_nothing_new_comes() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let feed = t.follow_known("esa");
    let old = t.posts(feed, 74, 0..12);
    t.change("UPDATE article SET first_seen = sort_date");
    let set = t.open_after(TODAY, -4 * 60);
    assert_eq!(count(&set, &old), 10);
    let picks = t.picks_of(TODAY);
    for new in [0, 3] {
        let t = t.copy();
        let new = t.posts(feed, 1, 100..100 + new);
        let after = t.close(TODAY);
        assert_eq!((after.len(), count(&after, &new)), (10, new.len()));
        // As they were, and closed for later refreshes.
        let stored = t.picks_of(TODAY);
        for id in after.difference(&new.iter().copied().collect()) {
            assert_eq!(stored[id], picks[id]);
        }
        t.posts(feed, 1, 200..210);
        assert_eq!(t.close(TODAY), after);
    }
}

/// Its only feed was removed before the refresh ended.
#[test]
fn a_day_that_is_empty_after_filling_is_not_closed() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let feed = t.follow_known("nasa");
    t.posts(feed, 1, 0..3);
    assert_eq!(t.open(TODAY).len(), 3);
    t.store.remove_feed(feed).unwrap();
    assert!(t.close(TODAY).is_empty());
    let other = t.follow_known("esa");
    t.posts(other, 1, 0..3);
    assert_eq!(t.open(TODAY).len(), 3);
    t.posts(other, 1, 3..6);
    assert_eq!(t.open(TODAY).len(), 6);
}

#[test]
fn only_a_pick_that_stands_and_is_of_no_later_day_is_a_turn() {
    let take_back = "UPDATE daily_pick SET deleted_at = updated_at";
    for (picked_on, change, day, is_turn) in [
        (TODAY, Some(take_back), TODAY, false),
        (LATER, None, TODAY, false),
        (TODAY, None, TOMORROW, true),
    ] {
        let t = TestStore::new();
        t.store.set_topics(&["space"]).unwrap();
        let [never, picked] = ["nasa", "esa"].map(|id| t.follow_known(id));
        t.pick_once(picked, picked_on);
        if let Some(change) = change {
            t.change(change);
        }
        let expected = if is_turn { never } else { picked };
        assert_eq!(t.last_place(day, [never, picked]), expected, "{picked_on}");
    }
}

#[test]
fn a_pick_that_is_made_again_gets_the_new_reason() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let feed = t.follow_known("nasa");
    let id = t.post(feed, "one", 1);
    t.open(TODAY);
    assert_eq!(t.picks_of(TODAY)[&id], (Some(feed), Some(SPACE.into())));
    t.store.set_feed_important(feed, true).unwrap();
    t.store.set_topics(&["rust"]).unwrap();
    t.close(TODAY);
    let important = (Some(feed), Some(IMPORTANT.into()));
    assert_eq!(t.picks_of(TODAY)[&id], important);
}

#[test]
fn an_older_pick_of_an_important_feed_has_its_reason_and_turn() {
    let t = TestStore::new();
    t.store.set_topics(&["space"]).unwrap();
    let feed = t.important_feed("a");
    let id = t.post(feed, "old", 100);
    t.open(TODAY);
    let important = (Some(feed), Some(IMPORTANT.into()));
    assert_eq!(t.picks_of(TODAY), HashMap::from([(id, important)]));
}

#[test]
fn fewer_topics_do_not_open_a_closed_day() {
    let t = TestStore::new();
    t.store.set_topics(&["rust", "space"]).unwrap();
    let feed = t.follow_known("nasa");
    t.posts(feed, 1, 0..3);
    t.open(TODAY);
    let set = t.close(TODAY);
    t.posts(feed, 1, 3..6);
    t.store.set_topics(&["space"]).unwrap();
    assert_eq!((set.len(), t.open(TODAY)), (3, set));
}

#[test]
fn new_topics_open_today_and_not_a_day_of_a_clock_that_was_ahead() {
    let t = TestStore::new();
    t.store.set_topics(&["rust"]).unwrap();
    let mine = t.posts(t.important_feed("a"), 1, 0..3);
    for day in [LATER, TODAY] {
        t.open(day);
        t.close(day);
    }
    t.change("UPDATE closed_day SET updated_at = '2031-01-01T00:00:00.000000000Z' WHERE day = '2026-12-29'");
    let space = t.posts(t.follow_known("esa"), 1, 0..3);
    t.store.set_topics(&["rust", "space"]).unwrap();
    let set = t.open(TODAY);
    assert_eq!((count(&set, &mine), count(&set, &space)), (3, 3));
    assert_eq!(count(&t.open(LATER), &space), 0);
}

#[test]
fn a_damaged_pick_does_not_keep_a_day_open() {
    let t = TestStore::new();
    let (_, feed) = t.space();
    t.open(TODAY);
    t.damage_a_pick();
    let new = t.posts(feed, 1, 0..20);
    let set = t.close(TODAY);
    assert_eq!((set.len(), count(&set, &new)), (10, 5));
    t.posts(feed, 1, 20..40);
    assert_eq!(t.close(TODAY), set);
}

/// Also when that only filled free places, or the topics were chosen after it.
#[test]
fn show_more_with_free_places_keeps_the_set() {
    for is_later in [false, true] {
        let t = TestStore::new();
        let feed = t.follow_known("esa");
        t.store.set_feed_important(feed, true).unwrap();
        if !is_later {
            t.store.set_topics(&["space"]).unwrap();
        }
        t.posts(feed, 30, 0..5);
        assert_eq!(t.open(TODAY).len(), 5);
        t.posts(feed, 30, 5..9);
        let set = t.show_more(TODAY);
        assert_eq!(set.len(), 9);
        t.store.set_topics(&["space"]).unwrap();
        let new = t.posts(t.follow_known("nasa"), 1, 0..20);
        let after = t.close(TODAY);
        assert!(after.is_superset(&set), "{is_later}");
        assert_eq!((after.len(), count(&after, &new)), (10, 1));
        t.posts(feed, 1, 20..40);
        assert_eq!(t.close(TODAY), after);
    }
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
    let pages = all_pages(first, |cursor| t.next_rest(cursor));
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
    let pages = all_pages(t.store.saved(None).unwrap(), |cursor| t.next_saved(cursor));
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

/// Posts of Mastodon and Bluesky have none, and a list of them would show only dates.
#[test]
fn an_article_without_a_title_has_its_first_words() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let post = |n, title: Option<&str>, text: &str| {
        let mut post = item(feed, "a", n);
        post.metadata.title = title.and_then(|title| sourced(title.into()));
        post.text = text.into();
        t.save(post)
    };
    post(0, None, "");
    post(1, Some("A title"), "Its text");
    post(2, None, &"long ".repeat(100_000));
    // Signs that hide or reorder text go, as in a title.
    post(3, None, "\u{202e}First\u{200b} line\n\nSecond <b>line</b>");

    let cards = t.home(TODAY).rest.items;
    let openings: Vec<_> = cards.iter().map(|card| card.opening.as_deref()).collect();
    assert_eq!(openings[0], Some("First line Second <b>line</b>"));
    assert_eq!(openings[1], Some("long ".repeat(40).trim_end()));
    assert_eq!(openings[2..], [None, None]);
    assert_eq!(cards[2].title.as_deref(), Some("A title"));
}

#[test]
fn the_first_words_are_found_wherever_they_are() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let post = |n, text: &str, blocks| {
        let mut post = item(feed, "a", n);
        post.metadata.title = None;
        (post.text, post.blocks) = (text.into(), blocks);
        t.save(post)
    };
    // What shows nothing does not hide the words after it.
    let blank = format!("{}Late words", "\n\u{200b}".repeat(1_500));
    post(0, &blank, common::paragraph(blank.clone()));
    // A post that is only a picture has the description of that.
    let picture = |alt: &str| Block {
        id: 1,
        kind: BlockKind::Image {
            src: url("https://a.example/1.png"),
            alt: alt.into(),
            caption: vec![],
        },
    };
    let pictures = BlockKind::Quote {
        blocks: vec![picture(" "), picture("A boat\u{202e}\nat sea")],
    };
    post(
        1,
        "",
        vec![Block {
            id: 0,
            kind: pictures,
        }],
    );
    let bare = post(2, "", vec![picture("")]);
    // One without words in the feed has those of its page.
    let empty = post(3, "", vec![]);
    t.load_page(
        empty,
        common::paragraph("On the page".into()),
        "On the page".into(),
    );

    let cards = t.home(TODAY).rest.items;
    let openings: Vec<_> = cards
        .iter()
        .rev()
        .map(|card| card.opening.as_deref())
        .collect();
    let expected = [
        Some("Late words"),
        Some("A boat at sea"),
        None,
        Some("On the page"),
    ];
    assert_eq!(openings, expected);
    assert_eq!(t.store.article(bare).unwrap().unwrap().opening, None);
}

/// An emoji can have several characters, and half of one is another.
#[test]
fn the_first_words_never_end_inside_an_emoji() {
    let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    for before in 194..=200 {
        let t = TestStore::new();
        let mut post = item(t.feed("a"), "a", 0);
        post.metadata.title = None;
        post.text = format!("{}{family}{family}", "a".repeat(before));
        t.save(post);
        let whole = if before <= 195 { family } else { "" };
        let expected = format!("{}{whole}", "a".repeat(before));
        let opening = t.home(TODAY).rest.items.remove(0).opening;
        assert_eq!(opening, Some(expected), "{before}");
    }
}

/// A post that was read keeps its name in the lists.
#[test]
fn the_first_words_stay_when_the_page_is_loaded() {
    let t = TestStore::new();
    let mut post = item(t.feed("a"), "a", 0);
    post.metadata.title = None;
    let post = t.save(post);
    let blocks = common::paragraph("Menu. Text of a-0".into());
    t.load_page(post, blocks, "Menu. Text of a-0".into());
    let card = &t.home(TODAY).rest.items[0];
    assert_eq!(card.opening.as_deref(), Some("Text of a-0"));
}

/// The page is on the site of the feed. That of another site is shown alone: see `merge.rs`.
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
            NewPage {
                final_url: url("https://a.example/0"),
                metadata: page.metadata,
                tags: page.tags,
                blocks: page.blocks,
                text: page.text,
                ..common::page(version)
            },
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
    // What the feed has stays known, to decide whether a page is worth loading again.
    assert!(t.store.article(id).unwrap().unwrap().feed_is_excerpt);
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
    full.lacks_pictures = true;
    let id = t.save(full);
    // The feed now sends only the start, and the store keeps the full text.
    let mut cut = item(feed, "a", 0);
    cut.is_excerpt = true;
    cut.blocks.clear();
    cut.text = "word ".repeat(5);
    assert_eq!(t.store.save_item(cut).unwrap(), Saved::Updated(id));
    let article = t.store.article(id).unwrap().unwrap();
    assert!(!article.is_excerpt && !article.feed_is_excerpt);
    assert!(article.feed_lacks_pictures);
}

#[test]
fn a_change_of_only_the_excerpt_mark_is_saved() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let mut excerpt = item(feed, "a", 0);
    excerpt.is_excerpt = true;
    let id = t.save(excerpt);
    assert!(t.store.article(id).unwrap().unwrap().is_excerpt);
    let full = item(feed, "a", 0);
    assert_eq!(t.store.save_item(full).unwrap(), Saved::Updated(id));
    assert!(!t.store.article(id).unwrap().unwrap().is_excerpt);
}

#[test]
fn missing_pictures_are_remembered_and_are_no_excerpt() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.save(item(feed, "a", 0));
    let article = || t.store.article(id).unwrap().unwrap();
    assert!(!article().feed_lacks_pictures);
    let mut lacking = item(feed, "a", 0);
    lacking.lacks_pictures = true;
    // An article from before the app noticed it.
    assert_eq!(t.store.save_item(lacking).unwrap(), Saved::Updated(id));
    assert!(article().feed_lacks_pictures && !article().is_excerpt);
    assert_eq!(
        t.store.save_item(item(feed, "a", 0)).unwrap(),
        Saved::Updated(id)
    );
    assert!(!article().feed_lacks_pictures);
}

/// So many images, inside a quote.
fn images(count: usize) -> Vec<Block> {
    let src = url("https://a.example/a.png");
    let (alt, caption) = (String::new(), vec![]);
    let kind = BlockKind::Image { src, alt, caption };
    let blocks = vec![Block { id: 1, kind }; count];
    let kind = BlockKind::Quote { blocks };
    vec![Block { id: 0, kind }]
}

/// Paragraphs of a long text, by their numbers.
fn paragraphs(numbers: impl IntoIterator<Item = usize>) -> String {
    let lines = numbers.into_iter();
    lines
        .map(|n| format!("Paragraph {n} here, end.\n"))
        .collect()
}

/// Saves an entry and then its page, and returns the text that is shown.
fn shown_text(new: NewItem, page: Vec<Block>, page_text: String) -> &'static str {
    let t = TestStore::new();
    let new = NewItem {
        feed_id: t.feed("a"),
        ..new
    };
    let feed = new.blocks.clone();
    let id = t.save(new);
    t.load_page(id, page.clone(), page_text);
    let shown = t.store.article(id).unwrap().unwrap().blocks;
    match shown {
        shown if shown == feed => "feed",
        shown if shown == page => "page",
        _ => "neither",
    }
}

#[test]
fn a_page_with_the_missing_pictures_needs_the_text_of_the_feed() {
    let shown = |images_in_feed, images_in_page, page_text: String| {
        let mut new = item(Uuid::nil(), "a", 0);
        new.text = paragraphs(0..60);
        new.blocks.extend(images(images_in_feed));
        new.lacks_pictures = true;
        shown_text(new, images(images_in_page), page_text)
    };
    let all = || paragraphs(0..60);
    assert_eq!(shown(0, 1, all()), "page");
    // Spaces and marks change on the way, and the page adds captions.
    let page = all().replace(", end.\n", ",\u{a0} “End” \nA caption\n");
    assert_eq!(shown(0, 1, page), "page");

    // Without one line or the end, in another order, or about something else.
    let page = paragraphs((0..60).filter(|n| *n != 30));
    assert_eq!(shown(0, 1, page), "feed");
    assert_eq!(shown(0, 1, paragraphs(0..57)), "feed");
    assert_eq!(shown(0, 1, paragraphs((30..60).chain(0..30))), "feed");
    assert_eq!(shown(0, 1, paragraphs(100..200)), "feed");
    // With fewer pictures than the feed, or none.
    assert_eq!(shown(5, 1, all()), "feed");
    assert_eq!(shown(5, 5, all()), "page");
    assert_eq!(shown(0, 0, all() + "More."), "feed");
}

/// The page may be an old copy, from before a correction.
#[test]
fn a_page_with_one_other_word_does_not_replace_the_text() {
    let shown = |feed: &str, page: &str| {
        let text = |line: &str| paragraphs(0..100) + line + "\n" + &paragraphs(100..200);
        let mut new = item(Uuid::nil(), "a", 0);
        new.text = text(feed);
        new.lacks_pictures = true;
        shown_text(new, images(1), text(page))
    };
    for (feed, page) in [
        ("Two people died.", "Twelve people died."),
        ("2 people died", "12 people died"),
        ("12 people died", "2 people died"),
        ("2 people", "2,000 people"),
        ("2 3 people", "23 people"),
        ("1.5 million", "15 million"),
        ("It fell by 3%", "It fell by 3"),
        ("-3%", "3%"),
        ("It cost $5", "It cost €5"),
        ("Legal", "Illegal"),
        ("Culpable", "Inculpable"),
        ("Two people died.", "It is false that two people died."),
        ("Correction: she was dismissed.", ""),
    ] {
        assert_eq!(shown(feed, page), "feed", "{feed} / {page}");
        assert_eq!(shown(feed, feed), "page", "{feed}");
    }
    // Marks beside words, and the kind of a space, change on the way.
    let feed = "“It’s 5\u{a0}% so far” – Ana";
    assert_eq!(shown(feed, "\"It's 5 % so far\" - Ana"), "page");
}

#[test]
fn an_excerpt_without_its_pictures_gives_way_to_a_longer_page() {
    let mut new = item(Uuid::nil(), "a", 0);
    new.text = paragraphs(0..2);
    (new.lacks_pictures, new.is_excerpt) = (true, true);
    assert_eq!(shown_text(new, images(0), paragraphs(5..20)), "page");
}

#[test]
fn a_corrected_text_is_not_hidden_by_its_old_page() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let with_end = |end: &str, is_excerpt: bool| {
        let mut new = item(feed, "a", 0);
        new.blocks = common::paragraph(paragraphs(0..60) + end);
        new.text = paragraphs(0..60) + end;
        (new.lacks_pictures, new.is_excerpt) = (!is_excerpt, is_excerpt);
        new
    };
    let id = t.save(with_end("Twelve people died.", false));
    let article = || t.store.article(id).unwrap().unwrap();
    let load = || {
        let text = paragraphs(0..60) + "Twelve people died.\nTwo people died.\nMore.";
        t.load_page(id, images(1), text);
    };
    load();
    assert_eq!(article().blocks, images(1));

    let corrected = with_end("Two people died.", false);
    let blocks = corrected.blocks.clone();
    t.save(corrected);
    assert!(article().page_outdated);
    assert_eq!(article().blocks, blocks);
    assert_eq!(article().metadata.word_count, 60 * 4 + 3);
    load();
    assert_eq!(article().blocks, images(1));

    // An excerpt has too little to replace the whole text of a page.
    t.save(with_end("An excerpt.", true));
    load();
    t.save(with_end("An edited excerpt.", true));
    assert!(article().page_outdated);
    assert_eq!(article().blocks, images(1));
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
    let rest = all_pages(home.rest, |cursor| t.next_rest(cursor));
    assert_eq!(rest.concat().len(), 118);
    let saved = all_pages(t.store.saved(None).unwrap(), |cursor| t.next_saved(cursor));
    assert_eq!(saved.concat().len(), 127);
}

#[test]
fn a_damaged_day_counts_as_no_day() {
    let closed = TestStore::new();
    let articles = closed.articles(closed.important_feed("a"), "a", 0..25);
    closed.closed_home(TODAY);
    for table in ["closed_day", "daily_pick"] {
        for day in ["'someday'", "''", "CAST(x'ff' AS TEXT)"] {
            let t = closed.copy();
            // One of the picks, or the only day.
            let damage =
                format!("UPDATE {table} SET day = {day} WHERE id = (SELECT max(id) FROM {table})");
            t.change(&damage);
            let kept = if table == "closed_day" { 10 } else { 9 };
            assert_eq!(t.home(TODAY).priority.len(), kept, "{table} {day}");
            t.store.close_day(TODAY).unwrap();
            let home = t.home(TOMORROW);
            assert_eq!(home.priority.len(), 10, "{table} {day}");
            assert_eq!(home.rest.items.len(), articles.len() - 10);
        }
    }
}

#[test]
fn a_pick_with_a_damaged_first_day_does_not_stop_the_next_day() {
    let t = TestStore::new();
    t.articles(t.important_feed("a"), "a", 0..10);
    t.home(TODAY);
    let damage = "UPDATE daily_pick SET first_day = CAST(x'ff' AS TEXT)
        WHERE id = (SELECT max(id) FROM daily_pick)";
    t.change(damage);
    let home = t.home(TOMORROW);
    assert_eq!((home.priority.len(), home.rest.items.len()), (9, 1));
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
            t.change(&damage);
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
    let readable = ids(&t.store.latest(1000).unwrap());
    let mut expected = newest_first(&articles);
    expected.retain(|id| readable.contains(id));
    assert!(!expected.is_empty());
    let home = t.home(TODAY);
    assert_eq!(t.store.skipped().articles, articles.len() - expected.len());
    let rest = all_pages(home.rest, |cursor| t.next_rest(cursor));
    assert_eq!(rest.concat(), expected);
    let saved = all_pages(t.store.saved(None).unwrap(), |cursor| t.next_saved(cursor));
    assert_eq!(saved.concat(), expected);
}

#[test]
fn a_damaged_feed_does_not_hide_the_others() {
    let t = TestStore::new();
    let (bad, good) = (t.feed("bad"), t.feed("good"));
    let site = "UPDATE feed SET site = 'nowhere' WHERE title = 'bad'";
    t.change(site);
    // The site is not needed to show the feed.
    assert_eq!(t.info(bad).site, None);
    assert_eq!(t.store.skipped().feeds, 0);
    let address = "UPDATE feed SET url = 'nowhere' WHERE title = 'bad'";
    t.change(address);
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
    t.never_added(feed);
    let articles = t.articles(feed, "a", 0..4);
    t.articles(t.feed("b"), "b", 0..9);
    t.store.mark_read(articles[0]).unwrap();
    t.done(articles[1]);
    t.store.set_saved(articles[2], true).unwrap();

    let info = t.info(feed);
    assert_eq!((&info.feed.url, &*info.feed.title), (&link, "A"));
    assert_eq!(info.site, Some(site));
    assert_eq!(
        (t.store.unread().unwrap().feeds[&feed], info.important),
        (2, false)
    );
    assert_eq!(info.last_error, None);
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
        FeedError::Gone,
        FeedError::OtherFeed,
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
fn feed_infos_tell_who_stopped() {
    let t = TestStore::new();
    let (works, fails, stopped) = (t.feed("works"), t.feed("fails"), t.feed("stopped"));
    let (since, at) = (days_ago(40), days_ago(3));
    let failing = FetchState {
        failures: 12,
        last_error: Some(FeedError::Gone),
        failing: Failing {
            since: Some(since),
            days: 12,
            ..Failing::default()
        },
        ..FetchState::default()
    };
    t.store.set_fetch_state(fails, &failing).unwrap();
    let state = FetchState {
        stopped_at: Some(at),
        ..failing
    };
    t.store.set_fetch_state(stopped, &state).unwrap();
    assert_eq!(t.info(works).stopped, None);
    assert_eq!(t.info(fails).stopped, None);
    assert_eq!(t.info(stopped).stopped, Some(Stopped { at, since }));

    // Without a first day, it has not worked since it stopped at the latest.
    for damage in ["NULL", "'long ago'"] {
        t.change(&format!("UPDATE fetch_state SET failing_since = {damage}"));
        assert_eq!(t.info(stopped).stopped, Some(Stopped { at, since: at }));
    }
    // One that is damaged is asked like any other.
    t.change("UPDATE fetch_state SET stopped_at = 'zzz'");
    assert_eq!(t.info(stopped).stopped, None);
    assert_eq!(t.store.fetch_state(stopped).unwrap().stopped_at, None);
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
        check_updates: false,
        reading: vec![ReadingLanguage::Es],
        interval: Interval::H3,
        closed_folders: vec!["b".into(), "a".into()],
        keep_running: false,
        playback_speed: 1.5,
        list_pictures: false,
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
        "check_updates": false,
        "reading": ["es"],
        "interval": "h3",
        "closed_folders": ["b", "a"],
        "keep_running": false,
        "playback_speed": 1.5,
        "list_pictures": false,
    });
    assert_eq!(json, expected);
}

#[test]
fn closed_folders_are_bounded() {
    let t = TestStore::new();
    let with = |closed_folders| Settings {
        closed_folders,
        ..Settings::default()
    };
    let kept = |ids| {
        let saved = t.store.save_settings(&with(ids)).unwrap();
        assert_eq!(t.store.settings().unwrap(), saved);
        saved.closed_folders
    };
    let longest = "é".repeat(64);
    let ids = ["b", "a", "b", "", &longest, &(longest.clone() + "x")].map(String::from);
    assert_eq!(kept(ids.into()), ["b", "a", &longest]);
    let many: Vec<_> = (0..10_001).map(|n| n.to_string()).collect();
    assert_eq!(kept(many.clone()), many[..10_000]);

    // From before there were any, damaged, and from a UI that does not send them.
    for (stored, expected) in [
        (r#"{"theme": "dark"}"#, vec![]),
        (r#"{"theme": "dark", "closed_folders": 7}"#, vec![]),
        (
            r#"{"theme": "dark", "closed_folders": ["a", 7, null]}"#,
            vec!["a"],
        ),
    ] {
        let sql = "UPDATE setting SET value = ?1";
        assert_eq!(t.sql().execute(sql, [stored]).unwrap(), 1);
        let settings = t.store.settings().unwrap();
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.closed_folders, expected);
    }
    let mut sent = serde_json::to_value(Settings::default()).unwrap();
    sent.as_object_mut().unwrap().remove("closed_folders");
    let read: Settings = serde_json::from_value(sent).unwrap();
    assert_eq!(read, Settings::default());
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
fn speed_stays_in_its_limits() {
    let t = TestStore::new();
    let with = |playback_speed| Settings {
        playback_speed,
        ..Settings::default()
    };
    for (given, kept) in [
        (0.0, 0.5),
        (9.0, 3.0),
        (-1.0, 0.5),
        (1.25, 1.25),
        (f64::INFINITY, 3.0),
        (f64::NAN, 1.0),
    ] {
        assert_eq!(t.store.save_settings(&with(given)).unwrap(), with(kept));
        assert_eq!(t.store.settings().unwrap(), with(kept));
    }
    // From before there was any, damaged, and from a UI that does not send them.
    for (stored, speed, keeps_running) in [
        (r#"{"theme": "dark"}"#, 1.0, true),
        (
            r#"{"theme": "dark", "playback_speed": 0, "keep_running": false}"#,
            0.5,
            false,
        ),
        (
            r#"{"theme": "dark", "playback_speed": "fast", "keep_running": 1}"#,
            1.0,
            true,
        ),
    ] {
        let sql = "UPDATE setting SET value = ?1";
        assert_eq!(t.sql().execute(sql, [stored]).unwrap(), 1);
        let expected = Settings {
            theme: Theme::Dark,
            keep_running: keeps_running,
            ..with(speed)
        };
        assert_eq!(t.store.settings().unwrap(), expected);
    }
    let mut sent = serde_json::to_value(Settings::default()).unwrap();
    for name in ["playback_speed", "keep_running"] {
        sent.as_object_mut().unwrap().remove(name).unwrap();
    }
    let read: Settings = serde_json::from_value(sent).unwrap();
    assert_eq!(read, Settings::default());
}

/// Also from before there was the choice, damaged, and from a UI that does not send it.
#[test]
fn lists_have_pictures_unless_the_user_wants_none() {
    let t = TestStore::new();
    t.store.save_settings(&Settings::default()).unwrap();
    for (stored, expected) in [
        (r#"{"theme": "dark"}"#, true),
        (r#"{"theme": "dark", "list_pictures": 0}"#, true),
        (r#"{"theme": "dark", "list_pictures": false}"#, false),
    ] {
        let sql = "UPDATE setting SET value = ?1";
        assert_eq!(t.sql().execute(sql, [stored]).unwrap(), 1);
        let settings = t.store.settings().unwrap();
        assert_eq!(
            (settings.theme, settings.list_pictures),
            (Theme::Dark, expected)
        );
    }
    let mut sent = serde_json::to_value(Settings::default()).unwrap();
    sent.as_object_mut()
        .unwrap()
        .remove("list_pictures")
        .unwrap();
    let read: Settings = serde_json::from_value(sent).unwrap();
    assert_eq!(read, Settings::default());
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

#[test]
fn settings_that_are_not_text_are_the_defaults() {
    let t = TestStore::new();
    t.store.save_settings(&changed_settings()).unwrap();
    let damage = "UPDATE setting SET value = CAST(x'ff' AS TEXT)";
    t.change(damage);
    assert_eq!(t.store.settings().unwrap(), Settings::default());
    let saved = t.store.save_settings(&changed_settings()).unwrap();
    assert_eq!(t.store.settings().unwrap(), saved);
}
