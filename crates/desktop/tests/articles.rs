//! Opening articles, through the commands and a local site.

mod common;

use std::time::{Duration, Instant};

use common::{Setup, html, item, rss, until, xml};
use feedstone_core::{
    blocks::{Block, BlockKind, Inline},
    extract::metadata::Metadata,
    store::NewPage,
};
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

/// A page with enough text to be an article.
fn page(word: &str) -> String {
    let text = format!(
        "<p>For ten years the keepers climbed the {word} stairs every evening, cleaned the glass, \
         filled the lamp with oil, and wrote the weather in a book that is still kept there.</p>"
    );
    format!(
        "<html lang=en><head><title>Light</title></head>\
         <body><article><h1>Light</h1>{}</article></body></html>",
        text.repeat(5)
    )
}

/// A feed with one article, whose page is at `/post`.
fn feed(setup: &Setup, text: &str) -> String {
    let link = setup.url("/post?token=secret");
    rss("Pier", &item("Light", &link, text))
}

/// An app with that feed, and the ID of the article.
fn setup(text: &str) -> (Setup, String) {
    let setup = Setup::new();
    setup.add("/feed", &feed(&setup, text));
    let article = setup.article("Light");
    (setup, article)
}

fn view(setup: &Setup, article: &str, asked: bool) -> Value {
    let args = json!({ "id": article, "asked": asked });
    setup.call("open_article", args).unwrap()
}

fn open(setup: &Setup, article: &str) -> Value {
    view(setup, article, true)
}

/// What the UI does when it hears that something changed.
fn look_again(setup: &Setup, article: &str) -> Value {
    view(setup, article, false)
}

/// Opens an article, and waits until the UI hears that its page arrived or failed.
fn open_and_wait(setup: &Setup, article: &str) {
    let before = setup.changes();
    open(setup, article);
    until("the UI hears of it", || setup.changes() > before);
}

fn has(view: &Value, text: &str) -> bool {
    view["blocks"].to_string().contains(text)
}

#[test]
fn an_article_opens_at_once_and_its_page_follows() {
    let (setup, article) = setup("The excerpt.");
    let slow = html(&page("spiral")).set_delay(Duration::from_secs(2));
    setup.serve("/post", slow);
    let before = setup.changes();
    let start = Instant::now();
    let view = open(&setup, &article);
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(has(&view, "The excerpt.") && !has(&view, "spiral"));
    assert_eq!(view["pageError"], json!(null));
    // Opening it again meanwhile does not fetch it again.
    open(&setup, &article);

    until("the page arrives", || setup.changes() > before);
    assert_eq!(setup.changes(), before + 1);
    assert!(has(&open(&setup, &article), "spiral"));
    assert_eq!(setup.hits("/post"), 1);
}

#[test]
fn a_page_that_fails_leaves_the_article_and_says_why_once() {
    let (setup, article) = setup("The excerpt.");
    setup.serve("/post", ResponseTemplate::new(503));
    let before = setup.changes();
    open_and_wait(&setup, &article);
    for _ in 0..3 {
        let view = look_again(&setup, &article);
        assert!(has(&view, "The excerpt."));
        assert_eq!(view["pageError"], "server");
        assert_eq!(view["missing"], "article");
        assert!(!view["pageError"].to_string().contains("secret"));
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((setup.changes(), setup.hits("/post")), (before + 1, 1));
}

#[test]
fn a_page_that_failed_is_loaded_again_only_when_the_user_asks() {
    let (setup, article) = setup("The excerpt.");
    setup.serve("/post", ResponseTemplate::new(403));
    open_and_wait(&setup, &article);
    for _ in 0..3 {
        setup.call("refresh", json!({})).unwrap();
        assert_eq!(look_again(&setup, &article)["pageError"], "refused");
    }
    assert_eq!(setup.hits("/post"), 1);

    setup.serve("/post", html(&page("spiral")));
    let view = open(&setup, &article);
    assert_eq!(view["pageError"], json!(null), "it loads");
    until("the page arrives", || {
        has(&look_again(&setup, &article), "spiral")
    });
    assert_eq!(look_again(&setup, &article)["pageError"], json!(null));
    assert_eq!(setup.hits("/post"), 2);
}

#[test]
fn an_article_with_nothing_to_show_waits_for_its_page() {
    let (setup, article) = setup("");
    let slow = html(&page("spiral")).set_delay(Duration::from_millis(300));
    setup.serve("/post", slow);
    assert!(has(&open(&setup, &article), "spiral"));
}

#[test]
fn an_article_with_nothing_to_show_and_no_page_still_opens() {
    let (setup, article) = setup("");
    setup.serve("/post", ResponseTemplate::new(404));
    let view = open(&setup, &article);
    assert_eq!(view["title"], "Light");
    assert_eq!(view["pageError"], "not_found");
}

#[test]
fn an_article_without_a_link_has_no_page_to_miss() {
    let setup = Setup::new();
    setup.add("/feed", &rss("Pier", &item("Light", "", "All of it.")));
    let article = setup.article("Light");
    let before = setup.changes();
    let view = open(&setup, &article);
    assert!(has(&view, "All of it."));
    assert_eq!(view["pageError"], json!(null));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(setup.changes(), before);
}

#[test]
fn opening_an_article_marks_it_read() {
    let (setup, article) = setup("The excerpt.");
    let is_read = || {
        let home = setup.home();
        home["rest"][0]["read"].clone()
    };
    assert_eq!(is_read(), false);
    open(&setup, &article);
    assert_eq!(is_read(), true);
}

#[test]
fn an_article_that_the_feed_gives_in_full_needs_no_page() {
    let text = "The keepers climbed the stairs every evening. ".repeat(100);
    let (setup, article) = setup(&text);
    setup.serve("/post", html(&page("spiral")));
    let before = setup.changes();
    let view = open(&setup, &article);
    assert!(has(&view, "every evening"));
    assert_eq!(view["isExcerpt"], false);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((setup.changes(), setup.hits("/post")), (before, 0));
}

#[test]
fn a_page_is_loaded_again_when_the_feed_changed_the_article() {
    let (setup, article) = setup("The excerpt.");
    setup.serve("/post", html(&page("spiral")));
    open(&setup, &article);
    until("the page arrives", || {
        has(&open(&setup, &article), "spiral")
    });
    setup.serve("/feed", xml(&feed(&setup, "Another excerpt.")));
    setup.serve("/post", html(&page("winding")));
    setup.call("refresh", json!({})).unwrap();
    until("the new page arrives", || {
        has(&open(&setup, &article), "winding")
    });
}

#[test]
fn a_link_to_something_else_says_what_it_is() {
    let to = |path: &str| ResponseTemplate::new(302).insert_header("Location", path);
    let pdf = ResponseTemplate::new(200).set_body_raw("%PDF-1.7", "application/pdf");
    for (answer, code) in [
        (to("/"), "home_page"),
        (to("/login"), "other_page"),
        (pdf, "not_a_page"),
    ] {
        let (setup, article) = setup("The excerpt.");
        let other = page("spiral").replace("Light", "Sign in to read");
        setup.serve("/", html(&other));
        setup.serve("/login", html(&other));
        setup.serve("/post", answer);
        open_and_wait(&setup, &article);
        let view = look_again(&setup, &article);
        assert!(has(&view, "The excerpt."));
        assert_eq!(view["pageError"], code);
    }
}

#[test]
fn a_page_that_moves_while_it_loads_is_loaded_once_more() {
    let (setup, article) = setup("The excerpt.");
    let slow = html(&page("spiral")).set_delay(Duration::from_millis(700));
    setup.serve("/post", slow);
    setup.serve("/moved", html(&page("winding")));
    let feed = rss("Pier", &item("Light", &setup.url("/moved"), "The excerpt."));
    setup.serve("/feed", xml(&feed));
    open(&setup, &article);
    until("the page is asked for", || setup.hits("/post") == 1);
    setup.call("refresh", json!({})).unwrap();
    // Without opening it again.
    until("the new page is asked for", || setup.hits("/moved") == 1);
    until("the new page arrives", || {
        has(&open(&setup, &article), "winding")
    });
    assert_eq!((setup.hits("/post"), setup.hits("/moved")), (1, 1));
}

fn whole_text() -> String {
    "Every evening they climbed the stairs and cleaned the glass. ".repeat(20)
}

/// A whole text whose feed left out a picture.
fn without_picture() -> String {
    let text = whole_text();
    format!("{text}</p><!-- unsupported block: image --><p>The end.")
}

/// Its page, which has the picture.
fn page_with_picture() -> String {
    let rest = format!(
        "<p>{}</p><p>The end.</p><figure><img src=/lamp.png width=800 height=600></figure></article>",
        whole_text()
    );
    page("spiral").replace("</article>", &rest)
}

fn images(view: &Value) -> usize {
    view["images"].as_array().unwrap().len()
}

#[test]
fn a_page_is_loaded_for_the_pictures_that_the_feed_left_out() {
    let (setup, article) = setup(&without_picture());
    setup.serve("/post", html(&page_with_picture()));
    let before = setup.changes();
    let view = open(&setup, &article);
    assert!(has(&view, "Every evening"));
    assert_eq!((&view["isExcerpt"], images(&view)), (&json!(false), 0));
    until("the page arrives", || setup.changes() > before);
    // Once it is there, nothing loads it again or tells the UI of changes without end.
    let before = setup.changes();
    for _ in 0..3 {
        assert_eq!(images(&open(&setup, &article)), 1);
        assert_eq!(images(&look_again(&setup, &article)), 1);
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!((setup.changes(), setup.hits("/post")), (before, 1));
}

#[test]
fn a_whole_text_says_when_only_its_pictures_could_not_be_loaded() {
    let (setup, article) = setup(&without_picture());
    setup.serve("/post", ResponseTemplate::new(503));
    assert_eq!(open(&setup, &article)["missing"], json!(null), "it loads");
    until("the page fails", || {
        !look_again(&setup, &article)["pageError"].is_null()
    });
    let view = look_again(&setup, &article);
    assert!(has(&view, "Every evening"));
    assert_eq!(
        (&view["isExcerpt"], &view["pageError"], &view["missing"]),
        (&json!(false), &json!("server"), &json!("pictures"))
    );
    assert_eq!(setup.hits("/post"), 1);

    setup.serve("/post", html(&page_with_picture()));
    open_and_wait(&setup, &article);
    let view = look_again(&setup, &article);
    assert_eq!(
        (images(&view), &view["pageError"], &view["missing"]),
        (1, &json!(null), &json!(null))
    );
}

#[test]
fn a_corrected_text_is_shown_and_a_page_that_fails_to_follow_is_told() {
    let (setup, article) = setup(&without_picture());
    setup.serve("/post", html(&page_with_picture()));
    open_and_wait(&setup, &article);
    assert_eq!(images(&look_again(&setup, &article)), 1);

    let text = without_picture() + " It was corrected.";
    setup.serve("/feed", xml(&feed(&setup, &text)));
    setup.serve("/post", ResponseTemplate::new(503));
    setup.call("refresh", json!({})).unwrap();
    open_and_wait(&setup, &article);
    let view = look_again(&setup, &article);
    assert!(has(&view, "It was corrected."));
    assert_eq!((&view["pageError"], images(&view)), (&json!("server"), 0));
    assert_eq!(view["missing"], "pictures");
}

/// Why the page is not shown, and what is missing because of that.
fn lack(view: &Value) -> [Value; 2] {
    ["pageError", "missing"].map(|field| view[field].clone())
}

fn refresh_with(setup: &Setup, text: &str) {
    setup.serve("/feed", xml(&feed(setup, text)));
    setup.call("refresh", json!({})).unwrap();
}

#[test]
fn an_old_page_that_is_still_shown_lacks_only_the_update() {
    let (setup, article) = setup("The excerpt.");
    setup.serve("/post", html(&page("spiral")));
    open_and_wait(&setup, &article);
    setup.serve("/post", ResponseTemplate::new(503));
    refresh_with(&setup, "The corrected excerpt.");
    open_and_wait(&setup, &article);
    let view = look_again(&setup, &article);
    assert!(has(&view, "spiral"));
    assert_eq!(lack(&view), [json!("server"), json!("update")]);
}

#[test]
fn a_page_without_usable_pictures_says_so_also_after_a_restart() {
    let (setup, article) = setup(&without_picture());
    // The feed has more of the article than its page.
    setup.serve("/post", html(&page("spiral")));
    open_and_wait(&setup, &article);
    let expected = [json!("unusable"), json!("pictures")];
    assert_eq!(lack(&look_again(&setup, &article)), expected);
    let setup = setup.restart();
    let view = open(&setup, &article);
    assert!(has(&view, "Every evening"));
    assert_eq!(lack(&view), expected);
}

#[test]
fn a_failure_is_told_only_while_the_page_is_needed() {
    let (setup, article) = setup("The excerpt.");
    setup.serve("/post", ResponseTemplate::new(503));
    open_and_wait(&setup, &article);
    let failed = [json!("server"), json!("article")];
    assert_eq!(lack(&look_again(&setup, &article)), failed);

    refresh_with(&setup, &whole_text());
    assert_eq!(lack(&open(&setup, &article)), [json!(null), json!(null)]);
    // Less than half of it would count as a text that the feed cut, and the whole one would stay.
    let excerpt = format!("{} It goes on here […]", &whole_text()[..900]);
    refresh_with(&setup, &excerpt);
    assert_eq!(lack(&look_again(&setup, &article)), failed);
    assert_eq!(setup.hits("/post"), 1);

    setup.serve("/post", html(&page_with_picture()));
    open_and_wait(&setup, &article);
    assert!(has(&look_again(&setup, &article), "spiral"));
    assert_eq!(setup.hits("/post"), 2);
}

/// What a link blog says about the page of another site. Its links open by number, as all others.
#[test]
fn a_comment_stands_beside_the_page_and_its_links_open() {
    let setup = Setup::new();
    let comment = "I took that ferry as a child, and nobody told me that the light was gone. \
        <a href='https://blog.example/ferry'>More about it</a>. \
        <audio src='https://cdn.example/1.mp3?token=secret'></audio>";
    let link = "https://news.example/post";
    setup.add("/feed", &rss("Blog", &item("Light", link, comment)));
    let article = setup.article("Light");
    let store = setup.store();
    let id = article.parse().unwrap();
    let text = "On Monday the council voted to light the old lamp again.";
    let page = NewPage {
        loaded_for: store.article(id).unwrap().unwrap().feed_version,
        final_url: link.parse().unwrap(),
        metadata: Metadata {
            word_count: 11,
            ..Metadata::default()
        },
        tags: vec![],
        blocks: vec![Block {
            id: 0,
            kind: BlockKind::Paragraph {
                text: vec![Inline::Text(text.into())],
            },
        }],
        text: text.into(),
    };
    store.save_page(id, page).unwrap();

    let view = look_again(&setup, &article);
    assert!(has(&view, "council") && !has(&view, "ferry"));
    assert_eq!(view["site"], "news.example");
    let comment = &view["comment"];
    assert_eq!(comment["feed"], "Blog");
    // Its sound can be an episode, so its address stays in Rust as well.
    assert!(has(comment, r#"{"Audio":{}}"#));
    assert!(!view.to_string().contains("secret"), "{view}");
    assert_eq!(view["media"].as_array().unwrap().len(), 1);
    // The feed is on this computer.
    assert_eq!(comment["host"], json!(null));
    assert!(has(comment, "ferry") && !has(comment, "council"));
    assert_eq!(view["links"], json!(["https://blog.example/ferry"]));
    let open = |url: &str| {
        let args = json!({ "articleId": article, "link": 0, "url": url });
        setup.call("open_link", args)
    };
    assert_eq!(open("https://evil.example/").unwrap_err(), "not_found");
    open("https://blog.example/ferry").unwrap();
    let opened = setup.opened.lock().unwrap().clone();
    assert_eq!(opened, ["https://blog.example/ferry"]);
}

/// An item with an episode at this address.
fn episode(title: &str, link: &str, text: &str, address: &str) -> String {
    let enclosure = format!(r#"<enclosure url="{address}" type="audio/mpeg"/></item>"#);
    item(title, link, text).replace("</item>", &enclosure)
}

/// The address may hold the token of somebody who pays, so not even the UI sees it.
#[test]
fn the_ui_never_gets_the_address_of_an_episode() {
    let setup = Setup::new();
    let address = "https://cdn.example/1.mp3?token=secret";
    let of = |title: &str, link: &str, text: &str| episode(title, link, text, address);
    setup.add("/feed", &rss("Pier", &of("Light", "", "The notes.")));
    let article = setup.article("Light");
    let shown = open(&setup, &article);
    let hash = shown["episode"]["hash"].as_str().unwrap();
    assert_eq!(hash.len(), 8);
    let expected = json!({ "hash": hash, "seconds": null, "position": 0 });
    assert_eq!(shown["episode"], expected);
    assert!(!shown.to_string().contains("cdn.example"), "{shown}");
    assert!(!shown.to_string().contains("secret"), "{shown}");

    // Feeds give it in other places too.
    let guid = format!("<guid>{address}</guid></item>");
    let notes = format!("The notes. <audio src='{address}'></audio>");
    let items = [
        of("Link", address, "The notes."),
        of("Guid", "", "The notes.").replace("</item>", &guid),
        of("Player", "", &notes),
    ];
    setup.add("/others", &rss("Others", &items.concat()));
    for title in ["Link", "Guid", "Player"] {
        let article = setup.article(title);
        let shown = open(&setup, &article);
        assert!(shown["episode"]["hash"].is_string(), "{shown}");
        assert_eq!(shown["url"], json!(null), "{title}");
        assert!(!shown.to_string().contains("secret"), "{shown}");
        let opened = setup.call("open_original", json!({ "id": article }));
        assert_eq!(opened, Err(json!("not_found")), "{title}");
        if title == "Player" {
            assert_eq!(shown["media"], json!([hash]));
            assert!(
                shown["blocks"].to_string().contains(r#"{"Audio":{}}"#),
                "{shown}"
            );
        }
    }
    // What the feed writes into its text is for the reader.
    let link = format!("<a href='{address}'>Download</a>");
    setup.add("/link", &rss("Text", &of("Text", "", &link)));
    let shown = open(&setup, &setup.article("Text"));
    assert_eq!(shown["links"], json!([address]));
}

#[test]
fn an_episode_goes_on_where_it_was_left() {
    let setup = Setup::new();
    let feed = rss(
        "Pier",
        &episode("Light", "", "The notes.", "https://cdn.example/1.mp3"),
    );
    setup.add("/feed", &feed);
    let article = setup.article("Light");
    let before = setup.changes();
    // The player gives fractions, and may be wrong about an episode without an end.
    for (seconds, kept) in [
        (json!(754.9), 754),
        (json!(12), 12),
        (json!(-3.5), 0),
        (json!(1e300), u32::MAX),
        (json!(7), 7),
    ] {
        let args = json!({ "articleId": article, "seconds": seconds });
        assert_eq!(setup.call("save_position", args), Ok(json!(null)));
        assert_eq!(open(&setup, &article)["episode"]["position"], kept);
    }
    let nonsense = json!({ "articleId": article, "seconds": "x" });
    assert!(setup.call("save_position", nonsense).is_err());
    // It is saved every few seconds, and nothing in a list depends on it.
    assert_eq!(setup.changes(), before);
    let setup = setup.restart();
    assert_eq!(open(&setup, &article)["episode"]["position"], 7);
}
