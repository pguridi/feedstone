//! The form of the catalogue and of its topics. Whether the feeds answer is checked with
//! `examples/catalogue.rs`, and never here.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use feedstone_core::catalogue::icons::{self, name_of};
use feedstone_core::catalogue::{
    CatalogueFeed, FEEDS, Rhythm, TOPICS, Texts, Topic, at_address, checked, feeds, of_site, topics,
};
use feedstone_core::pictures::smaller_icon;
use feedstone_core::settings::ReadingLanguage;
use feedstone_core::sources::{Resolution, Sources, looks_private};
use feedstone_core::store::normalize_link;
use jiff::{SignedDuration, Timestamp};
use url::Url;

const LANGUAGES: [ReadingLanguage; 3] = [
    ReadingLanguage::En,
    ReadingLanguage::Es,
    ReadingLanguage::Pt,
];
const MAX_BYTES: usize = 400_000;
const MAX_ICON_BYTES: usize = 3_000_000;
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
    let document = include_str!("../../../../docs/taxonomy.md");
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
        for other in &feed.also {
            assert_eq!(problem(other), None, "{other}");
        }
    }
}

/// Another host can get another owner more easily, so each one here was looked at. None is shared by
/// many: see `docs/catalogue.md`.
#[test]
fn few_other_addresses_are_on_another_host_than_their_feed() {
    let host = |url: &Url| {
        let host = url.host_str().unwrap();
        host.trim_start_matches("www.").to_owned()
    };
    let elsewhere = feeds()
        .iter()
        .flat_map(|feed| feed.also.iter().map(move |other| (feed, other)))
        .filter(|(feed, other)| host(&feed.url) != host(other))
        .map(|(feed, other)| (feed.id.as_str(), other.as_str()));
    assert_eq!(
        elsewhere.collect::<Vec<_>>(),
        [
            ("the_register", "https://www.theregister.com/feed"),
            (
                "daily_wtf",
                "https://syndication.thedailywtf.com/TheDailyWtf"
            ),
            ("its_foss", "https://itsfoss.com/rss/"),
            ("gastropod", "https://gastropod.com/feed/"),
        ]
    );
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
            let first_run = of_both.clone().filter(|feed| feed.first_run).count();
            assert!(
                (1..=MAX_FIRST_RUN).contains(&first_run),
                "{topic} in {language:?}: {first_run} on the first run"
            );
            // Otherwise Home would be almost empty: what is older than 7 days is no news.
            let mut daily =
                of_both.filter(|feed| matches!(feed.rhythm, Rhythm::ManyDaily | Rhythm::Daily));
            assert!(
                daily.clone().next().is_none() || daily.any(|feed| feed.first_run),
                "{topic} in {language:?} begins without a feed that posts daily"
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

/// Those that came with the app before the catalogue, for whoever chose their topic on the first run.
const FIRST_LISTS: [(&str, &str); 38] = [
    ("rust_blog", "https://blog.rust-lang.org/feed.xml"),
    ("martin_fowler", "https://martinfowler.com/feed.atom"),
    ("returngis", "https://www.returngis.net/feed/"),
    ("akita_on_rails", "https://akitaonrails.com/index.xml"),
    ("elton_minetto", "https://eltonminetto.dev/index.xml"),
    (
        "smashing_magazine",
        "https://www.smashingmagazine.com/feed/",
    ),
    (
        "olga_carreras",
        "https://olgacarreras.blogspot.com/feeds/posts/default",
    ),
    ("wordpress_br", "https://br.wordpress.org/news/feed/"),
    ("felipe_fialho", "https://felipefialho.com/feed.xml"),
    (
        "simon_willison",
        "https://simonwillison.net/atom/everything/",
    ),
    ("hugging_face_blog", "https://huggingface.co/blog/feed.xml"),
    (
        "xataka_ia",
        "https://www.xataka.com/tag/inteligencia-artificial/rss2.xml",
    ),
    (
        "tecnoblog_ia",
        "https://tecnoblog.net/tema/inteligencia-artificial/feed/",
    ),
    ("krebs_on_security", "https://krebsonsecurity.com/feed/"),
    (
        "schneier_on_security",
        "https://www.schneier.com/feed/atom/",
    ),
    ("elladodelmal", "https://feeds.feedburner.com/ElLadoDelMal"),
    (
        "segu_info",
        "https://blog.segu-info.com.ar/feeds/posts/default",
    ),
    ("boletimsec", "https://boletimsec.com/feed/"),
    ("lwn", "https://lwn.net/headlines/rss"),
    ("its_foss", "https://feed.itsfoss.com/"),
    ("muylinux", "https://www.muylinux.com/feed/"),
    ("victorhck", "https://victorhckinthefreeworld.com/feed/"),
    ("diolinux", "https://diolinux.com.br/feed"),
    ("sempre_update", "https://sempreupdate.com.br/feed/"),
    ("the_verge", "https://www.theverge.com/rss/index.xml"),
    (
        "ars_technica",
        "https://feeds.arstechnica.com/arstechnica/index",
    ),
    ("xataka", "https://www.xataka.com/feedburner.xml"),
    ("hipertextual", "https://hipertextual.com/feed/"),
    ("tecnoblog", "https://tecnoblog.net/feed/"),
    ("manual_do_usuario", "https://manualdousuario.net/feed/"),
    ("quanta_magazine", "https://www.quantamagazine.org/feed/"),
    ("microsiervos", "https://www.microsiervos.com/index.xml"),
    ("cultura_cientifica", "https://culturacientifica.com/feed/"),
    ("nasa", "https://www.nasa.gov/feed/"),
    ("esa", "https://www.esa.int/rss/latest-news-homepage.rss"),
    ("eureka", "https://feeds.feedburner.com/naukas/danielmarin"),
    ("astrobitacora", "https://www.astrobitacora.com/feed/"),
    ("space_today", "https://spacetoday.com.br/feed/"),
];

/// Whoever follows them would otherwise be offered them again, and have them twice.
#[test]
fn the_feeds_of_the_first_lists_keep_their_addresses() {
    for (id, link) in FIRST_LISTS {
        let link = link.parse().unwrap();
        if feeds().iter().any(|feed| feed.id == id) {
            let found = at_address(&link);
            assert_eq!(found.map(|feed| feed.id.as_str()), Some(id), "{link}");
            continue;
        }
        // One that died leaves the catalogue, but does not come back under another ID.
        let is_known = |id: &str| FIRST_LISTS.iter().any(|(known, _)| *known == id);
        let new = of_site(&link).iter().find(|feed| !is_known(&feed.id));
        assert!(new.is_none(), "{id} seems to be {new:?} now");
    }
}

/// The feeds that show a letter whatever their site has, each with the reason.
const LETTERS: &str = include_str!("../../src/starter/letters.txt");
/// How many feeds show only their letter. One that is added without an icon counts here too.
const WITHOUT_ICON: usize = 36;

#[test]
fn each_icon_belongs_to_a_feed_and_the_others_show_a_letter() {
    let ids: HashSet<_> = feeds().iter().map(|feed| &*feed.id).collect();
    for line in icons::LIST.lines() {
        let feed = line.split(' ').next().unwrap();
        assert!(ids.contains(feed), "{feed} is no feed of the catalogue");
        assert!(icons::name_for(feed).is_some(), "{feed}");
    }
    let without = feeds()
        .iter()
        .filter(|feed| icons::name_for(&feed.id).is_none());
    let without: BTreeSet<_> = without.map(|feed| &*feed.id).collect();
    assert_eq!(without.len(), WITHOUT_ICON, "{without:?}");
    for line in LETTERS.lines() {
        let (feed, reason) = line.split_once(' ').expect("each has a reason");
        assert!(ids.contains(feed), "{feed} is no feed of the catalogue");
        assert!(without.contains(feed), "{feed} has an icon: {reason}");
    }
}

/// Making each one again must give the same: then it has the type, size and form that the app gives an icon, it
/// shows something, and nothing else is hidden in it.
#[test]
fn each_icon_is_a_clean_picture_from_the_app() {
    assert!(icons::PICTURES.len() <= MAX_ICON_BYTES);
    let names: BTreeSet<_> = feeds()
        .iter()
        .filter_map(|feed| icons::name_for(&feed.id))
        .collect();
    let mut bytes = 0;
    for name in names {
        let icon = icons::named(name).unwrap();
        assert_eq!(name_of(icon), name);
        assert!(icon.starts_with(b"\x89PNG\r\n\x1a\n"), "{name}");
        let side = |at: usize| u32::from_be_bytes(icon[at..at + 4].try_into().unwrap());
        assert_eq!(side(16), side(20), "{name}");
        assert!(
            (16..=icons::SIDE).contains(&side(16)),
            "{name}: {}",
            side(16)
        );
        assert!(
            smaller_icon(icon, icons::SIDE).as_deref() == Some(icon),
            "{name}"
        );
        bytes += icon.len();
    }
    // Nothing is there that no feed shows.
    assert_eq!(bytes, icons::PICTURES.len());
}
