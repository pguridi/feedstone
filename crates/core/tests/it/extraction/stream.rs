//! Pages that React sends in parts. Each part comes hidden, and a script of a few words puts it into
//! its place. Without that, the foot of the page was taken for the article.

use feedstone_core::extract::ExtractError;

use super::{FIRST, LAST, MIDDLE, assert_fast, page, paragraphs};

/// A page whose article is still `inside`, with `after` at its end.
fn streamed(inside: &str, after: &str) -> String {
    format!(
        "<html><head><title>The harbour</title></head><body>\
         <main><h1>The harbour</h1><div id='text'>{inside}</div></main>\
         <footer><div><p>The magazine about harbours is the reference for everybody who wants to \
         know more about harbours, boats and the sea, and appears under a licence.</p>\
         <p>All rights reserved, harbour magazine, by the harbour company.</p></div></footer>\
         {after}</body></html>"
    )
}

/// The place of a part, with what the page shows until it comes.
fn place(id: &str) -> String {
    format!("<!--$?--><template id=\"{id}\"></template><p>Loading the text</p><!--/$-->")
}

fn part(id: &str, html: &str) -> String {
    format!("<div hidden id=\"{id}\">{html}</div>")
}

fn call(words: &str) -> String {
    format!("<script>$RC=function(a,b){{}};{words}</script>")
}

/// The words that put the part `S:n` into the place `B:n`.
fn call_of(n: usize) -> String {
    format!("$RC(\"B:{n}\",\"S:{n}\");")
}

fn whole_text() -> String {
    paragraphs(&[FIRST, MIDDLE, LAST])
}

/// Checks that a page gives its three paragraphs and nothing else.
fn assert_whole(html: &str) {
    let found = page(html).unwrap().text;
    let lines: Vec<_> = found.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(lines, [FIRST, MIDDLE, LAST], "{html}");
}

#[test]
fn a_part_that_comes_later_is_the_article() {
    for name in ["$RC(\"B:0\",\"S:0\")", "$RR(\"B:0\",\"S:0\",[[\"a.css\"]])"] {
        let end = part("S:0", &whole_text()) + &call(name);
        assert_whole(&streamed(&place("B:0"), &end));
    }
}

#[test]
fn a_script_counts_with_each_type_that_a_browser_runs() {
    for kind in ["", "text/javascript", "Text/JavaScript", "module"] {
        let script = format!("<script type='{kind}'>$RC(\"B:0\",\"S:0\")</script>");
        assert_whole(&streamed(
            &place("B:0"),
            &(part("S:0", &whole_text()) + &script),
        ));
    }
}

/// Another place may stand in the text for the meantime, with marks of its own.
#[test]
fn the_text_for_the_meantime_goes_up_to_its_own_end() {
    let inside = "<!--$?--><template id=\"B:0\"></template><!--$--><p>Loading the title</p>\
        <!--/$--><p>Loading the text</p><!--/$-->";
    let end = part("S:0", &whole_text()) + &call("$RC(\"B:0\",\"S:0\")");
    assert_whole(&streamed(inside, &end));
}

#[test]
fn the_first_element_with_an_id_counts() {
    let other = "<p>These words are in the second part with the same name.</p>";
    let inside = place("B:0") + "<template id=\"B:0\"></template>";
    let end = part("S:0", &whole_text()) + &part("S:0", other) + &call("$RC(\"B:0\",\"S:0\")");
    assert_whole(&streamed(&inside, &end));
}

/// Text that the page shows is no place, and no part of itself.
#[test]
fn a_call_takes_no_text_away() {
    let hidden = part("S:0", "<p>These words are hidden from everybody.</p>");
    let no_template = format!("<div id=\"B:0\">{}</div>", whole_text());
    assert_whole(&streamed(
        &no_template,
        &(hidden + &call("$RC(\"B:0\",\"S:0\")")),
    ));
    // The part is the box around the text, and its place is deep inside.
    let inside = whole_text() + "<div><div><template id=\"B:0\"></template></div></div>";
    assert_whole(&streamed(&inside, &call("$RS(\"text\",\"B:0\")")));
}

#[test]
fn parts_in_parts_keep_their_order() {
    let outer = format!(
        "<p>{FIRST}</p><template id=\"P:1\"></template>{}",
        place("B:1")
    );
    let end = [
        part("S:0", &outer),
        part("S:1", &format!("<p>{MIDDLE}</p>")),
        call("$RS(\"S:1\",\"P:1\");$RC(\"B:0\",\"S:0\")"),
        part("S:2", &format!("<p>{LAST}</p>")),
        call("$RC(\"B:1\",\"S:2\")"),
    ];
    assert_whole(&streamed(&place("B:0"), &end.concat()));
}

/// What the page never shows stays hidden, whatever its name.
#[test]
fn only_what_a_script_puts_into_its_place_is_shown() {
    let hidden = "<p>These words are hidden from everybody who reads the page.</p>";
    let body = whole_text() + &place("B:0");
    for end in [
        String::new(),
        call("$RC(\"B:0\",\"S:1\")"),
        call("$RC(\"B:1\",\"S:0\")"),
        call("$RC(\"B:0\""),
        "<script type='application/json'>$RC(\"B:0\",\"S:0\")</script>".into(),
        "<script type='1a2b-text/javascript'>$RC(\"B:0\",\"S:0\")</script>".into(),
        "<script src='/a.js'>$RC(\"B:0\",\"S:0\")</script>".into(),
        "<pre><code>$RC(\"B:0\",\"S:0\")</code></pre>".into(),
    ] {
        let found = page(&streamed(&body, &(part("S:0", hidden) + &end))).unwrap();
        assert!(found.text.contains(LAST), "{end}");
        assert!(!found.text.contains("These words"), "{end}");
    }
    // A part has a hidden part of its own.
    let inside = whole_text() + &format!("<div hidden>{hidden}</div>");
    let end = part("S:0", &inside) + &call("$RC(\"B:0\",\"S:0\")");
    let found = page(&streamed(&place("B:0"), &end)).unwrap();
    assert!(found.text.contains(LAST), "{}", found.text);
    assert!(!found.text.contains("These words"), "{}", found.text);
}

#[test]
fn text_beside_the_place_of_a_part_stays() {
    // The mark for the end is missing, so nothing says where the text for the meantime ends.
    let inside = format!("<!--$?--><template id=\"B:0\"></template>{}", whole_text());
    let end = part("S:0", "<p>One more line of the article comes later.</p>");
    let end = end + &call("$RC(\"B:0\",\"S:0\")");
    let found = page(&streamed(&inside, &end)).unwrap().text;
    for text in [FIRST, MIDDLE, LAST] {
        assert!(found.contains(text), "{found}");
    }
}

#[test]
fn a_locked_part_that_comes_later_is_still_locked() {
    let data = "<script type='application/ld+json'>{\"@type\":\"NewsArticle\",\
        \"isAccessibleForFree\":false,\"hasPart\":{\"isAccessibleForFree\":false,\
        \"cssSelector\":\".locked\"}}</script>";
    let locked = whole_text().repeat(8);
    let inside = format!("<p>{FIRST}</p><div class='locked' hidden>{locked}</div>");
    let end = part("S:0", &inside) + &call("$RC(\"B:0\",\"S:0\")") + data;
    let found = page(&streamed(&place("B:0"), &end));
    assert_eq!(found, Err(ExtractError::Paywalled));
}

#[test]
fn parts_inside_themselves_change_nothing() {
    let body = whole_text();
    for end in [
        part("S:0", &place("B:0")) + &call("$RC(\"B:0\",\"S:0\")"),
        part("S:0", &place("B:1"))
            + &part("S:1", &place("B:0"))
            + &call("$RC(\"B:0\",\"S:0\");$RC(\"B:1\",\"S:1\")"),
        call("$RC(\"text\",\"text\");$RS(\"text\",\"text\")"),
        call("$RC(\"\",\"\")"),
    ] {
        let found = page(&streamed(&body, &end)).unwrap();
        assert!(found.text.contains(LAST), "{end}: {}", found.text);
    }
}

/// Each part is shallow, and together they are deeper than any page may be.
#[test]
fn parts_that_make_a_page_too_deep_are_refused() {
    let deep = |n: usize| {
        let (open, close) = ("<div>".repeat(100), "</div>".repeat(100));
        part(
            &format!("S:{n}"),
            &(open + &place(&format!("B:{}", n + 1)) + &close),
        )
    };
    let parts: String = (0..50).map(deep).collect();
    let up: String = (0..50).map(call_of).collect();
    let down: String = (0..50).rev().map(call_of).collect();
    for calls in [up, down] {
        let html = streamed(
            &(whole_text() + &place("B:0")),
            &(parts.clone() + &call(&calls)),
        );
        assert_eq!(page(&html), Err(ExtractError::TooDeep));
    }
}

#[test]
fn only_the_first_thousand_parts_are_moved() {
    let line = |n| format!("<p>The boat with the number {n} is back in the harbour.</p>");
    let all = 1..=1_001;
    let places: String = all.clone().map(|n| place(&format!("B:{n}"))).collect();
    let parts: String = all
        .clone()
        .map(|n| part(&format!("S:{n}"), &line(n)))
        .collect();
    let calls: String = all.map(call_of).collect();
    let html = streamed(&(whole_text() + &places), &(parts + &call(&calls)));
    let found = page(&html).unwrap().text;
    assert!(found.contains("number 1000 is"), "{found}");
    assert!(!found.contains("number 1001 is"), "{found}");
}

/// The last part goes onto the page, after its lines went through all others.
#[test]
fn the_same_nodes_are_not_moved_without_end() {
    let lines = "<p>This boat is back in the harbour.</p>".repeat(1_000);
    for (times, is_shown) in [(100, true), (400, false)] {
        let parts: String = (1..times)
            .map(|n| part(&format!("S:{n}"), &place(&format!("B:{}", n - 1))))
            .collect();
        let calls: String = (0..times).map(call_of).collect();
        let end = part("S:0", &lines) + &parts + &call(&calls);
        let inside = whole_text() + &place(&format!("B:{}", times - 1));
        let found = page(&streamed(&inside, &end)).unwrap().text;
        assert_eq!(found.contains("This boat"), is_shown, "{times}");
    }
}

#[test]
fn hostile_parts_do_not_take_long() {
    let text = whole_text();
    let many = 20_000;
    let place = |n| format!("<!--$?--><template id=\"{n}\"></template>");
    let places: String = (0..many).map(place).collect();
    let parts: String = (0..many).map(|n| part(&format!("S{n}"), "a")).collect();
    let calls: String = (0..many)
        .map(|n| format!("$RC(\"{n}\",\"S{n}\");"))
        .collect();
    let same = "$RC(\"0\",\"S0\");".repeat(200_000);
    let open = "$RC(\"".repeat(500_000);
    // Each part goes into the next one, with all that came into it before.
    let long = "<br>a".repeat(100_000);
    let chain: String = (1..1_000)
        .map(|n| part(&format!("S{n}"), &place(n - 1)))
        .collect();
    let chain = part("S0", &long) + &chain + &call(&calls);
    assert_fast(&[
        (
            "many parts",
            streamed(&(text.clone() + &places), &(parts + &call(&calls))),
        ),
        (
            "no end",
            streamed(
                &(text.clone() + &place(0) + &"<i></i>".repeat(60_000)),
                &call(&same),
            ),
        ),
        (
            "the same call",
            streamed(
                &(text.clone() + &place(0)),
                &(part("S0", "a") + &call(&same)),
            ),
        ),
        ("the same nodes", streamed(&text, &chain)),
        ("open calls", streamed(&text, &call(&open))),
    ]);
}
