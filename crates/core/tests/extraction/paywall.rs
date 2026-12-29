//! A page that says it is for subscribers and is cut is known as such. A complete article never is.

use feedstone_core::extract::ExtractError;

use crate::{FIRST, MIDDLE, assert_fast, long_text, page};

const TEASER: &str = "The harbour opens again on Monday, says the city.";

/// The same, visibly cut.
const STOPS: &str = "The harbour opens again on Monday, says the city, but…";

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
    assert_keeps(html, FIRST);
}

#[track_caller]
fn assert_keeps(html: &str, text: &str) {
    let found = page(html).unwrap();
    assert!(found.text.contains(text), "{}", found.text);
}

#[test]
fn a_page_that_hides_the_locked_part_is_paywalled_and_never_shows_it() {
    for hidden in ["hidden", "style='display: none'", "aria-hidden='true'"] {
        let body = format!(
            "<p>{STOPS}</p><div class='text paywall' {hidden}>{}</div>",
            long_text()
        );
        assert_paywalled(&locked(".paywall", &body));
        // Also when a box around it is hidden, and when it is known by its ID.
        let body = format!(
            "<p>{STOPS}</p><div {hidden}><div id='rest'>{}</div></div>",
            long_text()
        );
        assert_paywalled(&locked("#rest", &body));
        // Without the declaration the article is what the page shows.
        let html = format!("<body><h1>The harbour</h1>{body}</body>");
        assert!(!page(&html).is_ok_and(|found| found.text.contains(MIDDLE)));
    }
}

#[test]
fn a_short_text_alone_is_no_sign() {
    // The page may say so about every article, and this one is a short note.
    for html in [
        locked(
            ".paywall",
            &format!("<p>{TEASER}</p><div class='paywall'></div>"),
        ),
        locked(".paywall", &format!("<p>{TEASER}</p>")),
        declared(
            "\"isAccessibleForFree\": false",
            &format!("<p>{TEASER}</p>"),
        ),
        format!("<h1>The harbour</h1><p>{TEASER}</p><p>Subscribe to continue reading.</p>"),
    ] {
        assert_keeps(&html, TEASER);
    }
}

#[test]
fn a_number_of_words_is_no_sign() {
    // Sites count the scripts, the comments or the letters, and some languages have no spaces.
    for fields in ["\"wordCount\": 1200", "\"wordCount\": \"10658\""] {
        let fields = format!("\"isAccessibleForFree\": false, {fields}");
        assert_free(&declared(&fields, &long_text()));
    }
    let text = "港口在风暴后关闭了一个星期，现在又重新开放了。很多人来看船，城市说春天会修好墙。";
    let html = declared(
        "\"isAccessibleForFree\": false, \"wordCount\": 480",
        &format!("<p>{text}</p>").repeat(12),
    );
    assert_keeps(&html, text);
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
            "<h1>The harbour</h1><p>The harbour opens again on…</p><div class='subscribe'><p>{notice}</p></div>"
        );
        assert_paywalled(&short);
        let cut = format!(
            "<h1>The harbour</h1>{}<p>And then the mayor said that...</p><div><h3>{notice}</h3></div>",
            long_text()
        );
        assert_paywalled(&cut);
        // The text is whole.
        assert_free(&cut.replace("that...", "that."));
        // The notice is not for this place.
        let far = "<p>One more line.</p>".repeat(5);
        assert_free(&cut.replace("<div><h3>", &format!("{far}<div><h3>")));
        assert_free(&cut.replace("<div>", "<div hidden>"));
        let footer = format!("<footer>{far}<h3>{notice}</h3></footer>");
        assert_free(&cut.replace(&format!("<div><h3>{notice}</h3></div>"), &footer));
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
fn an_article_about_paywalls_is_not_paywalled() {
    let quote = "<blockquote><p>Subscribe to continue reading</p></blockquote>";
    let short = format!(
        "<h1>The harbour</h1><p>This is what the paper of the harbour says now:</p>{quote}<p>We will not do it, not this year and not the next one, whatever they write…</p>"
    );
    assert!(page(&short).unwrap().text.contains("We will not"));
    let long = format!(
        "<h1>The harbour</h1>{}{quote}{}<p>And that was that…</p>",
        long_text(),
        long_text()
    );
    assert_free(&long);
    // Long enough to be whole, whatever its last line says.
    let long = format!(
        "<h1>The harbour</h1>{}<p>And so on…</p><p>Subscribe to continue reading</p>",
        long_text().repeat(3)
    );
    assert_free(&long);
}

#[test]
fn only_a_part_that_is_hidden_can_be_missing() {
    // The page shows the part that it names, or the part is not longer than what it shows.
    let part = |attribute: &str, times| {
        format!(
            "{}<p>{STOPS}</p><div class='paywall' {attribute}>{}</div>",
            long_text(),
            long_text().repeat(times)
        )
    };
    assert_free(&locked(".paywall", &part("", 3)));
    // This one is all there is, and has more letters only because of the comments.
    let shown = format!("{}<p>{STOPS}</p>", long_text());
    let comments = format!("<div class='comments'>{}</div>", long_text().repeat(3));
    let body = format!("<div class='paywall'>{shown}{comments}</div>");
    assert_free(&locked(".paywall", &body));
    assert_free(&locked(".paywall", &part("hidden", 1)));
    assert_paywalled(&locked(".paywall", &part("hidden", 3)));
    // It is a named part, but the page says that the article is free.
    let free = locked(".paywall", &part("hidden", 3)).replacen(
        "\"isAccessibleForFree\": false",
        "\"isAccessibleForFree\": true",
        1,
    );
    assert_free(&free);
}

#[test]
fn a_named_part_must_be_locked_and_long() {
    // The page names the part, but says that it is free.
    let part = format!(
        "<p>{STOPS}</p><div class='paywall' hidden>{}</div>",
        long_text()
    );
    let free = locked(".paywall", &part).replace("\"False\"", "\"True\"");
    assert_keeps(&free, STOPS);
    // More than the note, but no more than a box that asks to subscribe.
    let part =
        format!("<p>{STOPS}</p><div class='paywall' hidden><p>{FIRST}</p><p>{MIDDLE}</p></div>");
    assert_keeps(&locked(".paywall", &part), STOPS);
}

#[test]
fn a_complete_note_with_a_hidden_box_of_offers_is_not_paywalled() {
    let offer =
        "<li>Read everything for one euro a month, stop when you want, on every screen.</li>";
    let chinese_offer = "<li>每月只需一元即可阅读全部内容，随时可以取消，支持所有设备。</li>";
    let chinese = "港口在风暴后关闭了一个星期，现在又重新开放了。";
    // This is not text that is missing.
    let code = "let offer = 1;".repeat(500);
    let script =
        format!("<script>{code}</script><noscript><p>{code}</p></noscript><button>{code}</button>");
    for (note, offer) in [(TEASER, offer), (chinese, chinese_offer), (chinese, offer)] {
        let offers = offer.repeat(20) + &script;
        let body = format!("<p>{note}</p><div class='paywall-locker' hidden>{offers}</div>");
        assert_keeps(&locked(".paywall-locker", &body), note);
    }
}

#[test]
fn a_long_locked_part_is_missing_also_after_a_whole_sentence() {
    let html = |hidden: usize, shown: usize| {
        let rest = "word ".repeat(hidden / 4);
        let shown = "<p>The harbour is open, and all ships are back.</p>".repeat(shown);
        let body = format!("<p>{TEASER}</p>{shown}<div class='paywall' hidden><p>{rest}</p></div>");
        locked(".paywall", &body)
    };
    assert_paywalled(&html(2_100, 0));
    assert_keeps(&html(1_900, 0), TEASER);
    // The page shows more than it hides.
    assert_keeps(&html(2_100, 80), TEASER);
    // It says that the article is free.
    let free = html(2_100, 0).replacen("Free\": false", "Free\": true", 1);
    assert_keeps(&free, TEASER);
}

#[test]
fn a_notice_is_a_whole_line_in_the_words_of_the_page() {
    let notice = "Subscribe to continue reading";
    let cut = |after: &str| {
        format!(
            "<h1>The harbour</h1>{}<p>And then it said…</p>{after}",
            long_text()
        )
    };
    assert_paywalled(&cut(&format!("<p>{notice}</p>")));
    assert_paywalled(&cut(&format!(
        "<p>{notice}</p><p>Already with us? Log in</p>"
    )));
    for after in [
        format!("<blockquote><p>{notice}</p></blockquote>"),
        format!("<p>“{notice}”</p>"),
        format!("<p>{notice} the water levels of the harbour.</p>"),
    ] {
        assert_free(&cut(&after));
    }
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
fn heavy_hostile_pages_about_access_do_not_take_long() {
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
        format!("<pre>a{}b</pre>", "\n".repeat(3_000_000)),
        locked(
            ".p",
            &format!(
                "<div hidden>{}{}{}</div>",
                "<div class='p'>".repeat(100),
                "word ".repeat(400_000),
                "</div>".repeat(100)
            ),
        ),
        format!(
            "<h1>x</h1>{text}{}<p>…</p>",
            "<p>Subscribe. </p>".repeat(20_000)
        ),
    ];
    assert_fast(&pages.into_iter().enumerate().collect::<Vec<_>>());
}
