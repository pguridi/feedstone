//! Metadata and publisher tags, read from friendly and hostile pages.

use std::fmt::Write as _;
use std::time::Duration;

use crate::timing::within;
use cpu_time::ThreadTime;
use dom_smoothie::dom_query::Document;
use feedstone_core::extract::metadata::{
    ArticleDate, Metadata, Origin, Sourced, merge, page_metadata, sort_date,
};
use feedstone_core::extract::tags::{PublisherTag, clean_tags, page_tags};
use jiff::Timestamp;
use serde_json::{Value, json};
use url::Url;

const PAGE: &str = "https://news.example/story";

const SPANISH: &str = "El ayuntamiento presentó ayer un plan para renovar las bibliotecas de los \
    barrios más alejados del centro. Los vecinos llevaban años pidiendo mejores horarios, más \
    libros y un lugar tranquilo donde los niños puedan estudiar después de la escuela. Según la \
    alcaldesa, las obras empezarán en primavera y durarán ocho meses.";

/// Long enough to detect, but in several languages at once.
const UNCLEAR: &str = "Madrid Barcelona Lisboa Porto Milano Berlin Hamburg Warszawa Paris Lyon \
    Oslo Bergen Helsinki Stockholm Amsterdam Rotterdam Bruxelles London Dublin Roma Napoli";

fn url(link: &str) -> Url {
    Url::parse(link).unwrap()
}

fn time(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn exact(text: &str) -> ArticleDate {
    ArticleDate {
        at: time(text),
        exact: true,
    }
}

/// A date whose source gave no offset, and perhaps no time.
fn vague(text: &str) -> ArticleDate {
    ArticleDate {
        at: time(text),
        exact: false,
    }
}

fn json_ld(data: &Value) -> String {
    format!(r#"<script type="application/ld+json">{data}</script>"#)
}

fn read(html: &str) -> Metadata {
    read_with_text(html, "")
}

fn read_with_text(html: &str, text: &str) -> Metadata {
    page_metadata(&Document::from(html), &url(PAGE), text)
}

fn sourced<T>(value: T, origin: Origin) -> Option<Sourced<T>> {
    Some(Sourced { value, origin })
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| name.to_string()).collect()
}

fn displays(tags: &[PublisherTag]) -> Vec<&str> {
    tags.iter().map(|tag| tag.display.as_str()).collect()
}

fn clean(raw: &[&str]) -> Vec<PublisherTag> {
    clean_tags(names(raw))
}

fn tags_of(html: &str) -> Vec<PublisherTag> {
    page_tags(&Document::from(html), &url(PAGE))
}

/// Runs work that a hostile page must not make slow. Parsing the page is not part of it.
#[track_caller]
fn quickly<T>(work: impl FnOnce() -> T) -> T {
    within(Duration::from_secs(5), work)
}

// Authors

#[test]
fn a_name_in_json_ld_wins_over_a_link_in_meta() {
    let html = json_ld(&json!({"@type": "NewsArticle", "author": {"name": "Kristina Völk"}}))
        + r#"<meta property="article:author" content="https://www.facebook.com/bbcnews">"#;
    assert_eq!(
        read(&html).authors,
        sourced(names(&["Kristina Völk"]), Origin::JsonLd)
    );
}

#[test]
fn a_link_is_not_an_author() {
    for link in [
        "https://www.facebook.com/bbcnews",
        "www.example.com",
        "facebook.com/bbcnews",
        "//x.example/ana",
    ] {
        let html = json_ld(&json!({"@type": "Article", "author": link}))
            + &format!(r#"<meta name="author" content="{link}">"#);
        assert_eq!(read(&html).authors, None, "{link}");
    }
}

#[test]
fn a_link_in_json_ld_leaves_room_for_a_name_in_meta() {
    let html = json_ld(&json!({"@type": "Article", "author": "https://x.example/ana"}))
        + r#"<meta name="author" content="Ana Souza">"#;
    assert_eq!(
        read(&html).authors,
        sourced(names(&["Ana Souza"]), Origin::Meta)
    );
}

#[test]
fn authors_inside_a_graph_keep_their_order() {
    let html = json_ld(&json!({"@graph": [
        {"@type": "WebSite", "name": "News"},
        {"@type": ["Article"], "author": [{"name": "Zoe"}, {"name": "Ana"}]},
    ]}));
    assert_eq!(
        read(&html).authors,
        sourced(names(&["Zoe", "Ana"]), Origin::JsonLd)
    );
}

#[test]
fn an_author_given_by_id_is_looked_up_in_the_graph() {
    let html = json_ld(&json!({"@graph": [
        {"@type": "Article", "author": {"@id": "#ana"}},
        {"@type": "Person", "@id": "#ana", "name": "Ana"},
    ]}));
    assert_eq!(
        read(&html).authors,
        sourced(names(&["Ana"]), Origin::JsonLd)
    );
}

#[test]
fn visible_markup_gives_an_author_only_when_it_is_unambiguous() {
    let one = r#"<a rel="author">Ana</a><p>text</p><a rel="author">Ana</a>"#;
    assert_eq!(read(one).authors, sourced(names(&["Ana"]), Origin::Markup));
    let related = r#"<a rel="author">Ana</a><aside><a rel="author">Bruno</a></aside>"#;
    assert_eq!(read(related).authors, None);
}

// Choosing the article in JSON-LD

#[test]
fn only_the_json_ld_article_about_this_page_is_used() {
    let html = json_ld(&json!([
        {"@type": "Article", "headline": "Other", "url": "https://news.example/other",
         "author": {"name": "Wrong"}},
        {"@type": "Article", "headline": "This one", "mainEntityOfPage": {"@id": PAGE}},
    ]));
    let found = read(&html);
    assert_eq!(found.title, sourced("This one".into(), Origin::JsonLd));
    assert_eq!(found.authors, None);
}

#[test]
fn several_json_ld_articles_about_other_pages_are_ignored() {
    let html = json_ld(&json!([
        {"@type": "Article", "headline": "A", "url": "https://news.example/a", "keywords": "a"},
        {"@type": "Article", "headline": "B", "url": "https://news.example/b", "keywords": "b"},
    ]));
    assert_eq!(read(&html).title, None);
    assert_eq!(tags_of(&html), []);
}

// Dates

#[test]
fn an_update_before_publication_is_dropped() {
    let html = json_ld(&json!({"@type": "Article",
        "datePublished": "2026-12-27T10:00:00Z", "dateModified": "2026-12-26T10:00:00Z"}));
    let found = read(&html);
    assert_eq!(
        found.published,
        sourced(exact("2026-12-27T10:00:00Z"), Origin::JsonLd)
    );
    assert_eq!(found.updated, None);
}

#[test]
fn a_future_or_missing_date_sorts_by_first_seen() {
    let first_seen = time("2026-12-27T12:00:00Z");
    let mut article = Metadata::default();
    assert_eq!(sort_date(&article, first_seen), first_seen);
    article.published = sourced(exact("2099-01-01T00:00:00Z"), Origin::Feed);
    assert_eq!(sort_date(&article, first_seen), first_seen);
    let earlier = exact("2026-12-20T00:00:00Z");
    article.published = sourced(earlier, Origin::Feed);
    assert_eq!(sort_date(&article, first_seen), earlier.at);
}

/// Many Atom feeds give only the date of the last change.
#[test]
fn an_article_without_a_publishing_date_sorts_by_its_last_change() {
    let first_seen = time("2026-12-27T12:00:00Z");
    let mut article = Metadata {
        updated: sourced(exact("2026-09-27T00:00:00Z"), Origin::Feed),
        ..Metadata::default()
    };
    assert_eq!(
        sort_date(&article, first_seen),
        time("2026-09-27T00:00:00Z")
    );
    // A change after it was first seen does not move it to the top.
    article.updated = sourced(exact("2026-12-28T00:00:00Z"), Origin::Feed);
    assert_eq!(sort_date(&article, first_seen), first_seen);
}

#[test]
fn dates_are_read_in_the_formats_pages_use() {
    for (text, expected) in [
        ("2026-12-27T10:00:00-03:00", exact("2026-12-27T13:00:00Z")),
        ("2026-12-27T10:00:00-0300", exact("2026-12-27T13:00:00Z")),
        (
            "Sun, 27 Dec 2026 10:00:00 -0300",
            exact("2026-12-27T13:00:00Z"),
        ),
        (
            "Sun, 27 Dec 2026 10:00:00 GMT",
            exact("2026-12-27T10:00:00Z"),
        ),
        ("2026-12-27 10:00:00 UTC", exact("2026-12-27T10:00:00Z")),
        ("27 Dec 2026 10:00:00 Z", exact("2026-12-27T10:00:00Z")),
        ("27 Dec 2026 10:00:00 gmt", exact("2026-12-27T10:00:00Z")),
        // Most names of time zones are not certain.
        (
            "Sun, 27 Dec 2026 10:00:00 CET",
            vague("2026-12-27T10:00:00Z"),
        ),
        ("27 Dec 2026 10:00:00 BRT", vague("2026-12-27T10:00:00Z")),
        // Without an offset the time is read as UTC, and marked as not exact.
        ("2026-12-27T10:00:00", vague("2026-12-27T10:00:00Z")),
        ("2026-12-27", vague("2026-12-27T00:00:00Z")),
        // A day is not a moment, whatever its time zone.
        ("27 Dec 2026 UTC", vague("2026-12-27T00:00:00Z")),
    ] {
        let html = dated_meta(text);
        assert_eq!(
            read(&html).published,
            sourced(expected, Origin::Meta),
            "{text}"
        );
    }
}

/// A page whose JSON-LD gives this publication date.
fn dated(published: &str) -> String {
    json_ld(&json!({"@type": "Article", "datePublished": published}))
}

/// A `meta` tag that gives this publication date.
fn dated_meta(published: &str) -> String {
    format!(r#"<meta property="article:published_time" content="{published}">"#)
}

fn published_in_feed(date: ArticleDate) -> Metadata {
    Metadata {
        published: sourced(date, Origin::Feed),
        ..Metadata::default()
    }
}

#[test]
fn an_exact_date_replaces_a_vague_one_that_can_be_the_same_moment() {
    let exact_meta = dated_meta("2026-12-27T21:30:00Z");
    let moment = exact("2026-12-27T21:30:00Z");
    for vague_date in ["2026-12-27", "2026-12-27T18:30:00"] {
        let html = dated(vague_date);
        let feed = published_in_feed(moment);
        assert_eq!(merge(read(&html), feed.clone()).published, feed.published);
        assert_eq!(
            read(&(html + &exact_meta)).published,
            sourced(moment, Origin::Meta)
        );
    }
}

#[test]
fn an_exact_date_a_day_or_more_away_replaces_nothing() {
    for (page, feed) in [
        ("2015-05-01", "2026-12-27T08:00:00Z"),
        ("2026-12-27", "2026-12-28T00:00:00Z"),
        ("2026-12-27", "2026-12-26T00:00:00Z"),
    ] {
        let page = read(&dated(page));
        let merged = merge(page.clone(), published_in_feed(exact(feed)));
        assert_eq!(merged.published, page.published, "{feed}");
    }
    let meta = dated_meta("2026-12-27T08:00:00Z");
    let old = sourced(vague("2015-05-01T00:00:00Z"), Origin::JsonLd);
    assert_eq!(read(&(dated("2015-05-01") + &meta)).published, old);
}

#[test]
fn visible_markup_never_replaces_the_date_of_the_article() {
    for (published, other) in [
        ("2026-12-27", "2019-03-01T08:00:00Z"),
        ("2026-12-27T10:00:00", "2026-12-29T08:00:00Z"),
        ("2026-12-27", "2026-12-27T21:30:00Z"),
    ] {
        let markup = format!(r#"<time datetime="{other}">x</time>"#);
        for html in [dated(published), dated_meta(published)] {
            let expected = read(&html).published;
            assert!(expected.is_some());
            assert_eq!(read(&(html + &markup)).published, expected, "{other}");
        }
    }
    let feed = published_in_feed(vague("2026-12-27T00:00:00Z"));
    let page = read(r#"<time datetime="2019-03-01T08:00:00Z">x</time>"#);
    assert_eq!(merge(page, feed.clone()).published, feed.published);
}

#[test]
fn between_dates_of_one_kind_the_usual_order_applies() {
    let page = read(&(dated("2026-12-27") + &dated_meta("2026-12-26")));
    let expected = sourced(vague("2026-12-27T00:00:00Z"), Origin::JsonLd);
    assert_eq!(page.published, expected);
    let feed = published_in_feed(vague("2026-12-25T00:00:00Z"));
    assert_eq!(merge(page, feed).published, expected);
}

#[test]
fn a_date_before_1990_leaves_room_for_the_next_place() {
    let meta = dated_meta("2026-12-27T10:00:00Z");
    for unset in [
        "0001-01-01T00:00:00",
        "1970-01-01T00:00:00Z",
        "1989-12-31T23:59:59Z",
    ] {
        let html = dated(unset);
        assert_eq!(read(&html).published, None, "{unset}");
        assert_eq!(
            read(&(html + &meta)).published,
            sourced(exact("2026-12-27T10:00:00Z"), Origin::Meta)
        );
    }
    let first_day = dated("1990-01-01T00:00:00Z");
    assert!(read(&first_day).published.is_some());
}

#[test]
fn an_impossible_update_leaves_room_for_the_next_place() {
    let html = json_ld(&json!({"@type": "Article",
        "datePublished": "2026-12-27T10:00:00Z", "dateModified": "2026-12-26T10:00:00Z"}));
    let valid = exact("2026-12-28T10:00:00Z");
    let meta = r#"<meta property="article:modified_time" content="2026-12-28T10:00:00Z">"#;
    assert_eq!(read(&(html + meta)).updated, sourced(valid, Origin::Meta));

    let page = Metadata {
        updated: sourced(exact("2026-12-26T10:00:00Z"), Origin::JsonLd),
        ..Metadata::default()
    };
    let feed = Metadata {
        published: sourced(exact("2026-12-27T10:00:00Z"), Origin::Feed),
        updated: sourced(valid, Origin::Feed),
        ..Metadata::default()
    };
    assert_eq!(merge(page, feed).updated, sourced(valid, Origin::Feed));
}

#[test]
fn an_update_without_a_time_may_be_on_the_day_of_publication() {
    let updated = |day: &str| {
        let html = json_ld(&json!({"@type": "Article",
            "datePublished": "2026-12-27T10:00:00Z", "dateModified": day}));
        read(&html).updated
    };
    let same_day = sourced(vague("2026-12-27T00:00:00Z"), Origin::JsonLd);
    assert_eq!(updated("2026-12-27"), same_day);
    assert_eq!(updated("2026-12-26"), None);
}

#[test]
fn a_date_that_cannot_be_read_falls_through_to_the_next_place() {
    let html = dated("yesterday") + r#"<time datetime="2026-12-27T10:00:00Z">Sunday</time>"#;
    assert_eq!(
        read(&html).published,
        sourced(exact("2026-12-27T10:00:00Z"), Origin::Markup)
    );
}

// Language

#[test]
fn text_that_clearly_disagrees_overrides_the_declared_language() {
    let found = read_with_text(r#"<html lang="en"><p>x</p></html>"#, SPANISH);
    assert_eq!(found.language, sourced("es".into(), Origin::Detected));
}

#[test]
fn a_declared_language_is_kept_unless_the_text_clearly_disagrees() {
    for (lang, text) in [
        ("es-AR", SPANISH),
        ("en", "Hola"),
        // The detector does not know Galician, so it has no say.
        ("gl", SPANISH),
    ] {
        let found = read_with_text(&format!(r#"<html lang="{lang}"></html>"#), text);
        assert_eq!(found.language, sourced(lang.into(), Origin::Meta), "{lang}");
    }
}

#[test]
fn a_missing_language_is_detected_only_from_enough_text() {
    assert_eq!(
        read_with_text("<p>x</p>", SPANISH).language,
        sourced("es".into(), Origin::Detected)
    );
    assert_eq!(read_with_text("<p>x</p>", "Hola").language, None);
}

// Links

#[test]
fn a_canonical_link_counts_only_on_the_same_site() {
    let canonical =
        |link: &str| read(&format!(r#"<link rel="canonical" href="{link}">"#)).canonical;
    assert_eq!(
        canonical("https://www.news.example/story"),
        sourced(url("https://www.news.example/story"), Origin::Meta)
    );
    assert_eq!(canonical("/story"), sourced(url(PAGE), Origin::Meta));
    for other in [
        "https://other.example/story",
        "https://news.example.evil.example/story",
        "https://example/story",
        "https://news.example:8443/story",
        "javascript:alert(1)",
    ] {
        assert_eq!(canonical(other), None, "{other}");
    }
}

#[test]
fn an_image_must_be_a_web_link() {
    let image = |link: &str| read(&format!(r#"<meta property="og:image" content="{link}">"#)).image;
    assert_eq!(
        image("/a.jpg"),
        sourced(url("https://news.example/a.jpg"), Origin::Meta)
    );
    for bad in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:image/svg+xml,<svg/>",
        "",
    ] {
        assert_eq!(image(bad), None, "{bad}");
    }
}

// Text

#[test]
fn a_long_title_is_cut() {
    let html = format!(
        r#"<meta property="og:title" content="{}">"#,
        "ñ".repeat(10_000)
    );
    assert_eq!(read(&html).title, sourced("ñ".repeat(500), Origin::Meta));
}

#[test]
fn text_loses_control_and_direction_characters_and_extra_space() {
    let html = json_ld(&json!({"@type": "Article", "headline": "  a\u{0}\u{202e}b \n\t c  "}));
    assert_eq!(read(&html).title, sourced("ab c".into(), Origin::JsonLd));
}

#[test]
fn every_other_field_is_read() {
    let html = json_ld(
        &json!({"@type": "VideoObject", "publisher": {"name": "The News"},
            "articleSection": ["Tech", "World"], "image": [{"url": "/a.jpg"}],
            "description": "Short", "inLanguage": "pt-BR"}),
    ) + "<h1>Visible title</h1>";
    let found = read_with_text(&html, "one two — three");
    assert_eq!(found.title, sourced("Visible title".into(), Origin::Markup));
    assert_eq!(found.kind, sourced("video".into(), Origin::JsonLd));
    assert_eq!(found.site_name, sourced("The News".into(), Origin::JsonLd));
    assert_eq!(found.section, sourced("Tech".into(), Origin::JsonLd));
    assert_eq!(found.description, sourced("Short".into(), Origin::JsonLd));
    assert_eq!(
        found.image,
        sourced(url("https://news.example/a.jpg"), Origin::JsonLd)
    );
    assert_eq!(found.language, sourced("pt-BR".into(), Origin::JsonLd));
    assert_eq!(found.word_count, 3);
}

// Merging

#[test]
fn merging_prefers_json_ld_then_meta_then_feed_then_markup() {
    let titled = |origin| Metadata {
        title: sourced(format!("{origin:?}"), origin),
        ..Metadata::default()
    };
    for (page, winner) in [
        (Origin::JsonLd, Origin::JsonLd),
        (Origin::Meta, Origin::Meta),
        (Origin::Markup, Origin::Feed),
    ] {
        let merged = merge(titled(page), titled(Origin::Feed));
        assert_eq!(merged.title.unwrap().origin, winner);
    }
    assert_eq!(
        merge(Metadata::default(), titled(Origin::Feed)),
        titled(Origin::Feed)
    );
}

#[test]
fn merging_checks_the_dates_again() {
    let page = Metadata {
        published: sourced(exact("2026-12-27T10:00:00Z"), Origin::Meta),
        ..Metadata::default()
    };
    let feed = Metadata {
        updated: sourced(exact("2026-12-26T10:00:00Z"), Origin::Feed),
        ..Metadata::default()
    };
    assert_eq!(merge(page, feed).updated, None);
}

#[test]
fn merging_keeps_a_detected_language_only_when_the_feed_disagrees() {
    let language = |code: &str, origin| Metadata {
        language: sourced(code.into(), origin),
        ..Metadata::default()
    };
    let detected = || language("pt", Origin::Detected);
    assert_eq!(merge(detected(), language("en", Origin::Feed)), detected());
    assert_eq!(
        merge(detected(), language("pt-BR", Origin::Feed)),
        language("pt-BR", Origin::Feed)
    );
}

#[test]
fn a_feed_cannot_set_the_canonical_link() {
    let feed = Metadata {
        canonical: sourced(url("https://victim.example/"), Origin::Feed),
        ..Metadata::default()
    };
    assert_eq!(merge(Metadata::default(), feed).canonical, None);
}

// Tags

/// The tags of a page with these `rel="tag"` links.
fn linked_tags(links: &[&str]) -> Vec<String> {
    let html: String = links
        .iter()
        .map(|text| format!(r#"<a rel="nofollow tag">{text}</a> "#))
        .collect();
    let tags = tags_of(&html);
    tags.into_iter().map(|tag| tag.display).collect()
}

#[test]
fn a_clear_counter_is_removed_from_a_tag_link() {
    for (text, expected) in [
        ("ai 2,369", "ai"),
        ("ai <span>\n 2.369</span>", "ai"),
        ("ai (2,369)", "ai"),
        ("ai (12)", "ai"),
        ("ai(12)", "ai"),
        ("ai 523", "ai 523"),
        ("ai 1234,567", "ai 1234,567"),
        ("Boeing 737", "Boeing 737"),
        ("Ley 155", "Ley 155"),
        ("web 2.0", "web 2.0"),
        ("python 3", "python 3"),
        ("Mundial 2026", "Mundial 2026"),
        ("1984", "1984"),
        ("(12)", "(12)"),
    ] {
        assert_eq!(linked_tags(&[text]), [expected]);
    }
}

#[test]
fn plain_numbers_are_counters_when_every_tag_link_ends_in_one() {
    assert_eq!(
        linked_tags(&["ai 523", "rust 7", "linux 2013"]),
        ["ai", "rust", "linux"]
    );
    assert_eq!(linked_tags(&["ai 2,369", "rust 7"]), ["ai", "rust"]);
    // One link without a number shows that the numbers belong to the tags.
    assert_eq!(
        linked_tags(&["Boeing 737", "aviones"]),
        ["Boeing 737", "aviones"]
    );
    // The same link above and below the article says nothing new.
    assert_eq!(linked_tags(&["Boeing 737", "Boeing 737"]), ["Boeing 737"]);
    let years = ["Mundial 2026", "Elecciones 2024"];
    assert_eq!(linked_tags(&years), years);
}

#[test]
fn numbers_in_feed_categories_are_kept() {
    let raw = ["web 2.0", "python 3", "ai 2,369"];
    assert_eq!(displays(&clean(&raw)), raw);
}

#[test]
fn spellings_that_differ_in_case_or_accents_are_one_tag() {
    let expected = PublisherTag {
        display: "IA".into(),
        key: "ia".into(),
    };
    assert_eq!(clean(&["IA", "ia", "Ía"]), [expected]);
}

#[test]
fn marks_that_are_not_accents_stay_in_the_key() {
    let raw = ["ガス", "カス", "हिन्दी"];
    let tags = clean(&raw);
    let keys: Vec<_> = tags.iter().map(|tag| tag.key.as_str()).collect();
    assert_eq!(keys, raw);
}

#[test]
fn only_ten_tags_of_forty_characters_are_kept() {
    let long = "x".repeat(41);
    let fits = "y".repeat(40);
    let raw = [long, fits.clone(), " ".into()]
        .into_iter()
        .chain((1..=40).map(|n| format!("tag {n}")));
    let expected: Vec<_> = std::iter::once(fits)
        .chain((1..=9).map(|n| format!("tag {n}")))
        .collect();
    assert_eq!(displays(&clean_tags(raw)), expected);
}

#[test]
fn header_keywords_are_ignored() {
    assert_eq!(
        tags_of(r#"<meta name="keywords" content="site, wide">"#),
        []
    );
}

#[test]
fn page_tags_come_from_meta_json_ld_and_tag_links() {
    let html = r#"<meta property="article:tag" content="Rust">"#.to_string()
        + &json_ld(&json!({"@type": "Article", "keywords": "rust, async"}))
        + r#"<a rel="tag">Tokio</a><a href="/x">not a tag</a>"#;
    assert_eq!(displays(&tags_of(&html)), ["Rust", "async", "Tokio"]);
    let list = json_ld(&json!({"@type": "Article", "keywords": ["a", {"name": "b"}, 3]}));
    assert_eq!(displays(&tags_of(&list)), ["a", "b"]);
}

#[test]
fn markup_in_a_tag_stays_plain_text() {
    let hostile = "<img src=x onerror=alert(1)>";
    assert_eq!(displays(&clean(&[hostile])), [hostile]);
}

// Hostile JSON-LD

#[test]
fn broken_or_huge_json_ld_leaves_the_other_places_working() {
    let huge = json!({"@type": "Article", "headline": "x".repeat(5_000_000)}).to_string();
    let deep = "[".repeat(100_000);
    for data in ["{\"@type\": \"Article\", ", &huge, &deep] {
        let html = format!(
            r#"<meta property="og:title" content="T"><meta property="article:tag" content="t">
            <script type="application/ld+json">{data}</script>"#
        );
        assert_eq!(read(&html).title, sourced("T".into(), Origin::Meta));
        assert_eq!(displays(&tags_of(&html)), ["t"]);
    }
}

#[test]
fn json_ld_that_points_at_itself_ends() {
    let html = json_ld(
        &json!({"@type": "Article", "@id": "#a", "author": {"@id": "#a"},
        "image": {"@id": "#a"}, "headline": "T"}),
    );
    assert_eq!(read(&html).title, sourced("T".into(), Origin::JsonLd));
}

#[test]
fn a_page_full_of_metadata_is_read_quickly() {
    let mut html = String::new();
    for n in 0..20_000 {
        html.push_str(r#"<meta property="article:tag" content="same"><a rel="tag">same</a>"#);
        write!(
            html,
            r#"<a rel="author">Ana</a><time datetime="{n}">x</time>"#
        )
        .unwrap();
    }
    let doc = Document::from(html);
    let text = SPANISH.repeat(10_000);
    quickly(|| page_metadata(&doc, &url(PAGE), &text));
    assert_eq!(displays(&quickly(|| page_tags(&doc, &url(PAGE)))), ["same"]);
}

#[test]
fn many_canonical_and_json_ld_links_are_matched_quickly() {
    let mut html: String = (0..50_000)
        .map(|n| format!(r#"<link rel="canonical" href="https://a.example/{n}">"#))
        .collect();
    let other = json!({"@type": "Article", "url": "https://b.example/", "keywords": "one"});
    html += &json_ld(&json!(vec![other; 12_000]));
    let doc = Document::from(html);
    assert_eq!(quickly(|| page_tags(&doc, &url(PAGE))), []);
}

#[test]
fn nested_dates_that_cannot_be_read_are_skipped_quickly() {
    let block = "<time>".repeat(500) + &"x".repeat(10_000) + &"</time>".repeat(500);
    let doc = Document::from(block.repeat(100));
    assert_eq!(
        quickly(|| page_metadata(&doc, &url(PAGE), "")).published,
        None
    );
}

#[test]
fn many_references_to_one_huge_object_are_read_quickly() {
    let reference = json!({"@id": "#x"});
    let blank = " ".repeat(450_000);
    let authors = json!([
        {"@type": "Article", "author": vec![reference.clone(); 38_000]},
        {"@id": "#x", "name": blank},
    ]);
    let link = format!("https://b.example/{}", "é".repeat(200_000));
    let articles = json!([
        vec![json!({"@type": "Article", "url": reference}); 10_000],
        {"@id": "#x", "url": link},
    ]);
    for data in [authors, articles] {
        let html = json_ld(&data);
        assert!(html.len() < 1_000_000, "{}", html.len());
        let doc = Document::from(html);
        assert_eq!(
            quickly(|| page_metadata(&doc, &url(PAGE), "")).authors,
            None
        );
        quickly(|| page_tags(&doc, &url(PAGE)));
    }
}

#[test]
fn a_huge_comma_list_of_tags_is_read_quickly() {
    let list = "a,".repeat(2_500_000);
    let html = format!(r#"<meta property="article:tag" content="{list}">"#);
    let doc = Document::from(html);
    assert_eq!(displays(&quickly(|| page_tags(&doc, &url(PAGE)))), ["a"]);
}

/// Processor time, and compared with the same names that are not deep, so that neither other programs
/// nor a slow computer change the result.
#[test]
fn many_names_deep_in_a_page_are_skipped_quickly() {
    for element in ["<b itemprop=name></b>", "<title></title>"] {
        let time = |depth: usize| {
            let html = "<div>".repeat(depth) + &element.repeat(1_250_000 / element.len());
            let doc = Document::from(html);
            let start = ThreadTime::now();
            let found = page_metadata(&doc, &url(PAGE), "");
            let took = start.elapsed();
            assert_eq!((found.authors, found.title), (None, None), "{element}");
            took
        };
        let (deep, flat) = (time(500), time(1));
        // The rest is for a clock that moves in steps, as on Windows.
        assert!(
            deep < flat * 4 + Duration::from_millis(200),
            "{element}: {deep:?}, not deep {flat:?}"
        );
    }
}

// Hidden characters

#[test]
fn characters_that_hide_or_reorder_text_are_dropped() {
    for hidden in [
        '\u{ad}',
        '\u{61c}',
        '\u{115f}',
        '\u{180e}',
        '\u{200b}',
        '\u{200e}',
        '\u{200f}',
        '\u{202e}',
        '\u{2060}',
        '\u{2063}',
        '\u{2066}',
        '\u{206a}',
        '\u{3164}',
        '\u{feff}',
        '\u{fff9}',
        '\u{e0041}',
        '\u{e0100}',
    ] {
        let code = u32::from(hidden);
        let html = json_ld(
            &json!({"@type": "Article", "headline": format!("I{hidden}A{hidden}"),
            "author": hidden.to_string()}),
        ) + r#"<meta name="author" content="Ana">"#;
        let found = read(&html);
        assert_eq!(
            found.title,
            sourced("IA".into(), Origin::JsonLd),
            "{code:x}"
        );
        assert_eq!(
            found.authors,
            sourced(names(&["Ana"]), Origin::Meta),
            "{code:x}"
        );
        let spelled = [format!("I{hidden}A"), "IA".into(), hidden.to_string()];
        assert_eq!(displays(&clean_tags(spelled)), ["IA"], "{code:x}");
    }
}

#[test]
fn joiners_stay_inside_text_but_are_not_text_alone() {
    let persian = "می\u{200c}خواهم";
    let family = "👨\u{200d}👩\u{200d}👧";
    assert_eq!(displays(&clean(&[persian, family])), [persian, family]);
    assert_eq!(
        displays(&clean(&["IA", "IA\u{200d}", "\u{200c}IA", "I\u{200d}A"])),
        ["IA"]
    );
    assert_eq!(
        clean(&[
            "\u{200c}",
            "\u{200d} \u{200d}",
            "\u{301}",
            "\u{fe0f}",
            "\u{2800}"
        ]),
        []
    );
}

// Names, links and text

#[test]
fn a_single_json_ld_article_about_another_page_is_ignored() {
    let html = |fields: &str| {
        format!(
            r#"<link rel="canonical" href="{PAGE}"><meta property="og:title" content="Right">
            <script type="application/ld+json">{{"@type": "Article", "headline": "Json",
            "keywords": "tag", {fields}}}</script>"#
        )
    };
    for other in [
        r#""url": "https://news.example/other""#,
        r#""url": "/other""#,
        r#""mainEntityOfPage": {"@id": "https://news.example/other"}"#,
        r#""@id": "https://news.example/other#article""#,
    ] {
        let html = html(other);
        assert_eq!(
            read(&html).title,
            sourced("Right".into(), Origin::Meta),
            "{other}"
        );
        assert_eq!(tags_of(&html), [], "{other}");
    }
    for same in [
        r#""url": "https://news.example/story/""#,
        r##""@id": "#article""##,
        r#""@id": "_:b0""#,
        r#""mainEntityOfPage": true"#,
    ] {
        let html = html(same);
        assert_eq!(
            read(&html).title,
            sourced("Json".into(), Origin::JsonLd),
            "{same}"
        );
        assert_eq!(displays(&tags_of(&html)), ["tag"], "{same}");
    }
}

#[test]
fn the_page_address_confirms_an_article_without_a_canonical_link() {
    let tags = |link: &str| {
        tags_of(&json_ld(
            &json!({"@type": "Article", "url": link, "keywords": "tag"}),
        ))
    };
    assert_eq!(displays(&tags(PAGE)), ["tag"]);
    assert_eq!(displays(&tags("/story")), ["tag"]);
    assert_eq!(tags("https://news.example/other"), []);
    assert_eq!(tags("/other"), []);
}

#[test]
fn tracking_parameters_and_fragments_do_not_make_another_page() {
    let is_used = |page: &str, link: &str| {
        let html =
            json_ld(&json!({"@type": "Article", "url": link, "headline": "T", "keywords": "t"}));
        let doc = Document::from(html);
        let title = page_metadata(&doc, &url(page), "").title.is_some();
        assert_eq!(page_tags(&doc, &url(page)).len(), usize::from(title));
        title
    };
    for tracked in [
        "?utm_source=rss",
        "?UTM_Source=rss&utm_medium=feed#top",
        "?fbclid=1&gclid=2&mc_cid=3&mc_eid=4",
        "#comments",
        "?",
    ] {
        let tracked = format!("{PAGE}{tracked}");
        assert!(is_used(&tracked, PAGE), "{tracked}");
        assert!(is_used(PAGE, &tracked), "{tracked}");
    }
    for (page, link, same) in [
        ("?utm_source=rss&id=5&fbclid=1", "?id=5", true),
        ("", "?id=5", false),
        ("?id=6&utm_source=rss", "?id=5", false),
        // Only whole names count.
        ("?my_utm_source=1", "", false),
    ] {
        let used = is_used(&format!("{PAGE}{page}"), &format!("{PAGE}{link}"));
        assert_eq!(used, same, "{page} {link}");
    }
}

#[test]
fn a_canonical_link_to_another_site_confirms_nothing() {
    let html = r#"<link rel="canonical" href="https://other.example/story">"#.to_string()
        + &json_ld(
            &json!({"@type": "Article", "url": "https://other.example/story",
            "headline": "Other", "keywords": "tag"}),
        );
    assert_eq!(read(&html).title, None);
    assert_eq!(tags_of(&html), []);
}

#[test]
fn domains_and_addresses_are_not_names() {
    let author = |name: &str| read(&json_ld(&json!({"@type": "Article", "author": name}))).authors;
    for link in [
        "WWW.Example.com",
        "elpais.com",
        "ELPAIS.COM",
        "blog.elpais.com.uy",
        "mailto:ana@x.example",
    ] {
        assert_eq!(author(link), None, "{link}");
    }
    for name in ["J.K.Rowling", "will.i.am", "Ana P.", "Dr. Ana Souza"] {
        assert_eq!(author(name), sourced(names(&[name]), Origin::JsonLd));
    }
}

#[test]
fn a_canonical_link_loses_its_user_name_and_password() {
    let html = r#"<link rel="canonical" href="https://user:pw@news.example/story">"#;
    assert_eq!(read(html).canonical, sourced(url(PAGE), Origin::Meta));
}

#[test]
fn website_is_not_a_kind() {
    let kind = |value: &str| read(&format!(r#"<meta property="og:type" content="{value}">"#)).kind;
    assert_eq!(kind("website"), None);
    assert_eq!(kind("Website"), None);
    assert_eq!(kind("video.other"), sourced("video".into(), Origin::Meta));
}

#[test]
fn lines_in_a_heading_are_separated_and_code_is_left_out() {
    let title = |html: &str| {
        read(&format!("<h1>{html}</h1>"))
            .title
            .map(|title| title.value)
    };
    for (html, expected) in [
        ("First line<br>Second line", "First line Second line"),
        ("<div>First</div>second", "First second"),
        ("un<b>believ</b>able", "unbelievable"),
        (
            "<style>.a{color:red}</style>Title<script>x()</script>",
            "Title",
        ),
    ] {
        assert_eq!(title(html).as_deref(), Some(expected));
    }
    // Only the start of a huge element is searched.
    assert_eq!(title(&("<i></i>".repeat(1_000) + "late")), None);
}

#[test]
fn entities_in_json_ld_are_decoded_once_into_plain_text() {
    let html = json_ld(&json!({"@type": "Article",
        "headline": "educaci&oacute;n &amp;amp; <b>I&#43;D</b> &lt;script&gt;",
        "author": "Jos&eacute;", "keywords": "R&amp;D, a&ntilde;o"}));
    let found = read(&html);
    let title = "educación &amp; <b>I+D</b> <script>";
    assert_eq!(found.title, sourced(title.into(), Origin::JsonLd));
    assert_eq!(found.authors, sourced(names(&["José"]), Origin::JsonLd));
    assert_eq!(displays(&tags_of(&html)), ["R&D", "año"]);
}

#[test]
fn comma_lists_of_tags_are_split() {
    let meta = r#"<meta property="article:tag" content="IA, Google, Android">"#;
    assert_eq!(displays(&tags_of(meta)), ["IA", "Google", "Android"]);
    let keywords = |list: Value| tags_of(&json_ld(&json!({"@type": "Article", "keywords": list})));
    assert_eq!(displays(&keywords(json!(["IA, Google"]))), ["IA", "Google"]);
    let several = ["Washington, D.C.", "Google"];
    assert_eq!(displays(&keywords(json!(several))), several);
}

// Limits and rare cases

#[test]
fn an_unclear_language_is_not_detected() {
    assert!(UNCLEAR.chars().filter(|c| c.is_alphabetic()).count() > 100);
    assert_eq!(read_with_text("<p>x</p>", UNCLEAR).language, None);
    assert_eq!(
        read_with_text(r#"<html lang="en"></html>"#, UNCLEAR).language,
        sourced("en".into(), Origin::Meta)
    );
}

#[test]
fn long_lists_of_authors_and_long_links_are_limited() {
    let many: Vec<_> = (0..50).map(|n| format!("Author {n}")).collect();
    let html = json_ld(&json!({"@type": "Article", "author": many,
        "image": format!("/{}", "a".repeat(3_000))}));
    let found = read(&html);
    assert_eq!(found.authors, sourced(many[..20].to_vec(), Origin::JsonLd));
    assert_eq!(found.image, None);
}

#[test]
fn merging_uses_the_feed_word_count_only_without_a_page_text() {
    let words = |word_count| Metadata {
        word_count,
        ..Metadata::default()
    };
    assert_eq!(merge(words(0), words(7)).word_count, 7);
    assert_eq!(merge(words(9), words(7)).word_count, 9);
}

#[test]
fn close_languages_and_old_codes_do_not_disagree() {
    let language = |code: &str, origin| Metadata {
        language: sourced(code.into(), origin),
        ..Metadata::default()
    };
    for (detected, declared) in [("hr", "sr"), ("he", "iw"), ("nb", "no")] {
        let feed = language(declared, Origin::Feed);
        assert_eq!(
            merge(language(detected, Origin::Detected), feed.clone()),
            feed
        );
    }
}
