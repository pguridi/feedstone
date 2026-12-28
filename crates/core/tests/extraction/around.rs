//! What stands around an article is left out, and real text that looks like it stays.

use crate::{FIRST, LAST, MIDDLE, article, assert_fast, long_text, page, paragraphs};

const NAME: &str = "Ana María Souza";
const TEASER: &str = "The harbour opens again on Monday, says the city.";
const NEWS: [&str; 3] = [
    "Storm damage in the harbour is worse than the city thought",
    "The new ferry will not arrive before the summer of next year",
    "Fishermen ask for help after the third storm of the winter",
];

/// The text of an article with something in the middle.
fn between(html: &str) -> String {
    let (start, end) = (paragraphs(&[FIRST, MIDDLE]), paragraphs(&[LAST, MIDDLE]));
    article(&format!("{start}{html}{end}")).text
}

/// A page that names its author, with `before` between the title and the text and `after` behind it.
fn signed(before: &str, after: &str) -> String {
    let html = format!(
        "<html><head><title>The harbour</title><meta name='author' content='{NAME}'></head><body>\
         <article><h1>The harbour</h1>{before}<div class='text'>{}</div>{after}</article></body></html>",
        long_text()
    );
    page(&html).unwrap().text
}

fn cards(of: std::ops::Range<usize>) -> String {
    let card = |n| format!("<div><a href='/news/{n}'><h3>{}</h3></a></div>", NEWS[n]);
    of.map(card).collect()
}

#[track_caller]
fn assert_text(text: &str, keeps: &[&str], drops: &[&str]) {
    for keep in [FIRST, MIDDLE, LAST].iter().chain(keeps) {
        assert!(text.contains(keep), "lost {keep:?} in:\n{text}");
    }
    for drop in drops {
        assert!(!text.contains(drop), "kept {drop:?} in:\n{text}");
    }
}

#[test]
fn a_heading_right_after_the_title_is_an_introduction() {
    let introduction = "The city closes the harbour for a week after the worst storm in years";
    for tag in ["h2", "h3"] {
        let html = format!("<header><{tag}>{introduction}</{tag}></header>");
        let text = signed(&html, "");
        assert_text(&text, &[introduction], &[]);
        assert!(text.starts_with(introduction), "{text}");
    }
    // A link to another story, and one that the page hides, are none.
    let linked = format!("<h2><a href='/x'>{introduction}</a></h2>");
    let hidden = format!("<h2 hidden>{introduction}</h2>");
    for html in [linked, hidden] {
        assert_text(&signed(&html, ""), &[], &[introduction]);
    }
}

#[test]
fn the_description_that_the_page_shows_above_the_title_is_an_introduction() {
    let introduction = "The city closes the harbour for a week after the worst storm in years.";
    let html = |description: &str| {
        format!(
            "<html><head><title>The harbour</title><meta name='description' content='{description}'>\
             </head><body><div class='kicker'><h3>{introduction}</h3></div><h1>The harbour</h1>\
             <div>{}</div></body></html>",
            long_text()
        )
    };
    let text = page(&html(introduction)).unwrap().text;
    assert_text(&text, &[introduction], &[]);
    let text = page(&html(
        "Something else that the page says about its own story",
    ))
    .unwrap()
    .text;
    assert_text(&text, &[], &[introduction]);
}

#[test]
fn a_note_about_the_author_is_left_out() {
    let note = "writes about ships, ports and the sea, and has lived in the harbour since 1998.";
    let boxed = format!(
        "<div class='x1'><div><h4>{NAME}</h4><p>{NAME} {note}</p><p>See all articles</p></div></div>"
    );
    let line = format!("<p><em>{NAME} {note}</em></p>");
    for html in [boxed, line] {
        assert_text(&signed("", &html), &[], &[note, "See all articles"]);
    }
    let above = format!("<div class='author-bio'><p>{NAME} {note}</p></div>");
    assert_text(&signed(&above, ""), &[], &[note]);
}

#[test]
fn an_author_named_in_scripts_is_still_an_author() {
    let script = format!(
        "<script>var post = {{author: '{NAME}', site: 'The paper of the harbour'}}</script>"
    );
    let note = format!("<div><p>{NAME} writes about the sea.</p></div>");
    assert_text(
        &signed(&script.repeat(9), &note),
        &[],
        &["writes about the sea"],
    );
}

#[test]
fn sentences_about_or_by_the_author_stay() {
    // An introduction may name the author.
    let introduction =
        format!("<div><p>{NAME} spent a week with the people of the harbour.</p></div>");
    let text = signed(&introduction, "");
    assert_text(&text, &["spent a week with the people"], &[]);

    // In an interview or a transcript, the name says who speaks.
    let said = "I did not think that we would open again so soon, but here we are.";
    let speech = format!("<div><p>{NAME}: {said}</p></div>");
    assert_text(&signed("", &speech), &[said], &[]);

    // A company can be its own author, and its articles are about it.
    let company = |n: usize| {
        format!(
            "<p>{NAME} is pleased to announce version 4.{n}.0, the first of the stable 4.{n}.x.</p>"
        )
    };
    let text = signed(
        &company(1),
        &format!("{}{}{}", company(2), company(3), company(4)),
    );
    assert_text(&text, &["version 4.1.0", "version 4.4.0"], &[]);

    // The note of somebody else is not about the author.
    let other = "Thanks to Bo Berg, who read a draft of this story and found two mistakes in it.";
    assert_text(&signed("", &format!("<p>{other}</p>")), &[other], &[]);
}

#[test]
fn boxes_of_links_to_other_articles_are_left_out() {
    let several = format!("<div><h3>Recommended</h3>{}</div>", cards(0..3));
    let one = format!("<div><p>More on this</p>{}</div>", cards(0..1));
    for html in [several, one] {
        let drops = [NEWS[0], "Recommended", "More on this"];
        assert_text(&between(&html), &[], &drops);
        assert_text(&signed("", &html), &[], &drops);
    }
}

#[test]
fn links_that_the_author_wrote_stay() {
    // The library itself drops a `div` with this many links, so these are sections.
    // A list in the text, links with something to say about each, and links to other sites.
    let list = format!(
        "<p>We wrote about this before:</p><ul><li><a href='/news/1'>{}</a></li><li><a href='/news/2'>{}</a></li></ul>",
        NEWS[0], NEWS[1]
    );
    let told = format!(
        "<section><p><a href='/news/1'>{}</a>, which we said in May, before anybody at the city \
         wanted to talk about the storms or about the money for a new wall.</p></section>",
        NEWS[0]
    );
    let other = format!(
        "<section><p>The sources of this story are these two documents, which the city published:</p><p><a href='https://other.example/1'>{}</a></p></section>",
        NEWS[0]
    );
    for html in [list, told, other] {
        assert_text(&between(&html), &[NEWS[0]], &[]);
    }
}

#[test]
fn a_line_that_only_leads_to_another_article_is_left_out() {
    let link = |before: &str, linked: &str| {
        format!("<p>{before}<a href='/news/1'>{linked}{}</a></p>", NEWS[0])
    };
    for html in [
        link("In the paper | ", ""),
        link("<strong>Leia também:</strong> ", ""),
        link("", "Leia também: "),
    ] {
        assert_text(&between(&html), &[], &[NEWS[0]]);
    }
    let elsewhere = format!(
        "<p>The report: <a href='https://city.example/r'>{}</a></p>",
        NEWS[0]
    );
    let sentence = format!(
        "<p>We said it then: <a href='/news/1'>{}</a>, and nobody listened.</p>",
        NEWS[0]
    );
    for html in [elsewhere, sentence] {
        assert_text(&between(&html), &[NEWS[0]], &[]);
    }
}

#[test]
fn a_table_of_contents_is_left_out_but_notes_stay() {
    let contents = "<div><p>Contents</p><ul><li><a href='#a'>How it began</a></li>\
                    <li><a href='#b'>What it cost</a></li><li><a href='#c'>Who pays for it</a></li></ul></div>";
    let sections = format!(
        "{contents}<h2 id='a'>How it began</h2>{}<h2 id='b'>What it cost</h2>{}",
        paragraphs(&[FIRST, MIDDLE]),
        paragraphs(&[LAST])
    );
    let text = article(&sections).text;
    assert_text(&text, &["How it began"], &["Contents", "Who pays for it"]);
    assert_eq!(text.matches("What it cost").count(), 1, "{text}");

    let folded = sections.replace("<ul>", "<ul style='display:none'>");
    assert_text(&article(&folded).text, &["How it began"], &["Contents"]);

    let note = "The city never published the number, so this is what two of its workers said.";
    let notes = format!(
        "<ol><li>{note} <a href='#r1'>↩</a></li><li>In May. <a href='#r2'>↩</a></li>\
                         <li>In June. <a href='#r3'>↩</a></li></ol>"
    );
    let text = article(&(long_text() + &notes)).text;
    assert_text(&text, &[note, "In June."], &[]);
}

#[test]
fn a_box_that_asks_for_an_address_is_left_out() {
    let ask = "Get the best stories of the harbour every morning.";
    let html = format!(
        "<div><h4>Do not miss anything</h4><p>{ask}</p><form><input type='email'><button>Go</button></form></div>"
    );
    assert_text(&between(&html), &[], &[ask, "Do not miss"]);
}

#[test]
fn an_article_inside_a_form_stays() {
    // Old systems put the whole page in one, with a field somewhere.
    let html = format!(
        "<html><body><form><input type='email'><h1>The harbour</h1><div>{}</div></form></body></html>",
        long_text()
    );
    assert_text(&page(&html).unwrap().text, &[], &[]);
}

#[test]
fn small_boxes_named_as_no_part_of_the_article_are_left_out() {
    let words = "Support what we do with a small amount each month.";
    for name in [
        "post-cta",
        "eco-promo-box",
        "newsletterSignup",
        "share_tools",
        "modal",
    ] {
        let html = format!("<div class='{name}'><p>{words}</p><button>Give</button></div>");
        assert_text(&between(&html), &[], &[words]);
    }
    // Only whole words count, and never the box that holds the article or somebody's words.
    let quote = format!("<div class='cta-quote'><blockquote><p>{words}</p></blockquote></div>");
    for html in [format!("<div class='modality'><p>{words}</p></div>"), quote] {
        assert_text(&between(&html), &[words], &[]);
    }
    // Real text with such a name, and nothing to press.
    let told = format!("<section class='related-context'><p>{MIDDLE}</p></section>");
    assert_text(&between(&told), &[], &[]);
    let whole = format!("<div class='related modal'>{}</div>", long_text());
    assert_text(&article(&whole).text, &[], &[]);
}

#[test]
fn an_introduction_in_a_box_with_such_a_name_stays() {
    let introduction = "The harbour was closed for a week, and opens with two new ships.";
    let html = format!(
        "<body><p>{}</p><h1>The harbour</h1><div class='newsletter-page-intro'><div>{introduction}</div></div>\
         <div class='text'>{}</div></body>",
        NEWS[0],
        long_text()
    );
    assert_text(&page(&html).unwrap().text, &[introduction], &[]);
}

#[test]
fn a_short_article_is_not_taken_for_a_box() {
    let html = "<div class='promo'><p>The harbour opens again on Monday, says the city.</p></div>";
    assert!(article(html).text.contains("opens again on Monday"));
}

#[test]
fn a_repeated_title_and_lines_of_dates_are_left_out_above_the_text() {
    let html = format!(
        "<h2>The harbour of the old city opens again</h2><p>27/12/2026 - 22:59</p>\
         <p>The year 2026 was hard.</p>{}<p>10/12/2026: 100 ships.</p>{}",
        paragraphs(&[FIRST, MIDDLE]),
        paragraphs(&[LAST])
    );
    let html = format!(
        "<html><head><title>The harbour of the old city opens again</title>\
         <meta property='og:title' content='The harbour of the old city opens again'></head>\
         <body><article>{html}</article></body></html>"
    );
    let text = page(&html).unwrap().text;
    assert_text(
        &text,
        &["The year 2026 was hard.", "10/12/2026: 100 ships."],
        &["22:59", "opens again\n"],
    );
}

#[test]
fn nothing_follows_the_last_heading_so_it_is_left_out() {
    let text = signed("", "<div><h3>Comments</h3></div>");
    assert_text(&text, &[], &["Comments"]);
}

#[test]
fn cards_after_the_text_are_left_out() {
    // The link is empty and covers the card, so the text is in no link.
    let card = |n: usize| {
        format!(
            "<div class='card kind-{n}'><a href='/news/{n}'></a><h3>{}</h3><p>Bo Berg and Carla Díaz, 9 min</p></div>",
            NEWS[n]
        )
    };
    let cards = format!(
        "<div><h2>Recent posts</h2>{}{}{}</div>",
        card(0),
        card(1),
        card(2)
    );
    assert_text(
        &article(&(long_text() + &cards)).text,
        &[],
        &[NEWS[0], NEWS[2], "9 min"],
    );
    // At the start, they are what the article is about.
    let text = article(&(cards + &long_text())).text;
    assert_text(&text, &[NEWS[0], NEWS[2]], &[]);
}

#[test]
fn tags_and_a_line_that_announces_nothing_are_left_out() {
    let tags = "<div><p>Tags:</p><a rel='tag' href='/t/1'>Storms</a>, <a rel='tag' href='/t/2'>Ferries</a></div>";
    assert_text(
        &article(&(long_text() + tags)).text,
        &[],
        &["Storms", "Tags"],
    );
    let text = article(&(long_text() + "<p>Leia também:</p>")).text;
    assert_text(&text, &[], &["Leia"]);
}

#[test]
fn a_last_line_with_an_address_to_write_to_stays() {
    let ask = "<p>Send your photos of the storm to <a href='mailto:a@b.example'>the city</a>.</p>";
    let text = article(&(long_text() + ask)).text;
    assert_text(&text, &["Send your photos of the storm to the city."], &[]);
}

#[test]
fn a_summary_that_repeats_a_paragraph_at_the_end_is_left_out() {
    let text = article(&paragraphs(&[FIRST, MIDDLE, LAST, FIRST])).text;
    assert_text(&text, &[], &[]);
    assert_eq!(text.matches(FIRST).count(), 1, "{text}");
}

#[test]
fn hidden_text_does_not_make_the_article_look_long() {
    let html = format!(
        "<div class='promo'><p>{TEASER} <a href='/more'>More</a></p></div><div hidden>{}</div>",
        long_text().repeat(3)
    );
    let found = page(&format!("<h1>The harbour</h1>{html}")).unwrap();
    assert!(found.text.contains(TEASER), "{}", found.text);
}

#[test]
fn hostile_pages_do_not_take_long() {
    let deep = 200;
    let many = 20_000;
    let pages = [
        // Boxes in boxes, each named like the author or with links.
        format!(
            "{}{}{}",
            format!("<div class='author'>{NAME} ").repeat(deep),
            long_text(),
            "</div>".repeat(deep)
        ),
        format!("<div>{NAME}</div>").repeat(many) + &long_text(),
        long_text() + &format!("<div>{NAME} <b></b></div>").repeat(many),
        long_text() + &"<div>a<a href='/b'>c</a></div>".repeat(many),
        long_text() + &format!("<p>x: <a href='/b'>{}</a></p>", NEWS[0]).repeat(many),
        long_text() + "<div>" + &"<b></b>".repeat(100_000) + "</div>",
        format!(
            "<div class='{}'>x</div>{}",
            "a-".repeat(1_000_000),
            long_text()
        ),
        // Boxes in boxes around one long text with few letters.
        long_text()
            + &"<div class='author'>".repeat(deep)
            + &"- ".repeat(100_000)
            + &"</div>".repeat(deep),
        long_text()
            + &format!(
                "<p>{}:</p><div><form><input type='email'>a</form></div>",
                "- ".repeat(1_000_000)
            ),
        long_text() + &format!("<a href='/{}'>x</a>", "a".repeat(200)).repeat(many),
        // Many paragraphs, and then the last of them again and again.
        long_text()
            + &(0..5_000)
                .map(|n| format!("<p>{n} {LAST}</p>"))
                .collect::<String>()
            + &format!("<p>4999 {LAST}</p><h2>x</h2>").repeat(5_000),
    ];
    let names: String = (0..5)
        .map(|n| format!("<meta name='author' content='Bo {n}'>"))
        .collect();
    let pages = pages.iter().map(|body| {
        format!("<html><head><meta name='author' content='{NAME}'>{names}</head><body><h1>T</h1>{body}</body></html>")
    });
    assert_fast(&pages.enumerate().collect::<Vec<_>>());
}
