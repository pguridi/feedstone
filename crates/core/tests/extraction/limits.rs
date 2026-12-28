//! Each limit that protects real text, alone. The pages are long and each box is just over one
//! limit, because on a short page another limit would keep the text too.

use crate::around::assert_stays;
use crate::{FIRST, LAST, MIDDLE, page, paragraphs};

const NAME: &str = "Ana María Souza";
const TITLE: &str = "The harbour of the old city opens again";
/// The day in the data of each page.
const DAY: &str = "December 27, 2026";

/// Letters in `texts(1)`.
const LETTERS: usize = 343;

fn texts(times: usize) -> String {
    paragraphs(&[FIRST, MIDDLE, LAST]).repeat(times)
}

/// Words with this many letters together. The first ones say which they are.
fn words(name: &str, letters: usize) -> String {
    let rest = letters - name.len();
    let all = "harbour".chars().cycle().take(rest).enumerate();
    let spaced = all.map(|(n, c)| {
        if n % 7 == 0 {
            format!(" {c}")
        } else {
            c.into()
        }
    });
    name.to_owned() + &spaced.collect::<String>()
}

/// A page with a title, an author, a date and `html`.
fn whole(html: &str) -> String {
    format!(
        "<html><head><title>{TITLE}</title><meta property='og:title' content='{TITLE}'>\
         <meta name='author' content='{NAME}'>\
         <meta property='article:published_time' content='2026-12-27T12:00:00Z'></head>\
         <body><article><h1>{TITLE}</h1><div>{html}</div></article></body></html>"
    )
}

/// The same with `html` far down in a long text.
fn late(html: &str) -> String {
    whole(&format!("{}{html}{}", texts(10), texts(2)))
}

/// A box whose class says what it is, with something to press.
fn named(html: &str) -> String {
    format!("<section class='upsell'>{html}<button>Give</button></section>")
}

/// Links to pages of the site, each with this many letters.
fn links(many: usize, letters: usize) -> String {
    let link = |n| {
        format!(
            "<p><a href='/news/{n}'>{}</a></p>",
            words("title", letters).replace("title", &format!("titl{n}"))
        )
    };
    (0..many).map(link).collect()
}

#[track_caller]
fn assert_gone(html: &str, drop: &str) {
    let text = page(html).unwrap().text;
    assert!(!text.contains(drop), "kept {drop:?} in:\n{text}");
}

#[test]
fn a_box_is_at_most_a_quarter_of_the_page() {
    let html = |letters| {
        let links = links(2, letters);
        whole(&format!(
            "{}<section class='upsell'>{links}</section>{}",
            texts(1),
            texts(1)
        ))
    };
    assert_gone(&html(LETTERS / 4 - 5), "titl0");
    assert_stays(&html(LETTERS / 4 + 5), &["titl0", "titl1"]);
}

#[test]
fn a_box_has_at_most_600_letters() {
    let html = |letters| {
        late(&format!(
            "<section class='upsell'>{}</section>",
            links(2, letters)
        ))
    };
    assert_gone(&html(295), "titl0");
    assert_stays(&html(305), &["titl0", "titl1"]);
}

#[test]
fn a_box_with_a_name_says_at_most_250_letters() {
    let html = |letters| late(&named(&format!("<p>{}</p>", words("support", letters))));
    assert_gone(&html(245), "support");
    assert_stays(&html(255), &["support"]);
}

#[test]
fn a_short_article_loses_no_box() {
    let html = |letters| {
        let text = words("article", letters);
        whole(&format!(
            "<p>{text}</p>{}",
            named(&format!("<p>{}</p>", words("support", 45)))
        ))
    };
    assert_gone(&html(300), "support");
    assert_stays(&html(200), &["support"]);
}

#[test]
fn all_boxes_together_are_at_most_a_quarter_of_the_text() {
    let html = |boxes| {
        let one = format!(
            "<section class='upsell'>{}</section>{}",
            links(3, 100),
            texts(1)
        );
        whole(&(texts(4) + &one.repeat(boxes)))
    };
    assert_gone(&html(1), "titl0");
    assert_stays(&html(5), &["titl0", "titl2"]);
}

#[test]
fn a_row_of_cards_has_headings_and_little_else() {
    let cards = |tag: &str| -> String {
        let card = |n| {
            format!(
                "<div class='entry'><{tag}>{} <a href='/news/{n}'>#{n}</a></{tag}></div>",
                words(&format!("card{n}x"), 30)
            )
        };
        (0..3).map(card).collect()
    };
    assert_gone(
        &late(&format!("<section>{}</section>", cards("h3"))),
        "card0",
    );
    assert_stays(
        &late(&format!("<section>{}</section>", cards("p"))),
        &["card0", "card2"],
    );
    // Short lines beside the cards, together more than a fifth of the box.
    let line = |n| format!("<p>{}</p>", words(&format!("line{n}x"), 30));
    let lines: String = (0..4).map(line).collect();
    let html = late(&format!("<section>{}{lines}</section>", cards("h3")));
    assert_stays(&html, &["card0", "line0", "line3"]);
    // Above the last part of the text, they are what it is about.
    let cards = format!("{}<section>{}</section>{}", texts(5), cards("h3"), texts(7));
    assert_stays(&whole(&cards), &["card0", "card2"]);
}

#[test]
fn a_box_with_the_class_of_an_author_starts_with_the_name() {
    let html = |start: &str| {
        late(&format!(
            "<section class='author'><p>{start} {}</p></section>",
            words("lives", 90)
        ))
    };
    assert_gone(&html(NAME), "lives");
    assert_gone(&html(&format!("Written by {NAME}")), "lives");
    for start in [
        "Bo Berg",
        &format!("{NAME}:"),
        &format!("In the year of the storm {NAME}"),
    ] {
        assert_stays(&html(start), &["lives"]);
    }
}

#[test]
fn a_box_of_links_has_long_titles_and_a_short_label() {
    let html =
        |class: &str, inside: String| late(&format!("<section class='{class}'>{inside}</section>"));
    let labelled = |label, letters| {
        html(
            "upsell",
            format!("<p>{}</p>{}", words("label", label), links(2, letters)),
        )
    };
    assert_gone(&labelled(75, 100), "titl0");
    assert_stays(&labelled(85, 100), &["label", "titl0"]);
    // The links have at least twice the letters of the label.
    assert_gone(&labelled(45, 50), "titl0");
    assert_stays(&labelled(55, 50), &["label", "titl0"]);
    // Names of sections are shorter than titles.
    assert_gone(&html("upsell", links(6, 16)), "titl0");
    assert_stays(&html("upsell", links(8, 12)), &["titl0", "titl7"]);
    // Without a name, the links need headings.
    let headed = links(2, 60).replace("<p>", "<h3>").replace("</p>", "</h3>");
    assert_gone(&html("", headed), "titl0");
    assert_stays(&html("", links(2, 60)), &["titl0", "titl1"]);
}

#[test]
fn a_box_above_the_text_stays() {
    for html in [
        format!("<section class='upsell'>{}</section>", links(2, 60)),
        named(&format!("<p>{}</p>", words("titl0", 100))),
    ] {
        assert_stays(&whole(&format!("{html}{}", texts(12))), &["titl0"]);
        assert_gone(&late(&html), "titl0");
    }
}

#[test]
fn a_link_is_a_weaker_sign_than_a_button() {
    let html = |letters| {
        late(&format!(
            "<section class='upsell'><p>{} <a href='/x'>the city</a></p></section>",
            words("support", letters)
        ))
    };
    assert_gone(&html(70), "support");
    assert_stays(&html(80), &["support"]);
}

#[test]
fn a_box_of_tags_has_little_else() {
    let tags = |letters| {
        let tags: String = (0..3)
            .map(|n| {
                format!(
                    "<a rel='tag' href='/t/{n}'>{}</a> ",
                    words(&format!("tag{n}x"), 20)
                )
            })
            .collect();
        late(&format!(
            "<section><p>{} {tags}</p></section>",
            words("said", letters)
        ))
    };
    assert_gone(&tags(14), "tag0");
    assert_stays(&tags(17), &["tag0", "said"]);
}

#[test]
fn only_a_label_goes_with_its_box() {
    let html = |label: &str, after: &str| {
        let junk = named("<p>Give a little each month.</p>");
        whole(&format!(
            "{}<p>{label}</p>{junk}{after}{}",
            texts(6),
            texts(6)
        ))
    };
    let next = "<h2>The next part</h2>";
    assert_gone(&html("What it costs:", next), "What it costs");
    assert_gone(&html("Read also", ""), "Read also");
    // No label, a label of what follows the box, and one that is a sentence.
    let long = words("costs", 35) + ":";
    for (label, after) in [
        ("The ferry was late", next),
        ("What it costs:", ""),
        (&*long, next),
    ] {
        let label_start = label.trim_end_matches(':');
        assert_stays(&html(label, after), &[label_start]);
    }
}

#[test]
fn a_page_cannot_mark_its_own_text() {
    // The box is the first that is found, so its mark is this number.
    let marked = "<p data-feedstone-around='0'>The page says so.</p>";
    let html = late(&format!(
        "{marked}<section class='upsell'>{}</section>",
        links(3, 100)
    ));
    assert_stays(&html, &["The page says so."]);
}

#[test]
fn no_name_is_cut_out_of_a_sentence() {
    let says = "is a news writer who covers ships and the sea";
    for html in [
        format!("<div class='bio'><a href='/x'>{NAME}</a> {says}.</div>"),
        format!("<div class='bio'><div><b>{NAME}</b> {says}.<br><br>And more.</div></div>"),
        format!("<div class='bio'><span><a href='/x'>{NAME}</a></span> {says}.</div>"),
    ] {
        let text = page(&late(&html)).unwrap().text;
        assert_eq!(
            text.contains(says),
            text.contains(&format!("{NAME} {says}")),
            "{text}"
        );
    }
}

#[test]
fn only_a_line_with_the_date_of_the_page_is_a_date() {
    let html = |lines: &str| whole(&format!("{lines}{}", texts(4)));
    assert_gone(&html(&format!("<p>{DAY}</p>")), DAY);
    for line in [
        "27 boats 2026",
        "27 December 2026, 27 December 2025",
        "December 27, 2026, 1200 boats",
    ] {
        assert_stays(&html(&format!("<p>{line}</p>")), &[line]);
    }
}

#[test]
fn dates_of_entries_stay() {
    let line = |text: &str| format!("<p>{text}</p>");
    // Another one follows in the text.
    let html = whole(&format!(
        "{}{}{}{}",
        line(DAY),
        texts(2),
        line("November 3, 2026"),
        texts(2)
    ));
    assert_stays(&html, &[DAY, "November 3, 2026"]);
    // Two entries above the first long text, a day apart.
    let entries =
        line(DAY) + &line("Two new ships.") + &line("December 26, 2026") + &line("A new wall.");
    assert_stays(&whole(&(entries + &texts(4))), &["December 26, 2026"]);
}

#[test]
fn only_the_first_lines_of_a_long_text_are_above_it() {
    // The title is also a line of the text, far from the start.
    let lines: String = (0..8)
        .map(|n| format!("<p>Line {n} of the song.</p>"))
        .collect();
    let html = whole(&format!("{lines}<p>{TITLE}</p>{}", texts(4)));
    assert_stays(&html, &[TITLE]);
    // A poem has no long line, so nothing says where its first lines end.
    let html = whole(&format!("<p>{TITLE}</p><p>{DAY}</p>{}", lines.repeat(6)));
    assert_stays(&html, &[TITLE, DAY]);
}

#[test]
fn a_table_of_contents_has_three_links_and_only_headings_of_the_text() {
    let titles = ["How it began", "What it cost", "Who pays for it"];
    let html = |links: usize, class: &str| {
        let link = |n: usize| format!("<li><a href='#p{n}'>{}</a></li>", titles[n]);
        let links: String = (0..links).map(link).collect();
        let part = |n: usize| {
            format!(
                "<h2 id='p{n}' class='{}'>{}</h2>{}",
                if n == 1 { class } else { "" },
                titles[n],
                texts(3)
            )
        };
        let parts: String = (0..3).map(part).collect();
        whole(&format!(
            "{}<section><p>In this story</p><ol>{links}</ol></section>{parts}",
            texts(1)
        ))
    };
    assert_gone(&html(3, ""), "In this story");
    assert_stays(&html(2, ""), &["In this story"]);
    // The library leaves this heading out, so only the table has it.
    assert_stays(&html(3, "footer"), &["In this story", titles[1]]);
}

#[test]
fn cards_are_boxes_of_one_kind() {
    let row = |cards: [String; 3]| late(&format!("<section>{}</section>", cards.concat()));
    let says = |n| {
        format!(
            "{} <a href='/news/{n}'>#{n}</a>",
            words(&format!("card{n}x"), 30)
        )
    };
    let same = [0, 1, 2].map(|n| format!("<div class='entry'><h3>{}</h3></div>", says(n)));
    assert_gone(&row(same), "card0");
    let kinds = ["first", "second", "third"];
    let other = [0, 1, 2].map(|n| format!("<div class='{}'><h3>{}</h3></div>", kinds[n], says(n)));
    assert_stays(&row(other), &["card0", "card2"]);
    let lines = [0, 1, 2].map(|n| format!("<p class='entry'><img src='/{n}.jpg'> {}</p>", says(n)));
    assert_stays(&row(lines), &["card0", "card2"]);
}

#[test]
fn the_name_of_an_author_is_whole_and_has_two_words() {
    let html = |start: &str| {
        late(&format!(
            "<section class='author'><p>{start} {}</p></section>",
            words("lives", 90)
        ))
    };
    assert_stays(&html(&format!("{NAME}relli")), &["lives"]);
    // One word can be the start of any sentence.
    assert_stays(&html("Storm").replace(NAME, "Storm"), &["lives"]);
    for note in ["author-note", "nota-del-autor"] {
        let note = html(NAME).replace("class='author'", &format!("class='{note}'"));
        assert_stays(&note, &["lives"]);
    }
}

#[test]
fn a_short_title_can_be_a_line_of_the_text() {
    let html = |title| whole(&format!("<p>{TITLE}</p>{}", texts(4))).replace(TITLE, title);
    assert_gone(&html("Eleven storms"), "Eleven storms\n");
    assert_stays(&html("Storms"), &["Storms\n"]);
}

#[test]
fn boxes_that_stay_can_be_the_introduction_too() {
    let introduction = "The harbour was closed for a week, and opens with two new ships.";
    let top = format!("<div role='dialog'><p>{introduction}</p></div>");
    let one = format!(
        "<section class='upsell'>{}</section>{}",
        links(3, 100),
        texts(1)
    );
    let html =
        |boxes| whole(&(texts(4) + &one.repeat(boxes))).replace("</h1>", &format!("</h1>{top}"));
    assert_gone(&html(1), introduction);
    assert!(page(&html(5)).unwrap().text.contains(introduction));
}

#[test]
fn boxes_of_the_text_with_something_to_press_stay() {
    let says = words("exercise", 200);
    for html in [
        format!("<section class='tooltip'><p>{says}</p><button>Copy</button></section>"),
        format!("<section class='subscription'><p>{says}</p><button>Copy</button></section>"),
        format!("<section><p>{says}</p><textarea></textarea></section>"),
    ] {
        assert_stays(&late(&html), &["exercise"]);
    }
}
