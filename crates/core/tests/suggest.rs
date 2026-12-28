//! Which feeds of the catalogue are suggested to whom.

use std::collections::HashSet;
use std::time::Duration;

use cpu_time::ThreadTime;
use feedstone_core::catalogue::{CatalogueFeed, feeds};
use feedstone_core::settings::ReadingLanguage::{self, En, Es, Pt};
use feedstone_core::suggest::{Suggestion, suggest};

const WEEK: i64 = 2_973;

/// A feed on a site of its own, in English. The first topic is the main one.
fn feed(id: &str, topics: &[&str]) -> CatalogueFeed {
    CatalogueFeed {
        id: id.into(),
        url: format!("https://{id}.example/feed").parse().unwrap(),
        site: format!("https://{id}.example/").parse().unwrap(),
        topics: topics.iter().map(ToString::to_string).collect(),
        language: En,
        ..feeds()[0].clone()
    }
}

/// A catalogue, which lives until the tests end, as the real one does.
fn all(feeds: Vec<CatalogueFeed>) -> &'static [CatalogueFeed] {
    feeds.leak()
}

fn for_english(all: &'static [CatalogueFeed], followed: &[&str]) -> Vec<Suggestion> {
    let followed = followed.iter().copied().collect();
    suggest(all, &followed, &HashSet::new(), &[En], WEEK)
}

fn ids(suggestions: &[Suggestion]) -> Vec<&'static str> {
    suggestions.iter().map(|one| one.id).collect()
}

/// The better one of two feeds for somebody who follows `mine`, whichever comes first.
fn assert_better(mine: &[&[&str]], better: &[&str], other: &[&str]) {
    for turned in [false, true] {
        let mut feeds = vec![feed("better", better), feed("other", other)];
        if turned {
            feeds.reverse();
        }
        let names: Vec<_> = (0..mine.len()).map(|n| format!("mine{n}")).collect();
        feeds.extend(names.iter().zip(mine).map(|(id, topics)| feed(id, topics)));
        let followed: Vec<_> = names.iter().map(String::as_str).collect();
        // Equal ones change places from week to week.
        for week in 0..20 {
            let followed = followed.iter().copied().collect();
            let found = suggest(all(feeds.clone()), &followed, &HashSet::new(), &[En], week);
            assert_eq!(ids(&found)[0], "better", "{better:?} before {other:?}");
        }
    }
}

#[test]
fn the_same_main_topic_counts_more_than_another_shared_one() {
    assert_better(&[&["linux", "food"]], &["linux"], &["travel", "food"]);
}

#[test]
fn another_shared_topic_adds_to_the_main_one() {
    assert_better(&[&["linux", "food"]], &["linux", "food"], &["linux"]);
}

#[test]
fn a_topic_counts_as_its_parent_for_half() {
    // The main one: 1 against nothing, and 1 against 2.
    assert_better(&[&["rust"]], &["rust"], &["python"]);
    assert_better(&[&["programming"]], &["programming"], &["python"]);
    // Another one: 1 against a half.
    assert_better(
        &[&["food", "rust"]],
        &["travel", "rust"],
        &["travel", "python"],
    );
    let half = all(vec![
        feed("mine", &["food", "rust"]),
        feed("half", &["travel", "python"]),
        feed("none", &["travel", "chess"]),
    ]);
    assert_eq!(ids(&for_english(half, &["mine"])), ["half"]);
}

/// Otherwise two feeds on Rust would share Rust and, once more, Programming.
#[test]
fn the_parent_of_the_main_topic_counts_once() {
    // 2 for Rust and a half beside Java, and not 3, against 2 for Food and twice a half for Python.
    assert_better(
        &[&["rust"], &["food", "java"]],
        &["food", "python"],
        &["rust", "chess"],
    );
    // 1 for Programming above both, although Python is below it too: against 1 and a half.
    assert_better(
        &[&["rust", "chess"]],
        &["go", "board_games"],
        &["java", "python"],
    );
}

#[test]
fn each_followed_feed_adds_its_points() {
    assert_better(&[&["food"], &["linux"], &["linux"]], &["linux"], &["food"]);
}

#[test]
fn nothing_in_common_is_no_suggestion() {
    let all = all(vec![feed("mine", &["linux"]), feed("other", &["food"])]);
    assert!(for_english(all, &["mine"]).is_empty());
    assert!(for_english(all, &[]).is_empty());
    assert!(for_english(&[], &["mine"]).is_empty());
}

#[test]
fn a_followed_a_hidden_and_an_unread_feed_are_left_out() {
    let mut spanish = feed("spanish", &["linux"]);
    spanish.language = Es;
    let names = ["mine", "hidden", "good"];
    let mut feeds: Vec<_> = names.iter().map(|id| feed(id, &["linux"])).collect();
    feeds.push(spanish);
    let feeds = all(feeds);
    let (followed, hidden) = (HashSet::from(["mine"]), HashSet::from(["hidden"]));
    let for_these = |reading: &[ReadingLanguage]| {
        let mut found = ids(&suggest(feeds, &followed, &hidden, reading, WEEK));
        found.sort_unstable();
        found
    };
    assert_eq!(for_these(&[En]), ["good"]);
    assert_eq!(for_these(&[En, Es]), ["good", "spanish"]);
    assert!(for_these(&[Pt]).is_empty());
    assert!(for_these(&[]).is_empty());
}

#[test]
fn a_site_that_is_followed_is_not_suggested() {
    let at = |id: &str, site: &str| {
        let mut feed = feed(id, &["linux"]);
        feed.site = site.parse().unwrap();
        feed
    };
    let all = all(vec![
        at("mine", "https://www.paper.example/news/"),
        at("section", "https://paper.example/linux/"),
        at("mine_too", "https://medium.com/@ana"),
        at("ana", "https://medium.com/feed/@ana"),
        at("ben", "https://medium.com/@ben"),
    ]);
    // Others write on the same host.
    assert_eq!(ids(&for_english(all, &["mine", "mine_too"])), ["ben"]);
}

#[test]
fn there_are_six_and_at_most_two_with_one_main_topic() {
    let mut feeds = vec![feed("mine", &["linux", "food", "chess"])];
    for topic in ["linux", "food", "chess", "travel"] {
        feeds.extend((0..4).map(|n| feed(&format!("{topic}{n}"), &[topic, "open_source"])));
    }
    let found = for_english(all(feeds), &["mine"]);
    let mut topics: Vec<_> = ids(&found)
        .iter()
        .map(|id| id.trim_end_matches(char::is_numeric))
        .collect();
    // Those with the same main topic come first.
    assert_eq!(topics[..2], ["linux", "linux"]);
    topics.sort_unstable();
    assert_eq!(topics, ["chess", "chess", "food", "food", "linux", "linux"]);
}

#[test]
fn a_suggestion_names_the_one_or_two_feeds_that_gave_most() {
    let all = all(vec![
        feed("little", &["travel", "python"]),
        feed("most", &["rust", "chess"]),
        feed("nothing", &["film"]),
        feed("more", &["rust"]),
        feed("new", &["rust", "chess"]),
    ]);
    let because = |followed: &[&str]| for_english(all, followed).remove(0).because;
    let everything = ["little", "most", "nothing", "more"];
    assert_eq!(because(&everything), ["most", "more"]);
    assert_eq!(because(&["nothing", "little"]), ["little"]);
}

#[test]
fn equal_ones_change_each_week_and_not_at_each_visit() {
    let mut feeds: Vec<_> = (0..20)
        .map(|n| feed(&format!("feed{n}"), &["linux"]))
        .collect();
    feeds.push(feed("mine", &["linux"]));
    let feeds = all(feeds);
    let followed = HashSet::from(["mine"]);
    let of_week = |week| suggest(feeds, &followed, &HashSet::new(), &[En], week);
    let weeks: HashSet<_> = (0..10).map(|week| ids(&of_week(WEEK + week))).collect();
    assert!(weeks.len() >= 8, "{weeks:?}");
    assert_eq!(of_week(WEEK), of_week(WEEK));
}

/// Another order of the same sets, as after a restart, changes nothing.
#[test]
fn the_same_input_gives_the_same_list() {
    let some = || feeds().iter().step_by(5).map(|feed| feed.id.as_str());
    let forwards: HashSet<_> = some().collect();
    let mut backwards = HashSet::with_capacity(5_000);
    backwards.extend(some().collect::<Vec<_>>().into_iter().rev());
    let of = |followed| suggest(feeds(), followed, &HashSet::new(), &[En, Es, Pt], WEEK);
    let found = of(&forwards);
    assert_eq!(found.len(), 6);
    assert_eq!(found, of(&backwards));
}

#[test]
fn five_thousand_followed_feeds_are_quick() {
    // Half of the catalogue is the most work: each of one half is compared with each of the other.
    let unknown: Vec<_> = (0..5_000).map(|n| format!("unknown{n}")).collect();
    let half = feeds().iter().step_by(2).map(|feed| feed.id.as_str());
    let followed: HashSet<_> = half.chain(unknown.iter().map(String::as_str)).collect();
    let run = || {
        let start = ThreadTime::now();
        let found = suggest(feeds(), &followed, &HashSet::new(), &[En, Es, Pt], WEEK);
        assert_eq!(found.len(), 6);
        start.elapsed()
    };
    // The first one also reads the files. A busy computer can only make one slower.
    let best = (0..5).map(|_| run()).min().unwrap();
    println!("{best:?}");
    // 20 ms were measured here. The app is much quicker, because this is not optimized.
    assert!(best < Duration::from_millis(500), "{best:?}");
}
