//! The form of the catalogue and of its topics. Whether the feeds answer is checked with
//! `examples/catalogue.rs`, and never here.

use std::collections::{BTreeMap, HashSet};

use feedstone_core::catalogue::{
    CatalogueFeed, FEEDS, Rhythm, TOPICS, Texts, Topic, at_address, checked, feeds, of_site, topics,
};
use feedstone_core::settings::ReadingLanguage;
use feedstone_core::sources::{Resolution, Sources, looks_private};
use feedstone_core::starter::{self, starter_feeds};
use feedstone_core::store::normalize_link;
use jiff::{SignedDuration, Timestamp};
use url::Url;

const LANGUAGES: [ReadingLanguage; 3] = [
    ReadingLanguage::En,
    ReadingLanguage::Es,
    ReadingLanguage::Pt,
];
const MAX_BYTES: usize = 400_000;
/// Of ISO 3166-1.
const COUNTRIES: &str = "AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL \
BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM \
DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY \
HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC \
LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE \
NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD \
SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA \
UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW";
/// How many feeds of a first-level topic are offered on the first run in one language.
const MAX_FIRST_RUN: usize = 4;

/// The first level above each topic, which is itself for a topic of the first level.
fn first_levels() -> BTreeMap<String, String> {
    let above = |topic: &Topic| {
        let first = topic.parent.as_ref().unwrap_or(&topic.id);
        (topic.id.clone(), first.clone())
    };
    topics().iter().map(above).collect()
}

fn is_id(text: &str) -> bool {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    !text.is_empty() && text.len() <= 40 && text.chars().all(allowed)
}

fn assert_texts(texts: &Texts, max: usize, of: &str) {
    for text in [&texts.en, &texts.es, &texts.pt] {
        assert_line(text, max, of);
    }
}

fn assert_line(text: &str, max: usize, of: &str) {
    assert!(
        !text.is_empty() && text.chars().count() <= max,
        "{of}: {text}"
    );
    assert_eq!(text, text.trim(), "{of}");
    // The last ones are invisible, and some of them turn the text around.
    let is_bad = |c: char| {
        c.is_control()
            || matches!(c, '<' | '>' | '\u{ad}' | '\u{61c}' | '\u{feff}')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
    };
    assert!(!text.contains(is_bad), "{of}: {text:?}");
    assert!(!text.contains("http"), "{of}: {text}");
}

#[test]
fn topics_have_two_levels_and_names_in_each_language() {
    let mut first = HashSet::new();
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for topic in topics() {
        assert!(is_id(&topic.id), "{}", topic.id);
        assert!(ids.insert(&topic.id), "{} is there twice", topic.id);
        assert!(
            names.insert(&topic.name.en),
            "{} is there twice",
            topic.name.en
        );
        assert_texts(&topic.name, 40, &topic.id);
        assert_line(&topic.definition, 140, &topic.id);
        match &topic.parent {
            None => assert!(first.insert(&topic.id)),
            // A child stands behind its parent, which has no parent of its own.
            Some(parent) => assert!(first.contains(parent), "{}", topic.id),
        }
    }
    assert!((20..=30).contains(&first.len()), "{}", first.len());
}

#[test]
fn the_document_has_each_topic() {
    let document = include_str!("../../../docs/taxonomy.md");
    let mut rows: Vec<_> = document
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect();
    for topic in topics() {
        let Topic {
            id,
            name,
            definition,
            ..
        } = topic;
        let row = format!(
            "| `{id}` | {} | {} | {} | {definition} |",
            name.en, name.es, name.pt
        );
        let at = rows.iter().position(|line| *line == row);
        rows.remove(at.unwrap_or_else(|| panic!("docs/taxonomy.md lacks: {row}")));
    }
    assert!(rows.is_empty(), "docs/taxonomy.md has more: {rows:?}");
}

#[test]
fn the_topics_of_the_starter_lists_are_there() {
    let topics = first_levels();
    for topic in starter::TOPICS {
        // docs/taxonomy.md says so.
        let topic = if topic == "tech_news" {
            "technology"
        } else {
            topic
        };
        assert!(topics.contains_key(topic), "{topic}");
    }
}

#[test]
fn each_feed_is_there_once_and_has_known_topics() {
    let topics = first_levels();
    let countries: HashSet<_> = COUNTRIES.split_whitespace().collect();
    let mut places = HashSet::new();
    let (mut ids, mut titles) = (HashSet::new(), HashSet::new());
    for feed in feeds() {
        assert!(is_id(&feed.id), "{}", feed.id);
        assert_line(&feed.title, 60, &feed.id);
        assert_texts(&feed.description, 120, &feed.id);
        let Texts { en, es, pt } = &feed.description;
        assert!(en != es && en != pt, "{} is not translated", feed.id);
        assert!((1..=3).contains(&feed.topics.len()), "{}", feed.id);
        let different: HashSet<_> = feed.topics.iter().collect();
        assert_eq!(different.len(), feed.topics.len(), "{}", feed.id);
        for topic in &feed.topics {
            assert!(topics.contains_key(topic), "{}: {topic}", feed.id);
        }
        // It follows from the main topic.
        let main = &feed.topics[0];
        assert!(!feed.topics[1..].contains(&topics[main]), "{}", feed.id);
        if let Some(country) = &feed.country {
            assert!(countries.contains(&**country), "{}: {country}", feed.id);
        }
        // Probably the same feed at another address of the site. A test of `catalogue.rs` finds one with
        // the same address.
        let place = (&feed.site, feed.language, main);
        assert!(places.insert(place), "{} is there twice", feed.site);
        assert!(
            titles.insert(feed.title.clone()),
            "{} is there twice",
            feed.title
        );
        assert!(ids.insert(feed.id.clone()), "{} is there twice", feed.id);
    }
}

#[test]
fn each_address_is_public_and_tracks_nobody() {
    let sources = Sources::built_in();
    for feed in feeds() {
        assert_eq!(problem(&feed.url), None, "{}", feed.url);
        assert_eq!(problem(&feed.site), None, "{}", feed.site);
        // It is asked as it is, and not taken for a link to something else.
        let Some((_, Resolution::Feed(found))) = sources.resolve(&feed.url) else {
            panic!("{} is no feed", feed.url);
        };
        assert_eq!(found, feed.url);
    }
}

/// Why an address cannot be in the catalogue.
fn problem(url: &Url) -> Option<&'static str> {
    let host = url.host_str().unwrap_or_default();
    let is_tracking = |name: &str| ["cmp", "ref", "source"].contains(&name);
    let is_name = url.domain().is_some_and(|name| name.contains('.'));
    if url.scheme() != "https" || url.port().is_some() || !is_name {
        Some("not plain https at a public name")
    } else if looks_private(url) {
        Some("private")
    } else if normalize_link(url) != url.as_str()
        || url.query_pairs().any(|(name, _)| is_tracking(&name))
    {
        Some("tracks or has a fragment")
    } else if host.ends_with("youtube.com") {
        Some("YouTube is paused")
    } else {
        None
    }
}

#[test]
fn a_bad_address_is_noticed() {
    for bad in [
        "http://example.com/feed",
        "https://example.com:8443/feed",
        "https://me:secret@example.com/feed",
        "https://192.168.1.4/feed",
        "https://localhost/feed",
        "https://example.com/feed#top",
        "https://example.com/feed?UTM_Source=app",
        "https://example.com/feed?token=0123456789",
        "https://www.youtube.com/feeds/videos.xml?channel_id=1",
    ] {
        assert!(problem(&bad.parse().unwrap()).is_some(), "{bad}");
    }
    let good = "https://example.com/?feed=rss2".parse().unwrap();
    assert_eq!(problem(&good), None);
}

#[test]
fn it_has_the_agreed_size() {
    assert!((400..=600).contains(&feeds().len()), "{}", feeds().len());
    let english = feeds()
        .iter()
        .filter(|feed| feed.language == ReadingLanguage::En)
        .count();
    assert!(english * 3 <= feeds().len() * 2, "{english} in English");
    assert!(FEEDS.len() + TOPICS.len() <= MAX_BYTES);
}

#[test]
fn each_first_level_has_feeds_in_each_language() {
    let first_levels = first_levels();
    for topic in first_levels.values().collect::<HashSet<_>>() {
        for language in LANGUAGES {
            let of_both = feeds().iter().filter(|feed| {
                feed.language == language && first_levels[&feed.topics[0]] == *topic
            });
            assert!(of_both.clone().count() >= 2, "{topic} in {language:?}");
            let first_run = of_both.filter(|feed| feed.first_run).count();
            assert!(
                (1..=MAX_FIRST_RUN).contains(&first_run),
                "{topic} in {language:?}: {first_run} on the first run"
            );
        }
    }
}

/// With a wrong limit the tool would call a good feed dead.
#[test]
fn a_feed_may_miss_some_posts_before_it_counts_as_stopped() {
    for (hours, rhythm) in [
        (3, Rhythm::ManyDaily),
        (24, Rhythm::Daily),
        (7 * 24, Rhythm::Weekly),
        (30 * 24, Rhythm::Monthly),
        (90 * 24, Rhythm::Rarely),
    ] {
        let gap = SignedDuration::from_hours(hours);
        assert_eq!(Rhythm::of(gap), rhythm);
        assert!(rhythm.longest_silence() >= gap * 4, "{rhythm:?}");
        assert!(rhythm.longest_silence() >= SignedDuration::from_hours(10 * 24));
    }
}

/// `examples/catalogue.rs` removes a dead feed by its line.
#[test]
fn each_feed_has_its_own_line() {
    let lines = FEEDS.lines().filter(|line| !matches!(*line, "[" | "]"));
    let parse = |line: &str| serde_json::from_str::<CatalogueFeed>(line.trim_end_matches(','));
    let read: Vec<_> = lines.map(|line| parse(line).unwrap()).collect();
    assert_eq!(read, feeds());
}

/// `examples/catalogue.rs` writes it. With a day in the future, a feed that stops would never be hidden.
#[test]
fn the_last_check_was_on_a_day_that_has_come() {
    let first: Timestamp = "2026-12-28T00:00:00Z".parse().unwrap();
    assert!(
        (first..=Timestamp::now()).contains(&checked()),
        "{}",
        checked()
    );
}

/// The first one is the main one, and Discover and a replacement go by this order.
#[test]
fn the_feeds_of_a_site_keep_the_order_of_the_catalogue() {
    for (link, expected) in [
        (
            "https://www.bbc.com/",
            &["bbc_mundo", "bbc_brasil", "bbc_travel"][..],
        ),
        ("http://xataka.com/tag/moviles", &["xataka", "xataka_ia"]),
        ("https://medium.com/", &[]),
        ("https://unknown.example/", &[]),
    ] {
        let found = of_site(&link.parse().unwrap());
        let ids: Vec<_> = found.iter().map(|feed| feed.id.as_str()).collect();
        assert_eq!(ids, expected, "{link}");
    }
}

/// Whoever chose it on the first run would otherwise be offered it again.
#[test]
fn a_feed_of_the_first_run_has_the_address_of_the_catalogue() {
    let shared: Vec<_> = starter_feeds()
        .iter()
        .filter(|starter| at_address(&starter.url).is_none())
        .filter(|starter| feeds().iter().any(|feed| feed.title == starter.title))
        .map(|starter| starter.title)
        .collect();
    assert_eq!(shared, [""; 0]);
}
