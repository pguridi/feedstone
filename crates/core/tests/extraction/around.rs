//! What stands around an article is left out, and real text that looks like it stays.

use feedstone_core::extract::choose::Mode;

use crate::{
    FIRST, LAST, MIDDLE, article, article_page, assert_fast, long_text, page, page_in, paragraphs,
};

const NAME: &str = "Ana María Souza";
const TEASER: &str = "The harbour opens again on Monday, says the city.";
const NEWS: [&str; 3] = [
    "Storm damage in the harbour is worse than the city thought",
    "The new ferry will not arrive before the summer of next year",
    "Fishermen ask for help after the third storm of the winter",
];

/// The text of an article with something in the middle.
fn between(html: &str) -> String {
    page(&between_page(html)).unwrap().text
}

fn between_page(html: &str) -> String {
    let (start, end) = (paragraphs(&[FIRST, MIDDLE]), paragraphs(&[LAST, MIDDLE]));
    article_page(&format!("{start}{html}{end}"))
}

/// A page that names its author, with `before` between the title and the text and `after` behind it.
fn signed(before: &str, after: &str) -> String {
    page(&signed_page(before, after)).unwrap().text
}

fn signed_page(before: &str, after: &str) -> String {
    format!(
        "<html><head><title>The harbour</title><meta name='author' content='{NAME}'></head><body>\
         <article><h1>The harbour</h1>{before}<div class='text'>{}</div>{after}</article></body></html>",
        long_text()
    )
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

/// Asserts that our rules keep what `dom_smoothie` found. Without the first half, a test would not
/// notice that the library itself had dropped the text.
#[track_caller]
pub(super) fn assert_stays(page: &str, keeps: &[&str]) {
    for mode in [Mode::SmoothieOnly, Mode::Both] {
        let text = page_in(page, mode).unwrap().text;
        for keep in keeps {
            assert!(text.contains(keep), "{mode:?} lost {keep:?} in:\n{text}");
        }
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
        "<div class='post-author'><div><h4>{NAME}</h4><p>{NAME} {note}</p><p>See all articles</p></div></div>"
    );
    let line = format!("<p class='author_bio'><em>{NAME} {note}</em></p>");
    for html in [boxed, line] {
        assert_text(&signed("", &html), &[], &[note, "See all articles"]);
    }
}

#[test]
fn an_author_named_in_scripts_is_still_an_author() {
    let script = format!(
        "<script>var post = {{author: '{NAME}', site: 'The paper of the harbour'}}</script>"
    );
    let note = format!("<div class='bio'><p>{NAME} writes about the sea.</p></div>");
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
    assert_stays(&signed_page("", &speech), &[said]);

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

    // The name alone: who asks, who reviews, and somebody of the text with the same name.
    let ask = "What did you think when the wall broke, and the water was in the streets?";
    let review =
        "I wore this one for a month on the pier, and it kept the rain out until the last day.";
    let person =
        "was born in the harbour in 1921, and never left it, not even in the year of the storm.";
    for (said, html) in [
        (ask, format!("<p><strong>{NAME}</strong> — {ask}</p>")),
        (
            review,
            format!("<section class='review'><h4>{NAME}</h4><p>{review}</p></section>"),
        ),
        (person, format!("<p>{NAME} {person}</p>")),
    ] {
        // Near the start and near the end, before and after a paragraph.
        for place in [FIRST, LAST] {
            let near = paragraphs(&[place]);
            let page = signed_page("", "");
            assert_stays(&page.replace(&near, &(near.clone() + &html)), &[said]);
            assert_stays(&page.replace(&near, &(html.clone() + &near)), &[said]);
        }
    }
    // Beside the name of the author, above the text, the page may show the introduction.
    let intro =
        "The city closes the harbour for a week, and nobody knows what to do with the fish.";
    let top =
        format!("<div class='author-line'><div>By {NAME}, 27 December</div><p>{intro}</p></div>");
    assert_text(&signed(&top, ""), &[intro], &[]);

    // The note of somebody else is not about the author.
    let other = "Thanks to Bo Berg, who read a draft of this story and found two mistakes in it.";
    assert_stays(&signed_page("", &format!("<p>{other}</p>")), &[other]);
}

#[test]
fn boxes_of_links_to_other_articles_are_left_out() {
    let several = format!("<div><h3>Recommended</h3>{}</div>", cards(0..3));
    let one = format!(
        "<div class='related'><p>More on this</p>{}</div>",
        cards(0..1)
    );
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
        assert_stays(&between_page(&html), &[NEWS[0]]);
    }
}

#[test]
fn a_line_that_only_leads_to_another_article_is_left_out() {
    let link = |before: &str, linked: &str| {
        format!("<p>{before}<a href='/news/1'>{linked}{}</a></p>", NEWS[0])
    };
    for html in [
        link("Read also: ", ""),
        link("<strong>Leia também:</strong> ", ""),
        link("", "Lee también: "),
    ] {
        assert_text(&between(&html), &[], &[NEWS[0]]);
    }
    let elsewhere = format!(
        "<p>Read also: <a href='https://city.example/r'>{}</a></p>",
        NEWS[0]
    );
    let sentence = format!(
        "<p>Read also: <a href='/news/1'>{}</a>, which nobody did.</p>",
        NEWS[0]
    );
    // The words before the link are the author's own.
    for html in [
        elsewhere,
        sentence,
        link("Correction: ", ""),
        link("January: ", ""),
        link("The report: ", ""),
    ] {
        assert_stays(&between_page(&html), &[NEWS[0]]);
    }
    let entry = "<ul><li><p>Include Falcon and Hug in: <a href='/news/2'>Alternatives, Inspiration and Comparisons</a>.</p></li></ul>";
    assert_stays(&between_page(entry), &["Inspiration and Comparisons"]);
}

/// An article with `contents` above three sections, each with a paragraph.
fn sections(contents: &str) -> String {
    format!(
        "{contents}<h2 id='a'>1. How it began</h2>{}<h2 id='b'>What it cost</h2>{}<h2 id='c'>Who pays for it</h2>{}",
        paragraphs(&[FIRST, MIDDLE]),
        paragraphs(&[LAST]),
        paragraphs(&[MIDDLE])
    )
}

fn contents_with(more: &str) -> String {
    format!(
        "<div><p>Contents</p><ul><li><a href='#a'>How it began</a></li>\
         <li><a href='#b'>What it cost</a></li><li><a href='#c'>Who pays for it</a></li>{more}</ul></div>"
    )
}

#[test]
fn a_table_of_contents_is_left_out_but_notes_stay() {
    let whole = sections(&contents_with(""));
    let text = article(&whole).text;
    assert_text(&text, &["How it began"], &["Contents"]);
    assert_eq!(text.matches("What it cost").count(), 1, "{text}");

    let folded = whole.replace("<ul>", "<ul style='display:none'>");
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
fn an_index_with_words_that_are_in_no_heading_stays() {
    // Links to places on the page that say something else than the headings.
    let glossary = "<ul><li><a href='#a'>Alignment of ships</a></li><li><a href='#b'>Buoys and beacons</a></li>\
                    <li><a href='#c'>Currents near the pier</a></li></ul>";
    let text = article(&sections(glossary)).text;
    assert_text(
        &text,
        &["Alignment of ships", "Currents near the pier"],
        &[],
    );
    // A line between the links that is nowhere else.
    let told = contents_with("<li>The second part was written a year after the first one.</li>");
    let text = article(&sections(&told)).text;
    assert_text(&text, &["written a year after the first one"], &[]);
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
fn an_introduction_beside_a_form_stays() {
    let introduction = "The harbour was closed for a week, and opens with two new ships.";
    let form = format!(
        "<div><p>{introduction}</p><form><input type='email'><button>Go</button></form></div>"
    );
    assert_text(&article(&(form + &long_text())).text, &[introduction], &[]);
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
        "post-donate",
        "eco-promo-box",
        "newsletterSignup",
        "share_tools",
        "modal",
    ] {
        let html = format!("<div class='{name}'><p>{words}</p><button>Give</button></div>");
        assert_text(&between(&html), &[], &[words]);
    }
    // The same in an ID may come from the words of a heading.
    for name in ["donate", "newsletter-signup", "upsell"] {
        let html = format!("<section id='{name}'><p>{words}</p><button>Give</button></section>");
        assert_stays(&between_page(&html), &[words]);
    }
    // Only whole words count, and never the box that holds the article or somebody's words.
    let quote = format!(
        "<div class='upsell-quote'><blockquote><p>{words}</p></blockquote><button>Give</button></div>"
    );
    let other = format!("<div class='modality'><p>{words}</p><button>Give</button></div>");
    for html in [other, quote] {
        assert_stays(&between_page(&html), &[words]);
    }
    let whole = format!(
        "<div class='related modal'>{}<button>Give</button></div>",
        long_text()
    );
    assert_text(&article(&whole).text, &[], &[]);
}

#[test]
fn real_text_in_a_box_with_such_a_name_stays() {
    // Nothing to press: a part of a recipe about where the calories come from.
    let shares = "<section class='rn-share'><h3>Where the calories come from</h3><p>Protein 10 %, 10.1 g</p></section>";
    assert_stays(
        &between_page(shares),
        &["Where the calories", "Protein 10 %"],
    );
    let context = "Ten years ago the same wall broke, and then the city also waited until spring.";
    let html = format!("<section class='republish-context'><p>{context}</p></section>");
    assert_stays(&between_page(&html), &[context]);
    // A link is less than a button, because sentences have links too.
    let linked = format!(
        "<section class='republish-context'><p>{context} <a href='https://city.example/r'>The city</a> knew.</p></section>"
    );
    assert_stays(&between_page(&linked), &[context]);
    // Too long for such a box, also with a button.
    let long = format!(
        "<section class='upsell'><p>{context} {context} {context} {context} {context}</p><button>Give</button></section>"
    );
    assert_stays(&between_page(&long), &[context]);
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

/// A page with the title "The harbour of the old city opens again" and a date in its data.
fn titled(html: &str) -> String {
    page(&titled_page(html)).unwrap().text
}

fn titled_page(html: &str) -> String {
    format!(
        "<html><head><title>The harbour of the old city opens again</title>\
         <meta property='og:title' content='The harbour of the old city opens again'>\
         <meta property='article:published_time' content='2026-12-27T22:59:00Z'></head>\
         <body><article>{html}</article></body></html>"
    )
}

#[test]
fn a_repeated_title_and_a_line_with_the_date_are_left_out_above_the_text() {
    let html = format!(
        "<h2>The harbour of the old city opens again</h2><p>27/12/2026 - 22:59</p>\
         <p>The year 2026 was hard.</p>{}<p>10/12/2026: 100 ships.</p>{}",
        paragraphs(&[FIRST, MIDDLE]),
        paragraphs(&[LAST])
    );
    assert_text(
        &titled(&html),
        &["The year 2026 was hard.", "10/12/2026: 100 ships."],
        &["22:59", "opens again\n"],
    );
}

#[test]
fn a_date_that_only_the_text_says_stays() {
    // A day off, because of the time zone.
    let html = titled_page(&format!("<p>December 28, 2026</p>{}", long_text()));
    assert_text(&page(&html).unwrap().text, &[], &["December 28"]);
    assert_stays(
        &html.replace("published_time", "other"),
        &["December 28, 2026"],
    );
    // What the article is about has another date than the article.
    let html = html.replace("December 28, 2026", "Released 12 May 2019");
    assert_stays(&html, &["Released 12 May 2019"]);
}

#[test]
fn numbers_and_years_in_the_text_stay() {
    for line in [
        "In 2019: 14,500 boats; in 2020: 12,300; in 2021: 9,800.",
        "6、GalaSphere 2027",
        "该网站收集了1986年到2026年的公益影像，目前共有176部，中国56部、世界120部。",
        "1998, 2004, 2012, 2019",
        "Final del juego, 1956",
        "It was 27 December 2026, and the harbour was still closed.",
    ] {
        let html = format!("<p>{line}</p>{}", long_text());
        assert_text(&titled(&html), &[line], &[]);
        let html = format!("{}<p>{line}</p>{}", paragraphs(&[FIRST]), long_text());
        assert_text(&titled(&html), &[line], &[]);
        assert_text(
            &titled(&format!("{}<p>{line}</p>", long_text())),
            &[line],
            &[],
        );
    }
}

#[test]
fn dates_that_say_when_each_entry_is_from_stay() {
    let entry = |date: &str, text: &str| {
        format!("<p>{date}</p><h2>Version {}</h2><p>{text}</p>", date.len())
    };
    let log = entry("Released 2026-02-18", FIRST)
        + &entry("Released 2025-08-19", MIDDLE)
        + &entry("Released 2025-05-13", LAST);
    let text = titled(&log);
    assert_text(&text, &["2026-02-18", "2025-08-19", "2025-05-13"], &[]);
    // Two short entries, which are both above the long text.
    let links = format!(
        "<p>December 27, 2026</p><p>Shellvetica, a font for the shell.</p>\
         <p>December 23, 2026</p><p>Hidden videos in one video.</p>{}",
        long_text()
    );
    assert_text(&titled(&links), &["December 23, 2026"], &[]);
}

#[test]
fn a_short_text_keeps_its_first_lines() {
    // A poem has no long paragraph, so nothing says where its first lines end.
    let poem = "<h2>The harbour of the old city opens again</h2><p>12/05/1956</p><p>Two roads led to the sea,</p>\
                <p>and I, I took the one with the old wall,</p><p>and that has made all the difference to me.</p>";
    let text = titled(&format!(
        "<div>{poem}{}</div>",
        "<p>and so on, and on, and on, to the sea,</p>".repeat(9)
    ));
    assert!(text.contains("12/05/1956"), "{text}");
}

#[test]
fn a_last_heading_of_a_box_without_text_is_left_out() {
    let text = signed("", "<div><h3>Comments</h3></div>");
    assert_text(&text, &[], &["Comments"]);
}

/// The link is empty and covers the card, so the text is in no link.
fn covered(n: usize, says: &str) -> String {
    format!(
        "<div class='card kind-{n}'><a href='/news/{n}'></a><h3>{}</h3><p>{says}</p></div>",
        NEWS[n]
    )
}

#[test]
fn cards_after_the_text_are_left_out() {
    let cards: String = (0..3)
        .map(|n| covered(n, "Bo Berg and Carla Díaz, 9 min"))
        .collect();
    let cards = format!("<div><h2>Recent posts</h2>{cards}</div>");
    assert_text(
        &article(&(long_text().repeat(2) + &cards)).text,
        &[],
        &[NEWS[0], NEWS[2], "9 min"],
    );
    // At the start, they are what the article is about.
    let text = article(&(cards + &long_text().repeat(2))).text;
    assert_text(&text, &[NEWS[0], NEWS[2]], &[]);
}

#[test]
fn cards_that_say_something_stay() {
    // Products of a review, or the stories of an index.
    let says = "The one for the Mac is identical to the other, but it comes without a receiver.";
    let cards: String = (0..3).map(|n| covered(n, says)).collect();
    let text = article(&format!("{}<div>{cards}</div>", long_text().repeat(3))).text;
    assert_text(&text, &[says, NEWS[0], NEWS[2]], &[]);
    // Paragraphs of one kind are no cards.
    let last: String = (0..2)
        .map(|n| format!("<p class='text'>{} <a href='/news/{n}'>as we said</a> in the year of the storm.</p>", NEWS[n]))
        .collect();
    let text = article(&format!("{}<div>{last}</div>", long_text())).text;
    assert_text(&text, &[NEWS[0], NEWS[1]], &[]);
    let entries: String = (0..3)
        .map(|n| {
            format!(
                "<div class='entry'><p>{} <a href='/news/{n}'>#{n}</a></p></div>",
                NEWS[n]
            )
        })
        .collect();
    let text = article(&format!("{}<div>{entries}</div>", long_text())).text;
    assert_text(&text, &[NEWS[0], NEWS[2]], &[]);
}

#[test]
fn the_name_of_a_product_stays() {
    // Each name is a heading with links, to a shop or to a page of the site, and nothing else.
    let name = "The best wireless mouse for the harbour";
    let twice = |rel: &str| {
        format!(
            "<h2><a {rel} href='/out/7'>{name}</a></h2><h3><a {rel} href='/out/7'>Logitech Triathlon with many buttons</a></h3>"
        )
    };
    let shops = format!(
        "<h2><a rel='sponsored' href='/out/7'>{name}</a></h2><p><a rel='sponsored' href='/out/8'>45 dollars at the shop of the pier</a></p>"
    );
    for html in [
        twice(""),
        twice("rel='sponsored'"),
        shops,
        format!("<p>Top pick</p><h2><a href='/reviews/7'>{name}</a></h2>"),
    ] {
        assert_stays(
            &between_page(&format!("<section>{html}</section>")),
            &[name],
        );
    }
}

#[test]
fn a_box_with_the_title_of_the_page_stays() {
    // An introduction is looked for after the title.
    let introduction = "The city closes the harbour for a week after the worst storm in years";
    let banner =
        contents_with("").replace("<p>Contents</p>", "<h1>The harbour</h1><p>Contents</p>");
    let html = format!(
        "<html><head><title>The harbour</title></head><body>{banner}<h2>{introduction}</h2><div>{}</div></body></html>",
        sections("")
    );
    assert_text(&page(&html).unwrap().text, &[introduction], &[]);
}

#[test]
fn a_list_that_is_the_article_stays() {
    let line = |n: usize, class: &str| {
        format!(
            "<li class='{class}'><a href='/wiki/{n}'>List of the harbours of country number {n}</a></li>"
        )
    };
    let list: String = (0..40).map(|n| line(n, "")).collect();
    let last = "List of the harbours of country number 39";
    for html in [
        format!("<p>{FIRST}</p><p>{MIDDLE}</p><p>{LAST}</p><ul>{list}</ul>"),
        format!(
            "<p>{FIRST}</p><p>{MIDDLE}</p><p>{LAST}</p><div class='related'><ul>{list}</ul></div>"
        ),
    ] {
        assert_text(&article(&html).text, &["number 0", last], &[]);
    }
    // Every list is short enough for a rule, but together they are most of the page.
    let short = |n: usize| {
        let cards: String = (0..3).map(|k| format!("<li><h3><a href='/wiki/{n}-{k}'>The harbours of country {n} and town {k}</a></h3></li>")).collect();
        format!("<div class='related'><ul>{cards}</ul></div>")
    };
    let many: String = (0..12).map(short).collect();
    let text = article(&format!("{}{many}", paragraphs(&[FIRST, MIDDLE, LAST]))).text;
    assert_text(
        &text,
        &["country 0 and town 0", "country 11 and town 2"],
        &[],
    );
}

#[test]
fn short_lists_of_links_in_the_text_stay() {
    // Properties and topics, each with a link to its page. The library drops a list that is nothing
    // but links, unless it has commas.
    let line =
        |names: &str| format!("<li><a href='/a'>{names}, a</a>, <a href='/b'>{names}, b</a></li>");
    let list: String = ["align-items", "justify-content", "place-self", "Overview"]
        .map(line)
        .concat();
    for html in [
        format!("<ul>{list}</ul>"),
        format!("<section><ul>{list}</ul></section>"),
    ] {
        let page = article_page(&(long_text() + &html));
        assert_stays(
            &page,
            &["align-items, a", "justify-content, b", "Overview, b"],
        );
    }
    let own = format!(
        "<p>My other stories about the harbour:</p><ul><li><a href='/news/1'>{}</a></li>\
         <li><a href='/news/2'>{}</a></li><li>In print: boats, nets, fish, ice, salt, wood, rope, tar, oil, rain, and wind.</li></ul>",
        NEWS[0], NEWS[1]
    );
    let page = article_page(&(long_text() + &own));
    assert_stays(&page, &["My other stories", NEWS[0], NEWS[1]]);
}

#[test]
fn what_is_chosen_does_not_depend_on_the_boxes_around_it() {
    // A recipe. Only with the points of the boxes does `dom_smoothie` choose the part of the page
    // that holds the ingredients too.
    let ingredients: String = (1..=12)
        .map(|n| format!("<li>{n} cups of rice</li>"))
        .collect();
    let box_of = "<div class='newsletter'><p>Good food, a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r</p><button>Go</button></div>";
    let html = format!(
        "<div><div>{}</div>{}<div><ul>{ingredients}</ul></div></div>",
        long_text(),
        box_of.repeat(4)
    );
    let keeps = ["1 cups of rice", "12 cups of rice"];
    assert_stays(&article_page(&html), &keeps);
    assert_text(&article(&html).text, &keeps, &["Good food"]);
    let without = page_in(&article_page(&html.replace(box_of, "")), Mode::SmoothieOnly);
    assert!(
        !without.unwrap().text.contains("12 cups"),
        "the boxes make no difference"
    );
}

#[test]
fn a_mark_of_the_page_is_not_ours() {
    let html = format!("<div data-feedstone-around='0'><p>{TEASER}</p></div>");
    assert_stays(&between_page(&html), &[TEASER]);
}

#[test]
fn tags_are_left_out() {
    let tags = "<div><p>Tags:</p><a rel='tag' href='/t/1'>Storms</a>, <a rel='tag' href='/t/2'>Ferries</a></div>";
    let text = article(&(long_text() + tags)).text;
    assert_text(&text, &[], &["Storms", "Tags"]);
}

#[test]
fn a_last_line_with_an_address_to_write_to_stays() {
    let ask = "<p>Send your photos of the storm to <a href='mailto:a@b.example'>the city</a>.</p>";
    let text = article(&(long_text() + ask)).text;
    assert_text(&text, &["Send your photos of the storm to the city."], &[]);
}

#[test]
fn a_refrain_and_the_last_heading_stay() {
    let text = article(&paragraphs(&[FIRST, MIDDLE, LAST, FIRST])).text;
    assert_text(&text, &[], &[]);
    assert_eq!(text.matches(FIRST).count(), 2, "{text}");
    let text = article(&(long_text() + "<h3>Final del juego, 1956</h3>")).text;
    assert_text(&text, &["Final del juego, 1956"], &[]);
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
fn heavy_hostile_pages_do_not_take_long() {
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
        long_text() + "<div>" + &"<b></b>".repeat(70_000) + "</div>",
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
        // The first words of each box are read, however long its only line is.
        long_text().repeat(2)
            + &"<div class='author'>".repeat(400)
            + "a "
            + &"- ".repeat(250_000)
            + &"</div>".repeat(400),
        // The same, and the first words come after many empty elements.
        long_text().repeat(2)
            + &"<div class='author'>".repeat(100)
            + &"<b></b>".repeat(70_000)
            + "words"
            + &"</div>".repeat(100),
        // Many links to the page, each with many empty elements.
        long_text().repeat(2)
            + &format!("<a href='#a'>{}a</a> ", "<b></b>".repeat(35)).repeat(2_000),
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
