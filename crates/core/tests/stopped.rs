//! On which days a failure counts, with a clock that the test sets.

mod common;

use common::{TestStore, item, sourced, url};
use feedstone_core::extract::metadata::{ArticleDate, Origin};
use feedstone_core::fetch::FetchError;
use feedstone_core::pipeline::{PipelineError, Sign, is_due, sign_of};
use feedstone_core::sources::SourceError;
use feedstone_core::store::{FeedError, FetchState, NewItem, StoreError, Traits};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

/// A feed, and the clock.
struct Failing {
    t: TestStore,
    feed: Uuid,
    now: Timestamp,
}

fn hours(count: i64) -> SignedDuration {
    SignedDuration::from_hours(count)
}

impl Failing {
    fn new() -> Failing {
        let t = TestStore::new();
        Failing {
            feed: t.feed("a"),
            t,
            now: Timestamp::now(),
        }
    }

    fn state(&self) -> FetchState {
        self.t.store.fetch_state(self.feed).unwrap()
    }

    /// Fails, and then so many hours pass.
    fn fails(&mut self, sign: Sign, then: i64) {
        let state = self.state();
        let state = FetchState {
            failures: state.failures + 1,
            last_error: Some(FeedError::Server),
            ..state
        };
        self.t.store.set_fetch_state(self.feed, &state).unwrap();
        self.t
            .store
            .count_failure(self.feed, sign, self.now)
            .unwrap();
        self.now += hours(then);
    }

    fn counted(&self) -> (u32, u32) {
        let failing = self.state().failing;
        (failing.days, failing.gone_days)
    }

    fn is_stopped(&self) -> bool {
        self.state().stopped_at.is_some()
    }
}

#[test]
fn three_days_of_410_stop_a_feed() {
    let mut a = Failing::new();
    a.fails(Sign::Gone, 24);
    a.fails(Sign::Gone, 24);
    assert_eq!((a.counted(), a.is_stopped()), ((2, 2), false));
    a.fails(Sign::Gone, 0);
    assert_eq!(a.counted(), (3, 3));
    let state = a.state();
    assert_eq!(state.stopped_at, Some(a.now));
    assert_eq!(state.failing.since, Some(a.now - hours(48)));
    assert_eq!(state.next_at, Some(a.now + hours(30 * 24)));
}

#[test]
fn one_afternoon_of_410_does_not() {
    let mut a = Failing::new();
    for _ in 0..20 {
        a.fails(Sign::Gone, 1);
    }
    assert_eq!((a.counted(), a.is_stopped()), ((1, 1), false));
    // For another error 20 hours are another day, because feeds are not asked at the same time each day.
    a.fails(Sign::Failed, 0);
    assert_eq!(a.counted(), (2, 0));
}

#[test]
fn a_410_between_other_errors_starts_again() {
    let mut a = Failing::new();
    a.fails(Sign::Gone, 24);
    a.fails(Sign::Gone, 1);
    // Also on a day that counts already.
    a.fails(Sign::Failed, 23);
    assert_eq!(a.counted(), (2, 0));
    a.fails(Sign::Gone, 24);
    a.fails(Sign::Gone, 24);
    assert_eq!((a.counted(), a.is_stopped()), ((4, 2), false));
    a.fails(Sign::Gone, 0);
    assert!(a.is_stopped());
}

#[test]
fn thirty_days_and_ten_failures_stop_a_feed() {
    let mut a = Failing::new();
    for _ in 0..30 {
        a.fails(Sign::Failed, 24);
        assert!(!a.is_stopped());
    }
    a.fails(Sign::Failed, 0);
    assert_eq!((a.counted(), a.is_stopped()), ((31, 0), true));
}

/// A computer that is seldom on, or slept for weeks.
#[test]
fn thirty_days_with_fewer_than_ten_failures_do_not() {
    let mut a = Failing::new();
    for _ in 0..9 {
        a.fails(Sign::Failed, 24 * 21);
        assert!(!a.is_stopped());
    }
    a.fails(Sign::Failed, 0);
    assert!(a.is_stopped());
}

#[test]
fn a_bad_week_does_not() {
    let mut a = Failing::new();
    for _ in 0..7 * 24 {
        a.fails(Sign::Failed, 1);
    }
    assert!(!a.is_stopped());
    // Neither do ten days in a fortnight.
    for _ in 0..7 {
        a.fails(Sign::Failed, 24);
    }
    assert!(a.counted().0 >= 10 && !a.is_stopped());
}

/// Also a failure that is counted late, after the feed worked again or was followed again.
#[test]
fn a_feed_that_works_by_now_is_not_counted() {
    let mut a = Failing::new();
    a.fails(Sign::Gone, 24);
    for state in [
        FetchState::default(),
        FetchState {
            next_at: Some(a.now),
            ..FetchState::default()
        },
    ] {
        a.t.store.set_fetch_state(a.feed, &state).unwrap();
        a.t.store.count_failure(a.feed, Sign::Gone, a.now).unwrap();
        assert_eq!(a.state(), state);
    }
}

#[test]
fn a_clock_a_year_ahead_stops_nothing() {
    let year = 365 * 24;
    let mut a = Failing::new();
    let start = a.now;
    for _ in 0..5 {
        a.fails(Sign::Failed, 24);
    }
    // For a day.
    a.now += hours(year);
    a.fails(Sign::Failed, 24);
    assert_eq!((a.counted(), a.is_stopped()), ((6, 0), false));
    a.now -= hours(year);
    a.fails(Sign::Failed, 0);
    // The day of the wrong clock counts, but its time is mended.
    let failing = a.state().failing;
    assert_eq!((failing.days, failing.counted_at), (6, Some(a.now)));
    assert_eq!(failing.since, Some(start));
    a.now += hours(24);
    a.fails(Sign::Failed, 0);
    assert_eq!((a.counted(), a.is_stopped()), ((7, 0), false));
}

/// Nine days, or two of 410, are then one short of enough.
#[test]
fn a_clock_a_year_ahead_adds_no_last_day() {
    let year = 365 * 24;
    for (sign, days) in [(Sign::Failed, 9), (Sign::Gone, 2)] {
        let mut a = Failing::new();
        for _ in 0..days {
            a.fails(sign, 24);
        }
        a.now += hours(year);
        a.fails(sign, 1);
        assert_eq!((a.counted().0, a.is_stopped()), (days + 1, false));
        a.now -= hours(year);
        a.fails(Sign::Failed, 0);
        assert!(!a.is_stopped());
    }
}

#[test]
fn what_began_while_the_clock_was_ahead_begins_now() {
    let year = 365 * 24;
    let mut a = Failing::new();
    a.now += hours(year);
    a.fails(Sign::Gone, 24);
    a.now -= hours(year);
    a.fails(Sign::Gone, 0);
    assert_eq!(a.counted(), (1, 1));
    let failing = a.state().failing;
    assert_eq!(
        (failing.since, failing.counted_at),
        (Some(a.now), Some(a.now))
    );
}

#[test]
fn a_removed_or_unknown_feed_and_one_at_home_are_not_counted() {
    let mut a = Failing::new();
    a.fails(Sign::Gone, 24);
    a.t.store.remove_feed(a.feed).unwrap();
    a.fails(Sign::Gone, 24);
    assert_eq!(a.counted(), (1, 1));
    let store = &a.t.store;
    store
        .count_failure(Uuid::now_v7(), Sign::Gone, a.now)
        .unwrap();
    let allowed = store
        .add_feed(&url("https://nas.example/feed"), "", None)
        .unwrap();
    store.allow_host(allowed, "nas.example", 443).unwrap();
    let printer = store
        .add_feed(&url("http://192.168.1.7/feed"), "", None)
        .unwrap();
    let failed = FetchState {
        last_error: Some(FeedError::Gone),
        failures: 1,
        ..FetchState::default()
    };
    for feed in [allowed, printer] {
        store.set_fetch_state(feed, &failed).unwrap();
        store.count_failure(feed, Sign::Gone, a.now).unwrap();
        assert_eq!(store.fetch_state(feed).unwrap(), failed);
    }
}

#[test]
fn only_some_errors_say_that_a_feed_is_dead() {
    let status = |status| PipelineError::from(FetchError::Status(status));
    for (error, sign) in [
        (status(410), Some(Sign::Gone)),
        (status(304), Some(Sign::Failed)),
        (status(401), Some(Sign::Failed)),
        (status(403), Some(Sign::Failed)),
        (status(404), Some(Sign::Failed)),
        (status(500), Some(Sign::Failed)),
        (status(503), Some(Sign::Failed)),
        (FetchError::Network.into(), Some(Sign::Failed)),
        (FetchError::Timeout.into(), Some(Sign::Failed)),
        (FetchError::TooManyRedirects.into(), Some(Sign::Failed)),
        (FetchError::BadScheme.into(), Some(Sign::Failed)),
        (SourceError::NotAFeed.into(), Some(Sign::Failed)),
        (SourceError::Malformed.into(), Some(Sign::Failed)),
        (status(429), None),
        (FetchError::TooLarge.into(), None),
        (FetchError::BlockedAddress.into(), None),
        (StoreError::NotFound.into(), None),
        (PipelineError::OtherFeed, None),
        (PipelineError::NoLink, None),
    ] {
        assert_eq!(sign_of(&error), sign, "{error:?}");
    }
}

#[test]
fn a_stopped_feed_may_wait_for_a_month_and_no_other() {
    let now = Timestamp::now();
    let is_due = |is_stopped: bool, days: i64| {
        let state = FetchState {
            next_at: Some(now + hours(24 * days)),
            stopped_at: is_stopped.then_some(now),
            ..FetchState::default()
        };
        is_due(&state, now)
    };
    assert!(is_due(true, -1) && !is_due(true, 1) && !is_due(true, 30));
    // From a clock that was ahead.
    assert!(is_due(true, 32) && is_due(false, 2));
}

/// An entry with this ID, link, title and date.
fn entry(
    feed: Uuid,
    key: &str,
    link: Option<&str>,
    title: &str,
    date: Option<Timestamp>,
) -> NewItem {
    let mut entry = item(feed, key);
    entry.link = link.map(url);
    entry.metadata.title = sourced(title.to_owned(), Origin::Feed).filter(|_| !title.is_empty());
    let date = date.map(|at| ArticleDate { at, exact: true });
    entry.metadata.published = date.and_then(|date| sourced(date, Origin::Feed));
    entry
}

/// What a feed had before, what it brings now, and whether that shows that it is the same feed.
#[test]
fn an_entry_is_known_when_two_things_agree() {
    let (then, now) = (common::days_ago(90), common::days_ago(1));
    let (a, b) = ("https://news.example/a", "https://news.example/b");
    let (home, id) = ("https://news.example/", "https://news.example/?p=36");
    type Look<'a> = (&'a str, Option<&'a str>, &'a str, Option<Timestamp>);
    let cases: &[(Look, Look, bool)] = &[
        // An ID with a date or a title.
        (
            ("1", Some(a), "Tea", Some(then)),
            ("1", Some(b), "Coffee", Some(then)),
            true,
        ),
        (
            ("1", None, "Tea", None),
            ("1", None, " tea ", Some(now)),
            true,
        ),
        (("1", None, "Tea", None), ("1", None, "Casino", None), false),
        (
            ("1", None, "Tea", Some(then)),
            ("1", None, "Casino", Some(now)),
            false,
        ),
        (("1", None, "Tea", None), ("1", None, "", None), false),
        // The first post of each WordPress has the same ID and the same title.
        (
            ("1", None, "Hello world!", Some(then)),
            ("1", None, "Hello world!", Some(now)),
            false,
        ),
        // A link with one of them, because feeds change IDs.
        (
            ("1", Some(a), "Tea", None),
            ("2", Some(a), "Tea", None),
            true,
        ),
        (
            ("1", Some(a), "Tea", Some(then)),
            ("2", Some(a), "", Some(then)),
            true,
        ),
        (
            ("1", Some(a), "Tea", None),
            ("2", Some(a), "Casino", None),
            false,
        ),
        // Without a title and a date, the link has to agree, and to say more than the ID.
        (("1", Some(a), "", None), ("1", Some(a), "", None), true),
        (("1", Some(a), "", None), ("1", Some(b), "", None), false),
        (("1", None, "", None), ("1", None, "", None), false),
        ((id, Some(id), "", None), (id, Some(id), "", None), false),
        (
            (id, Some(id), "Tea", Some(then)),
            (id, Some(id), "Casino", Some(now)),
            false,
        ),
        // The start page is the same for each owner, and a title alone says little.
        (
            ("1", Some(home), "Tea", None),
            ("2", Some(home), "Tea", None),
            false,
        ),
        (
            ("1", Some(a), "Tea", Some(then)),
            ("2", Some(b), "Tea", Some(then)),
            false,
        ),
        // What only the user or a campaign adds to a link does not matter.
        (
            ("1", Some(a), "Tea", None),
            (
                "2",
                Some("https://me:secret@news.example/a?utm_source=feed"),
                "Tea",
                None,
            ),
            true,
        ),
        (
            ("1", None, "Tea", None),
            ("' OR 1 --", None, "Tea", None),
            false,
        ),
        (("1", None, "Tea", None), ("%", None, "%", None), false),
    ];
    let t = TestStore::new();
    let other = t.feed("other");
    for (n, (before, new, is_known)) in cases.iter().enumerate() {
        let feed = t.feed(&format!("feed-{n}"));
        let (key, link, title, date) = *new;
        let link = link.map(url);
        let title = Some(title).filter(|title| !title.is_empty());
        let new = Traits {
            key,
            link: link.as_ref(),
            title,
            published: date,
        };
        let knows = |feed| t.store.knows_any(feed, &[new]).unwrap();
        assert!(!knows(feed), "it never had any");
        t.created(entry(feed, before.0, before.1, before.2, before.3));
        assert_eq!(knows(feed), *is_known, "{before:?} {new:?}");
        assert!(!knows(other), "another feed has it");
        assert!(!t.store.knows_any(feed, &[]).unwrap());
    }
}

/// All entries of a feed may have one link.
#[test]
fn a_feed_with_many_alike_entries_takes_little_time() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let link = "https://news.example/a";
    let first = t.created(entry(
        feed,
        "a-0",
        Some(link),
        "a-0",
        Some(common::days_ago(90)),
    ));
    t.repeat(first, "a", 0..3_000);
    t.change("UPDATE item SET normalized_link = 'https://news.example/a'");
    let link = url(link);
    // As many as an answer may have.
    let titles: Vec<_> = (0..500).map(|n| format!("new {n}")).collect();
    let new = titles.iter().map(|title| Traits {
        key: "new",
        link: Some(&link),
        title: Some(title),
        published: Some(common::days_ago(1)),
    });
    let start = std::time::Instant::now();
    assert!(!t.store.knows_any(feed, &new.collect::<Vec<_>>()).unwrap());
    // Much more than it takes, because the computer may be busy.
    assert!(start.elapsed() < std::time::Duration::from_secs(60));
}

/// While it is stopped, neither the day nor what was counted moves on.
#[test]
fn a_feed_stops_once() {
    let mut a = Failing::new();
    for _ in 0..2 {
        a.fails(Sign::Gone, 24);
    }
    a.fails(Sign::Gone, 24 * 30);
    let stopped = a.state();
    assert!(stopped.stopped_at.is_some());
    a.fails(Sign::Gone, 24);
    let state = a.state();
    assert_eq!(
        (state.stopped_at, state.failing),
        (stopped.stopped_at, stopped.failing)
    );
}

/// Three different days are at least 48 hours, however often it is asked.
#[test]
fn forty_hours_of_410_do_not_stop_a_feed() {
    let mut a = Failing::new();
    for _ in 0..48 {
        a.fails(Sign::Gone, 1);
        assert!(!a.is_stopped());
    }
    a.fails(Sign::Gone, 0);
    assert!(a.is_stopped());
    // Also after days with another error.
    let mut a = Failing::new();
    a.fails(Sign::Failed, 20);
    a.fails(Sign::Failed, 20);
    for _ in 0..48 {
        a.fails(Sign::Gone, 1);
        assert!(!a.is_stopped());
    }
}
