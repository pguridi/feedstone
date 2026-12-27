//! Choosing the article in a page. These pages are written by hand: the scores on real pages come
//! from `examples/score.rs`.

use std::thread;
use std::time::{Duration, Instant};

use feedstone_core::blocks::{Block, BlockKind};
use feedstone_core::extract::ExtractError;
use feedstone_core::extract::choose::{Extracted, Mode, extract, more_complete};
use url::Url;

const FIRST: &str = "The first paragraph of the article explains, with several commas, what \
    happened in the harbour last week, and why so many people came to see it.";
const MIDDLE: &str = "The middle paragraph goes on with the story, names the people who were \
    there, and gives the reader a few numbers, all of them checked twice.";
const LAST: &str = "The last paragraph closes the story, says what will happen next, and tells \
    the reader when the harbour opens again, which should be in the spring.";

fn page(html: &str) -> Result<Extracted, ExtractError> {
    page_in(html, Mode::Both)
}

fn page_in(html: &str, mode: Mode) -> Result<Extracted, ExtractError> {
    let url = Url::parse("https://example.com/news/harbour").unwrap();
    extract(html, &url, mode)
}

/// Extracts a page with a menu, a title, `body` and a footer.
fn article(body: &str) -> Extracted {
    page(&format!(
        "<html><head><title>The harbour</title></head><body>\
         <nav><ul><li><a href='/'>Home</a></li><li><a href='/news'>News</a></li></ul></nav>\
         <main><article><h1>The harbour</h1>{body}</article></main>\
         <footer><p>Copyright of the example newspaper</p></footer></body></html>"
    ))
    .unwrap()
}

fn paragraphs(texts: &[&str]) -> String {
    texts.iter().map(|text| format!("<p>{text}</p>")).collect()
}

fn has(blocks: &[Block], wanted: fn(&BlockKind) -> bool) -> bool {
    blocks.iter().any(|block| wanted(&block.kind))
}

fn from_text(text: &str) -> Extracted {
    Extracted {
        blocks: vec![],
        text: text.into(),
    }
}

#[test]
fn keeps_the_article_and_drops_what_surrounds_it() {
    let found = article(&paragraphs(&[FIRST, MIDDLE, LAST]));
    for text in [FIRST, MIDDLE, LAST] {
        assert!(found.text.contains(text), "{}", found.text);
    }
    assert!(!found.text.contains("Copyright"), "{}", found.text);
    assert!(!found.text.contains("News"), "{}", found.text);
}

#[test]
fn keeps_code_and_images_between_paragraphs() {
    let body = format!(
        "{}<pre><code>let boats = 3;</code></pre><img src='/boat.jpg' alt='A boat'>{}",
        paragraphs(&[FIRST, MIDDLE]),
        paragraphs(&[LAST])
    );
    let found = article(&body);
    assert!(has(&found.blocks, |kind| matches!(
        kind,
        BlockKind::Code { .. }
    )));
    assert!(has(&found.blocks, |kind| matches!(
        kind,
        BlockKind::Image { .. }
    )));
}

/// A page whose title and `introduction` stand apart from the text, so `dom_smoothie` alone
/// loses them.
fn with_introduction(introduction: &str) -> Extracted {
    let text = paragraphs(&[FIRST, MIDDLE, LAST, FIRST, MIDDLE, LAST]);
    let html = format!(
        "<html><head><title>The harbour</title></head><body><h1>Example news</h1>\
         <div class='header'><h1>The harbour</h1>{introduction}</div>\
         <div class='text'>{text}</div></body></html>"
    );
    let alone = page_in(&html, Mode::SmoothieOnly).unwrap();
    assert!(alone.text.starts_with(FIRST), "{}", alone.text);
    page(&html).unwrap()
}

#[test]
fn keeps_an_introduction_list_after_the_title() {
    let point = "The harbour closed for a week after the storm in December";
    let found = with_introduction(&format!(
        "<ul><li>{point}</li><li>It opens in spring</li></ul>\
         <ul><li><a href='/a'>Other stories about harbours, boats and the sea</a></li></ul>\
         <p>By A. Writer</p>"
    ));
    let expected = format!("{point}\nIt opens in spring\n{FIRST}");
    assert!(found.text.starts_with(&expected), "{}", found.text);
    assert!(matches!(found.blocks[0].kind, BlockKind::List { .. }));
    // Every block has its own ID, in reading order.
    assert!(found.blocks.windows(2).all(|pair| pair[0].id < pair[1].id));
}

#[test]
fn keeps_an_introduction_only_once() {
    let point = "The harbour closed for a week after the storm in December";
    let found = with_introduction(&paragraphs(&[point, point]));
    assert_eq!(found.text.matches(point).count(), 1, "{}", found.text);
}

#[test]
fn leaves_out_a_caption_without_its_image() {
    let caption = "The harbour on the morning after the storm, seen from the old bridge";
    let found = with_introduction(&format!(
        "<figure><img src='/boat.jpg'><figcaption>{caption}</figcaption></figure>"
    ));
    assert!(found.text.starts_with(FIRST), "{}", found.text);
}

#[test]
fn an_introduction_brings_nothing_from_the_rest_of_the_page() {
    let point = "The harbour closed for a week after the storm in December";
    let html = format!(
        "<body><h1>The harbour</h1><p>{point}</p><div class='text'>{}<p>Its area is \
         <math><mi>x</mi></math> today.</p></div><footer><math><mi>y</mi></math></footer></body>",
        paragraphs(&[FIRST, MIDDLE, LAST, FIRST, MIDDLE, LAST])
    );
    let found = page(&html).unwrap();
    let expected = format!("{point}\n{FIRST}\n");
    assert!(found.text.starts_with(&expected), "{}", found.text);
}

#[test]
fn drops_junk_inside_lists_and_quotes() {
    let body = format!(
        "{}<ul><li>Publicidad</li><li>A real item in the list</li></ul>\
         <blockquote><p>Advertisement</p></blockquote><p>\u{2191}</p>{}",
        paragraphs(&[FIRST, MIDDLE]),
        paragraphs(&[LAST])
    );
    let found = article(&body);
    let expected = format!("{MIDDLE}\nA real item in the list\n{LAST}");
    assert!(found.text.ends_with(&expected), "{}", found.text);
}

#[test]
fn drops_advertising_notes() {
    for note in [
        "Continúa después de la publicidad",
        "Continua após a publicidade",
    ] {
        let body = paragraphs(&[FIRST, note, MIDDLE, LAST]);
        let found = article(&body);
        assert!(!found.text.contains(note), "{}", found.text);
        assert!(found.text.contains(MIDDLE), "{}", found.text);
    }
}

#[test]
fn keeps_a_long_paragraph_that_mentions_a_junk_phrase() {
    let text = format!("{MIDDLE} The sign said: Continua após a publicidade.");
    let found = article(&paragraphs(&[FIRST, &text, LAST]));
    assert!(found.text.contains(&text), "{}", found.text);
}

#[test]
fn reports_a_bot_check() {
    let html = "<html><head><title>Just a moment...</title></head><body>\
                <h1>example.com</h1><p>Checking your browser before you access the site.</p>\
                </body></html>";
    assert_eq!(page(html), Err(ExtractError::BotCheck));
}

#[test]
fn an_article_about_bot_checks_is_not_one() {
    let about = "Many sites show a page that says Checking your browser, and readers hate it.";
    let found = article(&paragraphs(&[FIRST, about, MIDDLE, LAST]));
    assert!(found.text.contains(about), "{}", found.text);
}

#[test]
fn reports_a_page_without_an_article() {
    for html in [
        "",
        "<html><body></body></html>",
        "<body><img src='/a.jpg'></body>",
    ] {
        assert_eq!(page(html), Err(ExtractError::NoArticle), "{html}");
    }
}

#[test]
fn keeps_the_more_complete_text() {
    let long = from_text("The whole article, with everything in it.");
    let short = from_text("The whole");
    assert_eq!(more_complete(long.clone(), short.clone()), long);
    assert_eq!(more_complete(short, long.clone()), long);
    // Spaces and marks do not count, and the page wins a draw.
    let page = from_text("one two");
    assert_eq!(
        more_complete(page.clone(), from_text("- one - two -")),
        page
    );
}

// Hostile pages

#[test]
fn refuses_a_page_that_is_not_safe_to_parse() {
    let html = "<div>".repeat(100_000);
    assert_eq!(page(&html), Err(ExtractError::TooDeep));
}

#[test]
fn never_gives_out_scripts_or_dangerous_links() {
    let body = format!(
        "{}<script>steal()</script><p onclick='steal()'>{MIDDLE} \
         <a href='javascript:steal()'>Look</a></p><img src='javascript:steal()'>{}",
        paragraphs(&[FIRST]),
        paragraphs(&[LAST])
    );
    let found = article(&body);
    assert!(found.text.contains(MIDDLE), "{}", found.text);
    let blocks = format!("{:?}", found.blocks);
    assert!(!blocks.contains("steal"), "{blocks}");
}

#[test]
fn hostile_pages_do_not_take_long() {
    let many = |piece: &str, count| piece.repeat(count);
    let numbered: String = (0..5_000)
        .map(|n| format!("<p>Unique text, {n}, goes here</p>"))
        .collect();
    let pages = [
        ("paragraphs", numbered),
        (
            "same paragraphs",
            many("<p>Some text, again, and again.</p>", 5_000),
        ),
        ("short pieces", many("<div>a<p></p>b</div>", 5_000)),
        ("links", many("<a href='/a'>a</a> ", 5_000)),
        ("images", many("<img src='/a.jpg'>", 5_000)),
        ("lines", many("text<br><br>", 5_000)),
        ("one word", many("a", 200_000)),
        ("nested", many("<div>text, ", 400)),
    ];
    thread::scope(|scope| {
        for (name, html) in &pages {
            scope.spawn(move || {
                let start = Instant::now();
                let _ = page(&format!("<body><h1>Title</h1>{html}</body>"));
                let took = start.elapsed();
                assert!(took < Duration::from_secs(20), "{name} took {took:?}");
            });
        }
    });
}
