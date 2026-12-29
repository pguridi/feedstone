//! The topics of feeds, and what they do to Priority.

use std::collections::{HashMap, HashSet};

use crate::common::{
    TestStore, catalogue_feed, is_not_allowed, is_not_found, item, paragraph, published_ago, url,
};
use feedstone_core::catalogue::topics;
use feedstone_core::extract::tags::clean_tags;
use feedstone_core::home::{Home, Reason};
use feedstone_core::store::{FeedTopic, NewItem, Topics};
use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use url::Url;
use uuid::Uuid;

const TODAY: Date = date(2026, 12, 29);
const STORY: &str = "https://news.example/story";

impl TestStore {
    fn topics(&self) -> Topics {
        self.store.topics().unwrap()
    }

    fn first_home(&self) -> Home {
        self.store.home(Timestamp::now(), TODAY, None).unwrap()
    }

    /// The articles in Priority on the first open, with their reasons.
    fn reasons(&self) -> HashMap<Uuid, Option<Reason>> {
        let priority = self.first_home().priority;
        priority.iter().map(|one| (one.id, one.reason)).collect()
    }

    fn topics_of(&self, feed: Uuid) -> Vec<&'static str> {
        self.info(feed).topics
    }

    /// Has the story with an entry of this feed, which came from this site.
    fn tells(&self, feed: Uuid, site: &str) -> Uuid {
        self.created(NewItem {
            link: Some(url(STORY)),
            origin: Some(url(&format!("https://{site}/"))),
            ..published_ago(item(feed, &format!("{site}-story")), 1)
        })
    }
}

// Topics of a feed

#[test]
fn a_topic_by_hand_goes_before_the_catalogue() {
    let t = TestStore::new();
    let feed = t.follow_known("rust_blog");
    assert_eq!(t.topics_of(feed), ["rust"]);
    assert_eq!(t.info(feed).topic_choice, FeedTopic::Automatic);
    t.choose_topic(feed, "space");
    assert_eq!(t.topics_of(feed), ["space"]);
    assert_eq!(t.info(feed).topic_choice, FeedTopic::Chosen("space"));
    t.store.set_topics(&["space"]).unwrap();
    let id = t.post(feed, "one", 1);
    assert_eq!(
        t.reasons(),
        HashMap::from([(id, Some(Reason::Topic("space")))])
    );
    t.store.set_feed_topic(feed, FeedTopic::Automatic).unwrap();
    assert_eq!(t.topics_of(feed), ["rust"]);
}

#[test]
fn a_feed_can_have_no_topic_by_hand() {
    let t = TestStore::new();
    let feed = t.follow_known("rust_blog");
    t.store.set_topics(&["programming"]).unwrap();
    t.store.set_feed_topic(feed, FeedTopic::None).unwrap();
    t.post(feed, "one", 1);
    assert!(t.topics_of(feed).is_empty() && t.reasons().is_empty());
    assert_eq!(t.info(feed).topic_choice, FeedTopic::None);
    assert!(!t.info(feed).lost_topics);
    assert_eq!(t.topics().without, [feed]);
}

#[test]
fn a_feed_that_is_followed_again_has_no_topic_by_hand() {
    let t = TestStore::new();
    let (known, other) = (t.follow_known("rust_blog"), t.feed("other"));
    for feed in [known, other] {
        t.choose_topic(feed, "space");
        t.store.remove_feed(feed).unwrap();
        // Undo gives it back.
        t.store.restore_feed(feed).unwrap();
        assert_eq!(t.topics_of(feed), ["space"]);
        t.store.remove_feed(feed).unwrap();
    }
    assert_eq!(
        (t.follow_known("rust_blog"), t.feed("other")),
        (known, other)
    );
    assert_eq!(t.topics_of(known), ["rust"]);
    assert!(t.topics_of(other).is_empty());
}

#[test]
fn only_a_followed_feed_gets_a_topic() {
    let t = TestStore::new();
    is_not_found(t.store.set_feed_topic(Uuid::now_v7(), FeedTopic::None));
    let feed = t.feed("a");
    t.store.remove_feed(feed).unwrap();
    is_not_found(t.store.set_feed_topic(feed, FeedTopic::Chosen("rust")));
}

// Chosen topics

#[test]
fn a_removed_interest_keeps_its_row() {
    let t = TestStore::new();
    let rows = || -> Vec<(String, String, bool, Vec<u8>)> {
        let sql = t.sql();
        let rows = "SELECT kind, value, deleted_at IS NULL, id FROM interest ORDER BY value";
        let mut rows = sql.prepare(rows).unwrap();
        let rows = rows.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        });
        rows.unwrap().map(Result::unwrap).collect()
    };
    let live = || {
        rows()
            .into_iter()
            .map(|row| (row.1, row.2))
            .collect::<Vec<_>>()
    };
    t.store.set_topics(&["space", "rust"]).unwrap();
    // In the order of the list.
    assert_eq!(t.topics().chosen, ["rust", "space"]);
    let first = rows();
    assert!(first.iter().all(|row| row.0 == "topic"));
    t.store.set_topics(&["space"]).unwrap();
    assert_eq!(t.topics().chosen, ["space"]);
    assert_eq!(live(), [("rust".into(), false), ("space".into(), true)]);
    t.store.set_topics(&["rust", "space", "space"]).unwrap();
    assert_eq!(rows(), first);
    t.store.set_topics(&[]).unwrap();
    assert!(t.topics().chosen.is_empty());
    assert_eq!(rows().len(), 2);
}

#[test]
fn topics_of_two_feeds_are_suggested() {
    let t = TestStore::new();
    assert_eq!(t.topics(), Topics::default());
    for id in [
        "nasa",
        "esa",
        "universe_today",
        "rust_blog",
        "this_week_in_rust",
        "phoronix",
    ] {
        t.follow_known(id);
    }
    assert_eq!(t.topics().suggested, ["space", "rust"]);
    t.store.set_topics(&["space"]).unwrap();
    assert_eq!(t.topics().suggested, ["rust"]);
    // It is in there already.
    t.store.set_topics(&["programming"]).unwrap();
    assert_eq!(t.topics().suggested, ["space"]);
    let all = topics()
        .iter()
        .map(|topic| &*topic.id)
        .filter(|id| *id != "space");
    for (n, topic) in all.flat_map(|id| [id, id]).enumerate().take(40) {
        t.choose_topic(t.feed(&format!("feed{n}")), topic);
    }
    t.store.set_topics(&[]).unwrap();
    let suggested = t.topics().suggested;
    assert_eq!((suggested.len(), suggested[0]), (6, "space"));
}

#[test]
fn a_topic_counts_the_feeds_below_it() {
    let t = TestStore::new();
    let feeds =
        ["rust_blog", "this_week_in_rust", "real_python", "nasa"].map(|id| t.follow_known(id));
    let other = t.feed("other");
    let gone = t.follow_known("esa");
    t.store.remove_feed(gone).unwrap();
    // One feed counts once.
    t.choose_topic(feeds[2], "programming");
    let topics = t.topics();
    let expected = [
        ("programming", 3),
        ("rust", 2),
        ("science", 1),
        ("space", 1),
    ];
    assert_eq!(topics.feeds, HashMap::from(expected));
    assert_eq!(topics.without, [other]);
}

#[test]
fn the_reader_gets_the_topics_of_the_feed() {
    let t = TestStore::new();
    let feed = t.follow_known("rust_blog");
    let id = t.post(feed, "one", 1);
    assert_eq!(t.article(id).topics, ["rust"]);
    let other = t.post(t.feed("other"), "two", 1);
    assert!(t.article(other).topics.is_empty());
    // Those of another feed, when the shown one has none.
    let list = t.tells(t.feed("list"), "news.example");
    assert!(t.article(list).topics.is_empty());
    t.tells(feed, "blog.rust-lang.org");
    assert_eq!(t.article(list).topics, ["rust"]);
}

// The story of several feeds

/// What the one story of the day stands for, and whose turn it takes.
fn story(t: &TestStore) -> (Option<Reason>, Uuid) {
    let reasons = t.reasons();
    assert_eq!(reasons.len(), 1, "one story");
    let picks = t.picks_of(TODAY);
    let (id, (turn, _)) = picks.iter().next().unwrap();
    (reasons[id], turn.unwrap())
}

/// The first one had the story first, the second one is on its site and so is shown.
fn list_and_newspaper(t: &TestStore) -> [Uuid; 2] {
    let [list, news] = ["list", "news"].map(|name| t.feed(name));
    let first = t.tells(list, "list.example");
    t.tells(news, "news.example");
    assert_eq!(t.article(first).feed_id, news);
    [list, news]
}

#[test]
fn a_story_stands_for_a_topic_of_the_feed_that_is_shown() {
    let t = TestStore::new();
    let [list, news] = list_and_newspaper(&t);
    t.choose_topic(list, "rust");
    t.choose_topic(news, "space");
    t.store.set_topics(&["rust", "space"]).unwrap();
    assert_eq!(story(&t), (Some(Reason::Topic("space")), news));
}

#[test]
fn a_story_stands_for_a_topic_that_only_the_other_feed_has() {
    let t = TestStore::new();
    let [list, _] = list_and_newspaper(&t);
    t.choose_topic(list, "rust");
    t.store.set_topics(&["programming"]).unwrap();
    assert_eq!(story(&t), (Some(Reason::Topic("programming")), list));
}

#[test]
fn a_topic_that_was_not_chosen_hides_none() {
    let t = TestStore::new();
    let [list, news] = list_and_newspaper(&t);
    let third = t.feed("third");
    t.tells(third, "third.example");
    t.choose_topic(news, "politics");
    t.store.set_topics(&["rust"]).unwrap();
    // Of several others the oldest one.
    t.choose_topic(third, "rust");
    let late = t.copy();
    assert_eq!(story(&t), (Some(Reason::Topic("rust")), third));
    late.choose_topic(list, "rust");
    assert_eq!(story(&late), (Some(Reason::Topic("rust")), list));
}

#[test]
fn a_story_takes_the_turn_of_its_oldest_important_feed() {
    let t = TestStore::new();
    let [list, news] = list_and_newspaper(&t);
    let third = t.feed("third");
    t.tells(third, "third.example");
    t.store.set_topics(&["rust"]).unwrap();
    for feed in [news, third] {
        t.store.set_feed_important(feed, true).unwrap();
    }
    let all = t.copy();
    assert_eq!(story(&t), (Some(Reason::ImportantFeed), news));
    all.store.set_feed_important(list, true).unwrap();
    assert_eq!(story(&all), (Some(Reason::ImportantFeed), list));
}

/// Its topic went with it.
#[test]
fn a_removed_feed_gives_a_story_no_topic() {
    let t = TestStore::new();
    let [_, news] = list_and_newspaper(&t);
    t.choose_topic(news, "space");
    t.store.set_topics(&["space"]).unwrap();
    t.store.remove_feed(news).unwrap();
    assert!(t.reasons().is_empty());
}

/// Even when another feed tells it again today.
#[test]
fn an_old_story_is_no_candidate() {
    let t = TestStore::new();
    let [old, new] = ["nasa", "esa"].map(|id| t.follow_known(id));
    t.store.set_topics(&["space"]).unwrap();
    let story = |feed, hours| NewItem {
        link: Some(url(STORY)),
        ..published_ago(item(feed, "story"), hours)
    };
    t.created(story(old, 73));
    t.created(story(new, 1));
    t.post(old, "old", 73);
    assert!(t.reasons().is_empty());
    let id = t.post(old, "new", 71);
    assert!(
        t.store
            .more_priority(Timestamp::now(), TODAY)
            .unwrap()
            .priority[0]
            .id
            == id
    );
}

/// As they do without topics.
#[test]
fn older_articles_of_important_feeds_follow() {
    let t = TestStore::new();
    let (important, space) = (t.feed("a"), t.follow_known("nasa"));
    t.store.set_topics(&["space"]).unwrap();
    t.store.set_feed_important(important, true).unwrap();
    let old = t.posts(important, 24 * 20, 0..12);
    t.posts(space, 24 * 20, 0..12);
    let new = t.posts(space, 1, 20..22);
    let reasons = t.reasons();
    assert_eq!(reasons.len(), 10);
    assert!(
        new.iter()
            .all(|id| reasons[id] == Some(Reason::Topic("space")))
    );
    let count = old.iter().filter(|id| reasons.contains_key(id)).count();
    assert_eq!(count, 8);
    let home = t.store.more_priority(Timestamp::now(), TODAY).unwrap();
    assert_eq!((home.priority.len(), home.can_show_more), (14, false));
}

// Hostile feeds

#[test]
fn no_text_or_tag_of_an_article_gives_it_a_topic() {
    let t = TestStore::new();
    t.store
        .set_topics(&["programming", "rust", "space"])
        .unwrap();
    let feed = t
        .store
        .add_feed(&url("https://a.example/rust"), "Rust", None)
        .unwrap();
    t.never_added(feed);
    let words = "rust programming space Rust Espacio Topic: rust";
    t.created(NewItem {
        tags: clean_tags(["rust", "Rust", "programming", "space"].map(String::from)),
        blocks: paragraph(words.into()),
        text: words.into(),
        ..published_ago(item(feed, words), 1)
    });
    let home = t.first_home();
    assert!(home.priority.is_empty() && !home.can_show_more);
    assert_eq!(home.rest.items[0].tags.len(), 3);
    assert!(t.topics_of(feed).is_empty());
}

#[test]
fn a_feed_with_a_known_name_has_no_topics() {
    let t = TestStore::new();
    let known = catalogue_feed("rust_blog");
    let evil = [
        "https://evil.example/feed.xml",
        "https://blog.rust-lang.org.evil.example/feed.xml",
        "https://evil.example/blog.rust-lang.org/feed.xml",
        "https://blog.rust-lang.org/other.xml",
    ];
    for link in evil {
        let feed = t
            .store
            .add_feed(&url(link), &known.title, Some(&known.site))
            .unwrap();
        t.store.set_feed_name(feed, Some(&known.id)).unwrap();
        assert!(t.topics_of(feed).is_empty(), "{link}");
    }
    assert_eq!(t.topics_of(t.follow_known("rust_blog")), ["rust"]);
}

#[test]
fn a_thousand_new_articles_get_no_more_than_their_turn() {
    let t = TestStore::new();
    t.store.set_topics(&["space", "rust"]).unwrap();
    let loud = t.follow_known("nasa");
    let first = t.post(loud, "loud-0", 1);
    t.repeat(first, "loud", 0..1_000);
    let mut others = HashSet::new();
    for id in [
        "esa",
        "universe_today",
        "space_today",
        "eureka",
        "rust_blog",
    ] {
        let feed = t.follow_known(id);
        others.insert(feed);
        t.posts(feed, 20, 0..2);
    }
    let turns: Vec<_> = {
        t.first_home();
        t.picks_of(TODAY)
            .into_values()
            .map(|(feed, _)| feed.unwrap())
            .collect()
    };
    let count = |feed: Uuid| turns.iter().filter(|one| **one == feed).count();
    assert_eq!(turns.len(), 10);
    assert!((1..=2).contains(&count(loud)), "{}", count(loud));
    assert!(others.iter().all(|feed| count(*feed) >= 1));
}

#[test]
fn a_date_in_the_future_gains_nothing() {
    let t = TestStore::new();
    t.posts(t.follow_known("rust_blog"), 1, 0..9);
    t.store.set_topics(&["rust"]).unwrap();
    assert_eq!(t.reasons().len(), 9);
    // One place is left, and what came in the last 24 hours goes first.
    let future = t.post(t.follow_known("nasa"), "future", -24 * 365);
    let yesterday = Timestamp::now() - SignedDuration::from_hours(30);
    let sql = "UPDATE article SET first_seen = ?1 WHERE id = ?2";
    let seen = (format!("{yesterday:.9}"), future.as_bytes());
    assert_eq!(t.sql().execute(sql, seen).unwrap(), 1);
    let new = t.post(t.follow_known("esa"), "new", 20);
    t.store.set_topics(&["space"]).unwrap();
    let late = t.copy();
    let reasons = t.reasons();
    assert!(reasons.len() == 10 && reasons.contains_key(&new));
    // Three days after it was seen it is old, whatever date it has.
    let later = Timestamp::now() + SignedDuration::from_hours(43);
    late.store.set_done(new, true).unwrap();
    let home = late.store.home(later, TODAY, None).unwrap();
    assert_eq!((home.priority.len(), home.can_show_more), (9, false));
}

/// A feed that joins the story of a newspaper takes no topic from it, and gets none for its own articles.
#[test]
fn a_second_feed_does_not_take_the_topics_of_a_feed_on_another_host() {
    let t = TestStore::new();
    let news = t.follow_known("nasa");
    let evil = t.feed("evil");
    t.store.set_topics(&["space"]).unwrap();
    let first = t.tells(news, "news.example");
    let own = t.post(evil, "own", 1);
    t.tells(evil, "evil.example");
    assert_eq!(t.article(first).sources.len(), 2);
    let reasons = t.reasons();
    assert_eq!(
        reasons,
        HashMap::from([(first, Some(Reason::Topic("space")))])
    );
    assert!(!reasons.contains_key(&own) && t.topics_of(evil).is_empty());
    assert_eq!(story(&t).1, news);
}

#[test]
fn an_older_link_list_does_not_hide_the_topic_of_a_newspaper() {
    let t = TestStore::new();
    let [list, news] = list_and_newspaper(&t);
    t.choose_topic(news, "space");
    t.choose_topic(list, "culture");
    t.store.set_topics(&["space"]).unwrap();
    assert_eq!(story(&t), (Some(Reason::Topic("space")), news));
}

/// So nobody gets more places by telling the stories of others.
#[test]
fn a_story_takes_the_turn_of_the_feed_that_gave_the_topic() {
    let t = TestStore::new();
    let [list, _] = list_and_newspaper(&t);
    t.choose_topic(list, "space");
    let quiet = t.follow_known("esa");
    t.store.set_topics(&["space"]).unwrap();
    let own = t.posts(list, 2, 0..12);
    let others = t.posts(quiet, 2, 0..12);
    let reasons = t.reasons();
    let count = |of: &[Uuid]| of.iter().filter(|id| reasons.contains_key(id)).count();
    // Five for each feed, and the story is one of them.
    assert_eq!((reasons.len(), count(&own), count(&others)), (10, 4, 5));
}

#[test]
fn a_new_owner_does_not_inherit_topics() {
    let t = TestStore::new();
    let (known, by_hand) = (t.follow_known("rust_blog"), t.feed("by_hand"));
    t.choose_topic(by_hand, "space");
    t.store.set_topics(&["rust", "space"]).unwrap();
    for feed in [known, by_hand] {
        assert!(!t.info(feed).lost_topics);
        t.get_new_owner(feed);
        let info = t.info(feed);
        assert!(info.topics.is_empty() && info.lost_topics);
        assert_eq!(info.topic_choice, FeedTopic::Automatic);
        t.post(feed, &feed.to_string(), 1);
    }
    let home = t.first_home();
    assert!(home.priority.is_empty() && !home.can_show_more);
    assert_eq!(t.topics().without, [known, by_hand]);
    // Until the user gives it one again.
    for feed in [known, by_hand] {
        t.choose_topic(feed, "rust");
        assert_eq!(t.topics_of(feed), ["rust"]);
        assert!(!t.info(feed).lost_topics);
    }
    assert_eq!(t.reasons().len(), 2);
    // One without topics has none to lose.
    let other = t.feed("other");
    t.get_new_owner(other);
    assert!(!t.info(other).lost_topics);
}

/// Also when only the moment is damaged.
#[test]
fn a_damaged_owner_counts_as_a_new_one() {
    let t = TestStore::new();
    let feed = t.follow_known("rust_blog");
    t.change("UPDATE feed SET new_owner_at = 'junk'");
    assert!(t.topics_of(feed).is_empty());
    t.change("UPDATE feed SET new_owner_at = '2026-01-01T00:00:00.000000000Z'");
    t.change("UPDATE subscription SET topic = 'space', topic_at = NULL");
    assert!(t.topics_of(feed).is_empty());
}

/// The clock was ahead when the owner was noted, and is right again.
#[test]
fn a_topic_that_is_given_after_a_new_owner_of_the_future_counts() {
    for by_hand in [FeedTopic::Chosen("space"), FeedTopic::None] {
        let t = TestStore::new();
        let feed = t.feed("a");
        t.change("UPDATE feed SET new_owner_at = '2031-01-01T00:00:00.000000000Z'");
        t.store.set_feed_topic(feed, by_hand).unwrap();
        assert_eq!(t.info(feed).topic_choice, by_hand);
        // It ends with the next owner, as any other.
        t.get_new_owner(feed);
        assert_eq!(t.info(feed).topic_choice, FeedTopic::Automatic);
    }
}

/// The site itself leads there, as somebody of the project checked.
#[test]
fn a_feed_at_another_address_of_the_catalogue_has_its_topics() {
    let t = TestStore::new();
    let known = catalogue_feed("esa");
    let follow = |link: &Url| {
        let feed = t.store.add_feed(link, "A", None).unwrap();
        t.never_added(feed);
        feed
    };
    let feed = follow(&known.also[0]);
    assert_eq!(t.topics_of(feed), ["space"]);
    assert_eq!(t.info(feed).topic_choice, FeedTopic::Automatic);
    t.store.set_topics(&["space"]).unwrap();
    let id = t.post(feed, "one", 1);
    assert_eq!(t.reasons()[&id], Some(Reason::Topic("space")));
    t.get_new_owner(feed);
    let info = t.info(feed);
    assert!(info.topics.is_empty() && info.lost_topics);
    // Only that address counts, whatever the feed says it is.
    for link in [
        "https://www.esa.int/rss/other",
        "https://evil.example/rss",
        "https://www.esa.int.evil.example/rss",
    ] {
        let evil = t
            .store
            .add_feed(&url(link), &known.title, Some(&known.site));
        let evil = evil.unwrap();
        t.never_added(evil);
        assert!(t.topics_of(evil).is_empty(), "{link}");
    }
}

#[test]
fn a_reason_holds_only_topics_of_the_list() {
    let t = TestStore::new();
    let id = t.post(t.follow_known("nasa"), "one", 1);
    t.store.set_topics(&["space"]).unwrap();
    assert_eq!(t.reasons()[&id], Some(Reason::Topic("space")));
    for stored in [
        r#"{"topic":"Buy my coins"}"#,
        r#"{"topic":"<b>space</b>"}"#,
        r#"{"topic":["space"]}"#,
        r#"{"other":"space"}"#,
        "space",
        "",
        "\u{0}",
    ] {
        let sql = "UPDATE daily_pick SET reason = ?1";
        assert_eq!(t.sql().execute(sql, [stored]).unwrap(), 1);
        assert_eq!(t.reasons(), HashMap::from([(id, None)]), "{stored:?}");
        // It goes along to the next day as it is, for an app that knows it.
        let t = t.copy();
        let next = date(2026, 12, 30);
        let home = t.store.home(Timestamp::now(), next, None).unwrap();
        assert_eq!((home.priority.len(), home.priority[0].reason), (1, None));
        assert_eq!(t.picks_of(next)[&id].1.as_deref(), Some(stored));
    }
}

#[test]
fn unknown_topics_are_refused() {
    let t = TestStore::new();
    let feed = t.follow_known("rust_blog");
    t.store.set_topics(&["space"]).unwrap();
    let too_many = vec!["rust"; topics().len() + 1];
    for ids in [
        &["rust", "Rust"][..],
        &["none"],
        &[""],
        &["news; --"],
        &too_many,
    ] {
        is_not_allowed(t.store.set_topics(ids));
        assert_eq!(t.topics().chosen, ["space"], "nothing changed");
    }
    for id in ["Rust", "none", ""] {
        is_not_allowed(t.store.set_feed_topic(feed, FeedTopic::Chosen(id)));
        assert_eq!(t.topics_of(feed), ["rust"]);
    }
    let all: Vec<_> = topics().iter().map(|topic| &*topic.id).collect();
    t.store.set_topics(&all).unwrap();
    assert_eq!(t.topics().chosen, all);
}

// Damage

#[test]
fn a_damaged_row_costs_no_more_than_itself() {
    for damage in [
        "UPDATE interest SET value = 'retired' WHERE value = 'rust'",
        "UPDATE interest SET value = CAST(x'ff' AS TEXT) WHERE value = 'rust'",
        "UPDATE subscription SET topic = CAST(x'ff' AS TEXT)",
        "UPDATE subscription SET topic = 'retired'",
        "UPDATE article SET first_seen = 'someday' WHERE title = 'broken'",
        "UPDATE article SET sort_date = 'zzz' WHERE title = 'broken'",
        "UPDATE item SET published = 'someday' WHERE item_key = 'broken'",
        "UPDATE item SET feed_id = x'09' WHERE item_key = 'broken'",
        "UPDATE daily_pick SET feed_id = x'09', first_day = 'someday'",
        "UPDATE daily_pick SET feed_id = zeroblob(16)",
        "UPDATE daily_pick SET feed_id = NULL",
        "UPDATE daily_pick SET reason = NULL",
        "UPDATE closed_day SET updated_at = 'someday'",
    ] {
        let t = TestStore::new();
        let feed = t.follow_known("nasa");
        t.store.set_topics(&["space", "rust"]).unwrap();
        // The refresh of an earlier day ended before it was opened.
        t.store.close_day(TODAY).unwrap();
        let picked = t.post(feed, "picked", 1);
        t.first_home();
        t.post(feed, "broken", 1);
        let whole = t.post(feed, "whole", 1);
        let sql = t.sql();
        sql.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        assert!(sql.execute(damage, []).unwrap() > 0, "{damage}");
        for day in [TODAY, date(2026, 12, 30)] {
            let home = t.store.home(Timestamp::now(), day, None);
            let home = home.unwrap_or_else(|error| panic!("{damage}: {error}"));
            let picks: HashSet<_> = home.priority.iter().map(|one| one.id).collect();
            assert!(picks.contains(&whole), "{damage} {day}");
            assert!(
                picks.contains(&picked) || damage.contains("someday"),
                "{damage} {day}"
            );
            let closed = t.store.close_day(day);
            closed.unwrap_or_else(|error| panic!("{damage}: {error}"));
            t.store.more_priority(Timestamp::now(), day).unwrap();
        }
        t.topics();
        t.info(feed);
    }
}
