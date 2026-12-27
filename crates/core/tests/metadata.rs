//! Metadata and publisher tags, read from friendly and hostile pages.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use dom_smoothie::dom_query::Document;
use feedstone_core::extract::metadata::{
    Metadata, Origin, Sourced, merge, page_metadata, sort_date,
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

fn url(link: &str) -> Url {
    Url::parse(link).unwrap()
}

fn time(text: &str) -> Timestamp {
    text.parse().unwrap()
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
    page_tags(&Document::from(html))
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
        sourced(time("2026-12-27T10:00:00Z"), Origin::JsonLd)
    );
    assert_eq!(found.updated, None);
}

#[test]
fn a_future_or_missing_date_sorts_by_first_seen() {
    let first_seen = time("2026-12-27T12:00:00Z");
    let mut article = Metadata::default();
    assert_eq!(sort_date(&article, first_seen), first_seen);
    article.published = sourced(time("2099-01-01T00:00:00Z"), Origin::Feed);
    assert_eq!(sort_date(&article, first_seen), first_seen);
    let earlier = time("2026-12-20T00:00:00Z");
    article.published = sourced(earlier, Origin::Feed);
    assert_eq!(sort_date(&article, first_seen), earlier);
}

#[test]
fn dates_are_read_in_the_formats_pages_use() {
    for (text, expected) in [
        ("2026-12-27T10:00:00-03:00", "2026-12-27T13:00:00Z"),
        ("2026-12-27T10:00:00-0300", "2026-12-27T13:00:00Z"),
        ("Sun, 27 Dec 2026 10:00:00 -0300", "2026-12-27T13:00:00Z"),
        // Without an offset the time is read as UTC.
        ("2026-12-27T10:00:00", "2026-12-27T10:00:00Z"),
        ("2026-12-27", "2026-12-27T00:00:00Z"),
    ] {
        let html = format!(r#"<meta property="article:published_time" content="{text}">"#);
        assert_eq!(
            read(&html).published,
            sourced(time(expected), Origin::Meta),
            "{text}"
        );
    }
}

#[test]
fn a_date_that_cannot_be_read_falls_through_to_the_next_place() {
    let html = json_ld(&json!({"@type": "Article", "datePublished": "yesterday"}))
        + r#"<time datetime="2026-12-27T10:00:00Z">Sunday</time>"#;
    assert_eq!(
        read(&html).published,
        sourced(time("2026-12-27T10:00:00Z"), Origin::Markup)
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
        published: sourced(time("2026-12-27T10:00:00Z"), Origin::Meta),
        ..Metadata::default()
    };
    let feed = Metadata {
        updated: sourced(time("2026-12-26T10:00:00Z"), Origin::Feed),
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

#[test]
fn a_counter_is_removed_from_a_tag_link() {
    for (text, expected) in [
        ("ai 2,369", "ai"),
        ("ai <span>\n 2.369</span>", "ai"),
        ("ai 523", "ai"),
        ("web 2.0", "web 2.0"),
        ("python 3", "python 3"),
        ("Mundial 2026", "Mundial 2026"),
        ("1984", "1984"),
    ] {
        let tags = tags_of(&format!(r#"<a rel="nofollow tag">{text}</a>"#));
        assert_eq!(displays(&tags), [expected]);
    }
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
    let start = Instant::now();
    page_metadata(&doc, &url(PAGE), &SPANISH.repeat(10_000));
    assert_eq!(displays(&page_tags(&doc)), ["same"]);
    let taken = start.elapsed();
    assert!(taken < Duration::from_secs(5), "{taken:?}");
}

#[test]
fn many_canonical_and_json_ld_links_are_matched_quickly() {
    let links = r#"<link rel="canonical" href="a:b">"#.repeat(50_000);
    let html = links
        + &json_ld(&json!({"@type": "Article", "url": vec!["a:c"; 100_000], "keywords": "one"}));
    let doc = Document::from(html);
    let start = Instant::now();
    assert_eq!(displays(&page_tags(&doc)), ["one"]);
    let taken = start.elapsed();
    assert!(taken < Duration::from_secs(5), "{taken:?}");
}

#[test]
fn nested_dates_that_cannot_be_read_are_skipped_quickly() {
    let block = "<time>".repeat(500) + &"x".repeat(10_000) + &"</time>".repeat(500);
    let doc = Document::from(block.repeat(100));
    let start = Instant::now();
    assert_eq!(page_metadata(&doc, &url(PAGE), "").published, None);
    let taken = start.elapsed();
    assert!(taken < Duration::from_secs(5), "{taken:?}");
}
