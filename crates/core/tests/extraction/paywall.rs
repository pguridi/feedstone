//! A page that says it is for subscribers and is cut is known as such. A complete article never is.

use std::thread;
use std::time::{Duration, Instant};

use feedstone_core::extract::ExtractError;

use crate::{FIRST, LAST, MIDDLE, long_text, page, paragraphs};

const TEASER: &str = "The harbour opens again on Monday, says the city.";

/// A page whose data has `fields` about its article.
fn declared(fields: &str, body: &str) -> String {
    format!(
        "<html><head><script type='application/ld+json'>{{\"@type\": \"NewsArticle\", \
         \"headline\": \"The harbour\", {fields}}}</script></head>\
         <body><h1>The harbour</h1>{body}</body></html>"
    )
}

/// The same for an article with a part that is only for subscribers.
fn locked(selector: &str, body: &str) -> String {
    let fields = format!(
        "\"isAccessibleForFree\": false, \"hasPart\": {{\"@type\": \"WebPageElement\", \
         \"isAccessibleForFree\": \"False\", \"cssSelector\": \"{selector}\"}}"
    );
    declared(&fields, body)
}

#[track_caller]
fn assert_paywalled(html: &str) {
    assert_eq!(
        page(html).map(|found| found.text),
        Err(ExtractError::Paywalled)
    );
}

#[track_caller]
fn assert_free(html: &str) {
    let found = page(html).unwrap();
    assert!(found.text.contains(FIRST), "{}", found.text);
}

#[test]
fn a_page_that_hides_the_locked_part_is_paywalled_and_never_shows_it() {
    for hidden in ["hidden", "style='display: none'", "aria-hidden='true'"] {
        let body = format!(
            "<p>{TEASER}</p><div class='text paywall' {hidden}>{}</div>",
            long_text()
        );
        assert_paywalled(&locked(".paywall", &body));
        // Also when a box around it is hidden, and when it is known by its ID.
        let body = format!(
            "<p>{TEASER}</p><div {hidden}><div id='rest'>{}</div></div>",
            long_text()
        );
        assert_paywalled(&locked("#rest", &body));
        // Without the declaration the article is what the page shows.
        let html = format!("<body><h1>The harbour</h1>{body}</body>");
        assert!(!page(&html).is_ok_and(|found| found.text.contains(MIDDLE)));
    }
}

#[test]
fn a_page_with_only_a_short_teaser_is_paywalled() {
    let teaser = format!("<p>{TEASER}</p>");
    // The locked part is empty, or is not there at all.
    assert_paywalled(&locked(
        ".paywall",
        &format!("{teaser}<div class='paywall'></div>"),
    ));
    assert_paywalled(&locked(".paywall", &teaser));
    assert_paywalled(&locked(".paywall", ""));
}

#[test]
fn a_page_with_much_less_text_than_it_says_is_paywalled() {
    let body = paragraphs(&[FIRST, MIDDLE, LAST]);
    for free in ["false", "\"False\"", "\"http://schema.org/False\""] {
        let words = format!("\"isAccessibleForFree\": {free}, \"wordCount\": 1200");
        assert_paywalled(&declared(&words, &body));
    }
    let text = format!(
        "\"isAccessibleForFree\": false, \"articleBody\": \"{}\"",
        [FIRST, MIDDLE, LAST].join(" ").repeat(4)
    );
    assert_paywalled(&declared(&text, &body));
}

#[test]
fn a_cut_page_with_a_notice_is_paywalled() {
    for notice in [
        "This post is for paid subscribers",
        "Subscribe to continue reading.",
        "Este artículo es solo para suscriptores.",
        "Suscríbete para seguir leyendo",
        "Este conteúdo é exclusivo para assinantes.",
        "Assine para continuar lendo",
    ] {
        let short = format!(
            "<h1>The harbour</h1><p>{TEASER}</p><div class='subscribe'><p>{notice}</p></div>"
        );
        assert_paywalled(&short);
        let cut = format!(
            "<h1>The harbour</h1>{}<p>And then the mayor said that…</p><div><h3>{notice}</h3></div>",
            long_text()
        );
        assert_paywalled(&cut);
    }
}

#[test]
fn a_complete_article_is_never_paywalled() {
    let text = long_text();
    // Many sites give a few articles to everybody, and say all the same that they are not free.
    assert_free(&declared("\"isAccessibleForFree\": false", &text));
    assert_free(&locked(".text", &format!("<div class='text'>{text}</div>")));
    assert_free(&locked(".paywall", &text));
    // The named part is only the box that asks to subscribe.
    let ask = "<div class='paywall' hidden><p>Subscribe to continue reading.</p></div>";
    assert_free(&locked(".paywall", &format!("{text}{ask}")));
    assert_free(&locked(
        ".paywall",
        &format!("{text}<div class='paywall'></div>"),
    ));
    // The notice is there for other articles, and this one has its end.
    assert_free(&format!(
        "<h1>The harbour</h1>{text}<p>Subscribe to continue reading.</p>"
    ));
    // A second copy of the text, or of a part of it, for another kind of screen.
    let copy = format!("{text}<div class='text' hidden>{text}</div>");
    assert_free(&locked(".text", &copy));
    // The words are counted in another way.
    assert_free(&declared(
        "\"isAccessibleForFree\": false, \"wordCount\": 110",
        &text,
    ));
    // It is free.
    let free = "\"isAccessibleForFree\": true, \"wordCount\": 5000";
    assert_free(&declared(free, &text));
}

#[test]
fn a_short_article_about_subscribers_is_not_paywalled() {
    for text in [
        "The paper says that this post is for paid subscribers of the harbour club.",
        "The city will subscribe to continue reading the water levels of the harbour…",
    ] {
        let found = page(&format!("<h1>The harbour</h1><p>{text}</p>")).unwrap();
        assert!(found.text.contains(text));
    }
    // A short note that is complete, says its own data.
    let note = declared(
        "\"isAccessibleForFree\": false, \"wordCount\": 9",
        &format!("<p>{TEASER}</p>"),
    );
    assert!(page(&note).is_ok());
    // A short note that is complete, on a site that says nothing about access.
    assert!(page(&format!("<h1>The harbour</h1><p>{TEASER}</p>")).is_ok());
}

#[test]
fn data_about_another_article_does_not_count() {
    let html = locked(".paywall", &long_text()).replace(
        "\"headline\"",
        "\"wordCount\": 9000, \"url\": \"https://example.com/another\", \"headline\"",
    );
    assert_free(&html);
}

#[test]
fn hostile_data_about_access_is_harmless() {
    let text = long_text();
    let selectors = [
        "*",
        "",
        ".",
        "#",
        "div",
        ".a .b",
        ".a,.b",
        ":not(.x)",
        ":has(:has(*))",
        "[hidden]",
        ".\\\\2e",
        "..a",
    ];
    for selector in selectors {
        assert_free(&locked(selector, &text));
    }
    for value in [
        "-5",
        "1e308",
        "\"many\"",
        "[]",
        "{}",
        "null",
        "\"99999999999999999999999\"",
    ] {
        let fields =
            format!("\"isAccessibleForFree\": false, \"wordCount\": {value}, \"hasPart\": {value}");
        let found = page(&declared(&fields, &text));
        assert!(
            matches!(found, Ok(_) | Err(ExtractError::Paywalled)),
            "{value}"
        );
    }
}

#[test]
fn hostile_pages_about_access_do_not_take_long() {
    let part = r#"{"isAccessibleForFree": false, "cssSelector": ".p"}"#;
    let parts = format!(
        "\"isAccessibleForFree\": false, \"hasPart\": [{}]",
        vec![part; 15_000].join(",")
    );
    let text = long_text();
    let pages = [
        declared(
            &parts,
            &format!("{}{text}", "<div class='p'><b>x</b></div>".repeat(20_000)),
        ),
        locked(
            ".p",
            &format!(
                "{}{text}{}",
                "<div class='p'>x".repeat(200),
                "</div>".repeat(200)
            ),
        ),
        locked(
            ".p",
            &format!("<div class='{}'>x</div>{text}", "a ".repeat(1_000_000)),
        ),
        format!(
            "<h1>x</h1>{text}{}<p>…</p>",
            "<p>Subscribe. </p>".repeat(20_000)
        ),
    ];
    thread::scope(|scope| {
        for (number, html) in pages.iter().enumerate() {
            scope.spawn(move || {
                let start = Instant::now();
                let _ = page(html);
                let took = start.elapsed();
                assert!(took < Duration::from_secs(20), "page {number}: {took:?}");
            });
        }
    });
}
