//! Lists of feeds in and out, with files of other readers and hostile ones.

use std::fmt::Write;
use std::time::{Duration, Instant};

use feedstone_core::fetch::{FetchError, Fetcher, Request};
use feedstone_core::opml::{Import, MAX_FILE, OpmlError, read, write};
use feedstone_core::store::{NewFeed, Outline};
use url::Url;

const SITE: &str = "https://a.example/";

fn url(link: &str) -> Url {
    Url::parse(link).unwrap()
}

fn feed(name: &str, link: &str) -> Outline {
    Outline::Feed(NewFeed {
        url: url(link),
        name: (!name.is_empty()).then(|| name.to_string()),
        site: None,
    })
}

fn folder(name: &str, children: Vec<Outline>) -> Outline {
    Outline::Folder {
        name: name.to_string(),
        children,
    }
}

/// A file with this in its body.
fn file(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
        <opml version="2.0"><head><title>Feeds</title></head><body>{body}</body></opml>"#
    )
}

fn import(body: &str) -> Import {
    read(file(body).as_bytes()).unwrap()
}

/// What a file holds when nothing in it is left out.
fn outlines(body: &str) -> Vec<Outline> {
    let import = import(body);
    assert_eq!(import.skipped, 0);
    import.outlines
}

/// The names in a list, each folder with what it holds.
fn names(outlines: &[Outline]) -> String {
    let names = outlines.iter().map(|outline| match outline {
        Outline::Folder { name, children } => format!("{name}({})", names(children)),
        Outline::Feed(feed) => feed.name.clone().unwrap_or_default(),
    });
    names.collect::<Vec<_>>().join(" ")
}

fn addresses(outlines: &[Outline]) -> Vec<String> {
    let addresses = outlines.iter().flat_map(|outline| match outline {
        Outline::Folder { children, .. } => addresses(children),
        Outline::Feed(feed) => vec![feed.url.to_string()],
    });
    addresses.collect()
}

fn line(name: &str) -> String {
    format!(r#"<outline text="{name}" xmlUrl="https://{name}.example/feed"/>"#)
}

/// Alone, each of these takes well under a second. The limit is high because the computer may be busy,
/// and what it guards against takes much longer.
fn quickly<T>(run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = run();
    let took = start.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
    result
}

// Files of other readers.

#[test]
fn folders_and_feeds_keep_their_tree_order_and_names() {
    let read = outlines(
        r#"
        <outline type="rss" text="One" title="One" xmlUrl="https://one.example/feed" htmlUrl="https://one.example/"/>
        <outline text="News" title="News">
            <outline type="rss" text="Two" xmlUrl="https://two.example/feed"/>
            <outline text="Local">
                <outline type="rss" text="Three" xmlUrl="https://three.example/feed"/>
            </outline>
            <outline type="rss" text="Four" xmlUrl="https://four.example/feed"/>
        </outline>
        <outline type="rss" text="Five" xmlUrl="https://five.example/feed"/>"#,
    );
    let one = Outline::Feed(NewFeed {
        url: url("https://one.example/feed"),
        name: Some("One".to_string()),
        site: Some(url("https://one.example/")),
    });
    let local = folder("Local", vec![feed("Three", "https://three.example/feed")]);
    let news = vec![
        feed("Two", "https://two.example/feed"),
        local,
        feed("Four", "https://four.example/feed"),
    ];
    let five = feed("Five", "https://five.example/feed");
    assert_eq!(read, [one, folder("News", news), five]);
}

#[test]
fn a_title_wins_over_the_text_unless_it_is_blank() {
    let read = outlines(
        r#"<outline title="Title" text="Text" xmlUrl="https://a.example/1"/>
        <outline title=" " text="Text" xmlUrl="https://a.example/2"/>
        <outline xmlUrl="https://a.example/3"/>
        <outline text="Text" title="Title"><outline text="" xmlUrl="https://a.example/4"/></outline>"#,
    );
    let expected = [
        feed("Title", "https://a.example/1"),
        feed("Text", "https://a.example/2"),
        feed("", "https://a.example/3"),
        folder("Title", vec![feed("", "https://a.example/4")]),
    ];
    assert_eq!(read, expected);
}

#[test]
fn names_of_tags_and_attributes_may_be_in_any_case() {
    let file = r#"<OPML><Body><Outline TEXT="A" XMLURL="https://a.example/1"/>
        <outline Text="B" xmlurl="https://a.example/2"/></Body></OPML>"#;
    assert_eq!(names(&read(file.as_bytes()).unwrap().outlines), "A B");
}

#[test]
fn folders_may_be_empty_nameless_or_share_a_name() {
    let read = outlines(
        r#"<outline text="Empty"/><outline text="Same"></outline>
        <outline text="Same"><outline text="A" xmlUrl="https://a.example/"/></outline>
        <outline><outline text="B" xmlUrl="https://b.example/"/></outline>
        <outline text="No address" xmlUrl=""/>"#,
    );
    assert_eq!(names(&read), "Empty() Same() Same(A) (B) No address()");
}

#[test]
fn a_feed_in_two_folders_is_in_both_with_its_first_name() {
    let read = outlines(
        r#"<outline text="F"><outline xmlUrl="https://a.example/"/></outline>
        <outline text="G"><outline text="First" xmlUrl="https://a.example/"/></outline>
        <outline text="H"><outline text="Second" xmlUrl="https://a.example/"/></outline>"#,
    );
    assert_eq!(names(&read), "F(First) G(First) H(First)");
}

#[test]
fn a_feed_twice_in_one_folder_is_there_once() {
    let twice = format!("{}{}{}", line("a"), line("b"), line("a"));
    let read = outlines(&format!("{twice}<outline text=\"F\">{twice}</outline>"));
    assert_eq!(names(&read), "a b F(a b)");
}

#[test]
fn what_is_inside_a_feed_moves_behind_it() {
    let read = outlines(&format!(
        r#"<outline text="F"><outline text="A" xmlUrl="https://a.example/">
            {}<outline text="G">{}</outline>{}</outline>{}</outline>{}"#,
        line("b"),
        line("c"),
        line("d"),
        line("e"),
        line("f"),
    ));
    assert_eq!(names(&read), "F(A b G(c) d e) f");
}

#[test]
fn links_and_other_content_are_left_out() {
    let import = import(&format!(
        r#"<!-- <outline text="No"/> --><note>Text &amp; more &nbsp; & this</note>
        <outline text="Link" type="link" url="https://a.example/page"/>
        <outline text="Page" htmlUrl="https://a.example/"/>
        <outline text="F" category="/x" isOpen="true">{}<![CDATA[<outline text="No"/>]]></outline>"#,
        line("a")
    ));
    assert_eq!(names(&import.outlines), "F(a)");
    assert_eq!(import.skipped, 2);
}

#[test]
fn every_address_stays_as_the_file_has_it() {
    let links = [
        "https://bsky.app/profile/did:plc:abc/rss",
        "https://any.example/@name.rss",
        "https://any.example/tags/rust.rss",
        "https://github.com/o/r/releases.atom",
        "https://github.com/o/r/commits/main.atom",
        "https://name.substack.com/feed",
        "https://api.substack.com/feed/podcast/1/private/0a1b2c.rss",
        "https://medium.com/feed/@ev",
        "https://www.youtube.com/feeds/videos.xml?channel_id=UC123",
        "https://user:pass@paid.example/feed?token=a&b=%20c",
        "http://old.example/feed/",
        // Links to pages, not feeds: the file calls them feeds, so they are asked as they are.
        "https://github.com/o/r",
        "https://any.example/@name",
    ];
    let body = links.iter().fold(String::new(), |mut body, link| {
        let link = link.replace('&', "&amp;");
        write!(body, r#"<outline text="x" xmlUrl="{link}"/>"#).unwrap();
        body
    });
    assert_eq!(addresses(&outlines(&body)), links);
}

#[test]
fn an_unescaped_ampersand_is_only_a_character() {
    let read = outlines(r#"<outline text="A & B &c" xmlUrl="https://a.example/?a=1&b=2"/>"#);
    assert_eq!(read, [feed("A & B &c", "https://a.example/?a=1&b=2")]);
}

#[test]
fn a_site_gives_no_secret_of_its_feed() {
    let read = outlines(
        r#"<outline xmlUrl="https://u:p@a.example/feed?key=1" htmlUrl="https://a.example/feed?key=1"/>
        <outline xmlUrl="https://u:p@b.example/feed" htmlUrl="https://u:p@b.example/"/>
        <outline xmlUrl="https://c.example/feed" htmlUrl="javascript:alert(1)"/>"#,
    );
    let sites = read.iter().map(|outline| match outline {
        Outline::Feed(feed) => feed.site.clone().map(String::from),
        Outline::Folder { .. } => panic!("no folder is expected"),
    });
    let expected = [None, Some("https://b.example/".to_string()), None];
    assert_eq!(sites.collect::<Vec<_>>(), expected);
}

#[test]
fn files_in_other_encodings_are_read() {
    let text = r#"<opml><body><outline text="Año" xmlUrl="https://a.example/"/></body></opml>"#;
    let latin = |text: &str| -> Vec<u8> { text.chars().map(|c| c as u8).collect() };
    let declared = |name: &str| format!(r#"<?xml version="1.0" encoding="{name}"?>{text}"#);
    let utf16 = |text: &str, bytes: fn(u16) -> [u8; 2]| -> Vec<u8> {
        text.encode_utf16().flat_map(bytes).collect()
    };
    let with_mark = format!("\u{feff}{}", declared("utf-16"));
    let files = [
        latin(&declared("windows-1252")),
        latin(&declared("ISO-8859-1")),
        latin(text),
        format!("\u{feff}{text}").into_bytes(),
        utf16(&with_mark, u16::to_le_bytes),
        utf16(&with_mark, u16::to_be_bytes),
        utf16(&declared("utf-16"), u16::to_le_bytes),
        utf16(&declared("utf-16"), u16::to_be_bytes),
    ];
    for (at, file) in files.iter().enumerate() {
        let read = read(file).unwrap().outlines;
        assert_eq!(read, [feed("Año", "https://a.example/")], "file {at}");
    }
}

// Secrets, and names that hide something.

/// The name that a feed gets in the app.
fn name_of(name: &str, link: &str) -> Option<String> {
    let escaped = |text: &str| text.replace('&', "&amp;");
    let (name, link) = (escaped(name), escaped(link));
    let read = outlines(&format!(r#"<outline text="{name}" xmlUrl="{link}"/>"#));
    match &read[..] {
        [Outline::Feed(feed)] => feed.name.clone(),
        other => panic!("one feed is expected, got {}", names(other)),
    }
}

#[test]
fn the_address_of_a_feed_is_not_its_name() {
    let link = "https://u:p@a.example/f/?id=S3CRET&b=1";
    let same = [
        link,
        "https://a.example/f?id=S3CRET&b=1",
        "http://a.example/f/?id=S3CRET&b=1#x",
        " HTTPS://A.example:443/x/../f?id=S3CRET&b=1 ",
        "a.example/f/?id=S3CRET&b=1",
        "u:p@a.example/f?id=S3CRET&b=1",
        "//a.example/f?id=S3CRET&b=1",
        "feed:https://a.example/f?id=S3CRET&b=1",
        "Feed://a.example/f?id=S3CRET&b=1",
        "ht&#x200b;tps://a.example/f?id=S3CRET&b=1",
    ];
    for name in same {
        let name = name.replace("&#x200b;", "\u{200b}");
        assert_eq!(name_of(&name, link), None, "{name}");
    }
    // Neither when the limit makes it one.
    let long = format!("https://a.example/{}", "a".repeat(482));
    assert_eq!(name_of(&format!("{long}bc"), &long), None);
}

#[test]
fn another_address_is_a_name_only_without_a_secret() {
    let name = |name: &str| name_of(name, "https://a.example/feed");
    let long = format!("https://b.example/?token={}", "x".repeat(3_000));
    let secrets = [
        "https://u:p@b.example/",
        "https://b.example/feed?token=S3CRET",
        "https://b.example/private/x",
        "feed://b.example/feed?apikey=S3CRET",
        &long,
    ];
    for secret in secrets {
        assert_eq!(name(secret), None, "{secret}");
    }
    let others = [
        "https://b.example/",
        "a.example",
        "Rust: the blog",
        "me@home",
        "AC/DC",
        "Work/Private",
        "@name",
    ];
    for other in others {
        assert_eq!(name(other).as_deref(), Some(other));
    }
}

#[test]
fn a_secret_name_gives_way_to_the_next_one() {
    let read = outlines(
        r#"<outline title="https://a.example/1" text="Text" xmlUrl="https://a.example/1"/>
        <outline text="F"><outline text="https://a.example/2" xmlUrl="https://a.example/2"/>
        <outline text="G"><outline text="Two" xmlUrl="https://a.example/2"/></outline></outline>
        <outline text="https://u:p@b.example/"/>"#,
    );
    assert_eq!(names(&read), "Text F(Two G(Two)) ()");
}

#[test]
fn characters_that_hide_or_reorder_text_are_removed() {
    let read = outlines(
        r#"<outline text="&#x202e;gpj.exe" xmlUrl="https://a.example/1"/>
        <outline title="&#x200b;&#x2066;" text="Text" xmlUrl="https://a.example/2"/>
        <outline text="&#x200b;" xmlUrl="https://a.example/3"/>
        <outline text="&#x200d;&#x301; &#x2800;" xmlUrl="https://a.example/4"/>
        <outline text="A&#xad;B&#x200f;"><outline text="می&#x200c;خواهم 👩&#x200d;💻"/></outline>"#,
    );
    let expected = [
        feed("gpj.exe", "https://a.example/1"),
        feed("Text", "https://a.example/2"),
        feed("", "https://a.example/3"),
        feed("", "https://a.example/4"),
        folder("AB", vec![folder("می\u{200c}خواهم 👩\u{200d}💻", vec![])]),
    ];
    assert_eq!(read, expected);
    let written = write(&[folder("a\u{202e}b", vec![])]);
    assert!(written.contains(r#"text="ab""#), "{written}");
}

/// Anybody can see the ID of a channel, though it looks like a token.
#[test]
fn the_page_of_a_channel_is_a_site() {
    let channel = "https://www.youtube.com/channel/UCfVoYvY8BfTDeF63JQmQJvg";
    let feed = "https://www.youtube.com/feeds/videos.xml?channel_id=UCfVoYvY8BfTDeF63JQmQJvg";
    assert_eq!(site_of(feed, &[channel]).as_deref(), Some(channel));
}

/// The site that a feed gets when the file names these, in this order.
fn site_of(link: &str, sites: &[&str]) -> Option<String> {
    let line = |site: &&str| format!(r#"<outline xmlUrl="{link}" htmlUrl="{site}"/>"#);
    let body: String = sites.iter().map(line).collect();
    match &outlines(&body)[..] {
        [Outline::Feed(feed)] => feed.site.clone().map(String::from),
        other => panic!("one feed is expected, got {}", names(other)),
    }
}

#[test]
fn a_site_that_looks_private_is_left_out() {
    let link = "https://a.example/f?token=S3CRET";
    for site in [
        "http://a.example/f?token=S3CRET",
        "https://a.example/f/?token=S3CRET",
        "https://a.example/?token=S3CRET",
        "https://u:p@a.example/private/x",
    ] {
        assert_eq!(site_of(link, &[site]), None, "{site}");
    }
    let own = "https://a.example/f?id=S3CRET";
    assert_eq!(site_of(own, &["http://a.example/f/?id=S3CRET"]), None);
}

#[test]
fn the_first_usable_site_of_a_feed_wins() {
    let link = "https://a.example/feed";
    let sites = [link, "https://a.example/one", "https://a.example/two"];
    let site = site_of(link, &sites);
    assert_eq!(site.as_deref(), Some("https://a.example/one"));
}

// Limits and hostile files.

#[test]
fn entities_of_the_file_are_never_resolved() {
    let mut types = String::from(r#"<!ENTITY e0 "BOOM"><!ENTITY x SYSTEM "file:///etc/passwd">"#);
    for level in 1..=10 {
        let inside = format!("&e{};", level - 1).repeat(10);
        write!(types, r#"<!ENTITY e{level} "{inside}">"#).unwrap();
    }
    let file = format!(
        r#"<?xml version="1.0"?><!DOCTYPE opml [{types}]><opml><body>&e10;&x;
        <outline text="A &e10;" title="" xmlUrl="https://a.example/"/>
        <outline text="B &x;" xmlUrl="https://b.example/"/></body></opml>"#
    );
    let import = quickly(|| read(file.as_bytes())).unwrap();
    assert_eq!(names(&import.outlines), "A &e10; B &x;");
}

#[test]
fn endless_nesting_ends_with_what_came_before() {
    let deep = r#"<outline text="F">"#.repeat(100_000);
    let import = quickly(|| import(&format!("{}{deep}", line("a"))));
    let expected = format!("a {}F(){}", "F(".repeat(31), ")".repeat(31));
    assert_eq!(names(&import.outlines), expected);
    assert_eq!(import.skipped, 100_000 - 32);
}

#[test]
fn endless_nesting_of_feeds_is_no_slower() {
    let deep: String = (0..60_000)
        .map(|at| format!(r#"<outline xmlUrl="https://a.example/{at}">"#))
        .collect();
    let import = quickly(|| import(&deep));
    assert_eq!(import.outlines.len(), 5_000);
    assert_eq!(import.skipped, 55_000);
}

#[test]
fn a_folder_that_is_too_deep_is_left_out_with_what_it_holds() {
    let start: String = (1..=32).map(|_| r#"<outline text="F">"#).collect();
    let body = format!(
        "{start}{}<outline text=\"Deep\">{}<outline>{}</outline></outline>{}{}{}",
        line("a"),
        line("b"),
        line("c"),
        line("d"),
        "</outline>".repeat(32),
        line("e"),
    );
    let import = import(&body);
    let expected = format!("{}a d{} e", "F(".repeat(32), ")".repeat(32));
    assert_eq!(names(&import.outlines), expected);
    assert_eq!(import.skipped, 4);
}

#[test]
fn a_tag_with_too_many_attributes_is_left_out() {
    let many = (0..100_000).fold(String::new(), |mut many, at| {
        write!(many, " a{at}=\"\"").unwrap();
        many
    });
    let body = format!(
        r#"{}<outline text="Big" xmlUrl="https://big.example/"{many}>{}</outline>{}"#,
        line("a"),
        line("b"),
        line("c")
    );
    let import = quickly(|| import(&body));
    assert_eq!(names(&import.outlines), "a b c");
    assert_eq!(import.skipped, 1);
}

#[test]
fn a_name_full_of_ampersands_is_no_slower() {
    // Just below the limit of one tag. It is slow when each `&` looks for its end in all the rest.
    let tag = format!(r#"<outline text="{}"/>"#, "&".repeat(19_000));
    quickly(|| import(&tag.repeat(50)));
}

#[test]
fn a_file_cut_in_the_middle_gives_what_came_before() {
    let body = format!(
        r#"{}<outline text="F">{}<outline text="Cut" xmlUrl="https://cut.exa"#,
        line("a"),
        line("b")
    );
    let file = format!("<opml><body>{body}");
    let import = read(file.as_bytes()).unwrap();
    assert_eq!(names(&import.outlines), "a F(b)");
    assert_eq!(import.skipped, 1);
}

#[test]
fn closing_tags_that_do_not_match_do_no_harm() {
    let body = format!(
        r#"</outline>{}<outline text="F">{}</x></outline></outline>{}"#,
        line("a"),
        line("b"),
        line("c")
    );
    assert_eq!(names(&outlines(&body)), "a F(b) c");
}

#[test]
fn only_addresses_of_the_web_are_added() {
    let bad = [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "feed:https://a.example/",
        "feed://a.example/",
        "data:text/xml,x",
        "a.example/feed",
        "https://",
    ];
    let body = bad.map(|link| format!(r#"<outline text="Bad" xmlUrl="{link}"/>"#));
    let import = import(&(body.concat() + &line("a")));
    assert_eq!(names(&import.outlines), "a");
    assert_eq!(import.skipped, 7);
}

#[tokio::test]
async fn a_private_address_is_added_but_not_fetched() {
    let read = outlines(r#"<outline text="Router" xmlUrl="http://192.168.1.1/feed"/>"#);
    assert_eq!(read, [feed("Router", "http://192.168.1.1/feed")]);
    let request = Request {
        url: url("http://192.168.1.1/feed"),
        max_bytes: 1_000,
        etag: None,
        last_modified: None,
        read: None,
    };
    let answer = Fetcher::new(Default::default()).get(request).await;
    assert_eq!(answer.err(), Some(FetchError::BlockedAddress));
}

#[test]
fn markup_in_a_name_stays_text() {
    let read = outlines(
        r#"<outline text="&lt;img src=x onerror=alert(1)&gt;" xmlUrl="https://a.example/"/>
        <outline text="<b>&#60;i&#x3e;"/>"#,
    );
    assert_eq!(names(&read), "<img src=x onerror=alert(1)> <b><i>()");
}

#[test]
fn other_files_are_not_opml() {
    let others = [
        "",
        "   ",
        "feeds",
        "<!DOCTYPE html><html><body><outline text=\"A\"/></body></html>",
        "<html><opml><body/></opml></html>",
        r#"{"feeds": ["https://a.example/"]}"#,
        r#"{"feeds": "<opml><body/></opml>"}"#,
        r#"<rss version="2.0"><channel><title>A</title></channel></rss>"#,
        "%PDF-1.7 <opml>",
        "<opml",
    ];
    for other in others {
        assert_eq!(read(other.as_bytes()), Err(OpmlError::NotOpml), "{other}");
    }
    let binary: Vec<u8> = (0..=255).cycle().take(10_000).collect();
    assert_eq!(read(&binary), Err(OpmlError::NotOpml));
    assert_eq!(names(&read(b"<opml/>").unwrap().outlines), "");
}

#[test]
fn a_file_above_the_limit_is_refused() {
    let mut large = file(&line("a")).into_bytes();
    large.resize(MAX_FILE, b' ');
    assert!(read(&large).is_ok());
    large.push(b' ');
    assert_eq!(read(&large), Err(OpmlError::TooLarge));
}

#[test]
fn outlines_and_feeds_above_the_limit_are_counted() {
    let folders = quickly(|| import(&r#"<outline text="F"/>"#.repeat(20_010)));
    assert_eq!((folders.outlines.len(), folders.skipped), (20_000, 10));

    let mut body: String = (0..5_001).map(|at| line(&format!("f{at}"))).collect();
    write!(
        body,
        r#"<outline text="F">{}{}</outline>"#,
        line("f1"),
        line("new")
    )
    .unwrap();
    let feeds = quickly(|| import(&body));
    // One that is known already is no further feed.
    assert_eq!(names(&feeds.outlines[5_000..]), "F(f1)");
    assert_eq!(feeds.skipped, 2);
}

/// Checks that a file is written within the limits, and is read back equal.
fn round_trip(import: &Import) {
    let written = quickly(|| write(&import.outlines));
    assert!(written.len() <= MAX_FILE, "{}", written.len());
    let again = quickly(|| read(written.as_bytes())).unwrap();
    assert_eq!(again.skipped, 0);
    assert!(again.outlines == import.outlines, "the lists differ");
}

#[test]
fn what_was_read_can_be_written_and_read_again() {
    let start = r#"<outline text="F">"#;
    let long = "&amp;".repeat(2_000);
    let named = |name: &str| {
        let link = "https://a.example/";
        let first = format!(r#"<outline text='{name}' xmlUrl="{link}" htmlUrl="{link}?{long}"/>"#);
        let place = format!(r#"{start}<outline xmlUrl="{link}"/></outline>"#);
        first + &place.repeat(9_999)
    };
    // One feed in many places, with texts that grow when they are written.
    for name in [r#"""#, "🦀", "a"] {
        let import = quickly(|| import(&named(&name.repeat(500))));
        assert!(import.outlines.len() > 100);
        // The feed and the folders that did not fit.
        assert_eq!(import.outlines.len() + import.skipped as usize, 10_001);
        round_trip(&import);
    }
    // Different feeds, whose addresses grow when they are read.
    let many: String = (0..5_000)
        .map(|at| {
            format!(
                r#"<outline xmlUrl="https://a.example/{at}{}"/>"#,
                "é".repeat(330)
            )
        })
        .collect();
    let import = quickly(|| import(&many));
    assert_eq!(import.outlines.len() + import.skipped as usize, 5_000);
    assert!(import.skipped > 0);
    round_trip(&import);
}

#[test]
fn a_tag_that_would_be_too_long_to_read_loses_its_site() {
    let long = "&".repeat(2_000);
    let import = import(&format!(
        r#"<outline text='{}' xmlUrl="https://a.example/?{long}" htmlUrl="https://b.example/?{long}"/>"#,
        "\"".repeat(500)
    ));
    assert_eq!((import.outlines.len(), import.skipped), (1, 0));
    round_trip(&import);
}

#[test]
fn a_feed_that_is_left_out_counts_once() {
    let mut body: String = (0..5_000).map(|at| line(&format!("f{at}"))).collect();
    let more = format!("<outline text=\"F\">{}</outline>", line("new"));
    write!(body, "{more}{more}{more}").unwrap();
    assert_eq!(import(&body).skipped, 1);

    let start = r#"<outline text="F">"#.repeat(33);
    let deep = format!("{start}{0}<outline>{0}</outline>", line("a"));
    // The folder at level 33, the one in it, and the feed.
    assert_eq!(import(&deep).skipped, 3);
}

#[test]
fn outlines_that_cannot_be_read_are_counted() {
    let import = import(&format!(
        r#"<outline text=A xmlUrl=https://a.example/1 />
        <outline text="F" x=1>{}</outline><outline text="B" x=1 xmlUrl="https://b.example/"/>"#,
        line("a")
    ));
    assert_eq!(names(&import.outlines), "F(a) B");
    assert_eq!(import.skipped, 1);
}

#[test]
fn a_file_cut_between_two_tags_is_noticed() {
    let cut = format!(
        r#"<opml><body>{}<outline text="F">{}"#,
        line("a"),
        line("b")
    );
    for (file, skipped) in [
        (cut.clone(), 1),
        (format!("{cut}</outline></body></opml>\n"), 0),
    ] {
        let import = read(file.as_bytes()).unwrap();
        assert_eq!(names(&import.outlines), "a F(b)");
        assert_eq!(import.skipped, skipped);
    }
}

#[test]
fn long_addresses_are_not_even_parsed() {
    let link = format!("https://{}", "é.".repeat(6_000));
    let body = format!(r#"<outline text="A" xmlUrl="{link}"/>"#).repeat(270);
    assert_eq!(quickly(|| import(&body)).skipped, 270);
    // It would be short once it is parsed.
    let link = format!("https://a.example/{}", "x/../".repeat(500));
    let import = import(&format!(r#"<outline text="A" xmlUrl="{link}"/>"#));
    assert_eq!(import.skipped, 1);
    // This one is short until then: each letter becomes six.
    let link = format!("https://a.example/{}", "é".repeat(400));
    let import = self::import(&format!(r#"<outline text="A" xmlUrl="{link}"/>"#));
    assert_eq!(import.skipped, 1);
    // Escapes do not count, and neither do spaces around it.
    let link = format!("https://a.example/?{}", "&amp;".repeat(2_000));
    let read = outlines(&format!(r#"<outline xmlUrl=" {link} "/>"#));
    assert_eq!(addresses(&read), [link.replace("&amp;", "&")]);
}

#[test]
fn long_addresses_are_left_out_and_long_names_are_cut() {
    let link = |length: usize| format!("{SITE}{}", "a".repeat(length - SITE.len()));
    let name = "ñ".repeat(501);
    let import = import(&format!(
        r#"<outline text="{name}" xmlUrl="{}" htmlUrl="{}"/>
        <outline text="Long" xmlUrl="{}"/><outline text="{name}"/>"#,
        link(2_048),
        link(2_049),
        link(2_049)
    ));
    let cut = "ñ".repeat(500);
    let expected = [feed(&cut, &link(2_048)), folder(&cut, vec![])];
    assert_eq!(import.outlines, expected);
    assert_eq!(import.skipped, 1);
}

#[test]
fn control_characters_in_names_become_spaces() {
    let read = outlines(
        "<outline text=\"a\u{1}b\nc\td&#1;e&#10;f&#xFFFE;g\u{fffe}h\u{ffff}i\u{85}j&#0;\"/>",
    );
    assert_eq!(names(&read), "a b c d e f g h i j&#0;()");
}

// Writing.

/// Every kind of outline, with names that XML could confuse.
fn hard_tree() -> Vec<Outline> {
    let name = r#""A" & <b> 'c' > &amp; ]]> العربية 🦀  two "#;
    let with_site = Outline::Feed(NewFeed {
        url: url("https://user:pass@a.example/feed?a=1&b='2'&quot;"),
        name: Some(name.to_string()),
        site: Some(url("https://a.example/?a=1&lt;=2")),
    });
    let mut tree = vec![with_site.clone(), feed("", "https://b.example/")];
    for level in 0..32 {
        let deeper = folder(&format!("{name}{level}"), tree);
        tree = vec![folder("", vec![]), deeper, with_site.clone()];
    }
    tree
}

#[test]
fn what_was_written_is_read_back_equal() {
    let tree = hard_tree();
    let written = write(&tree);
    let import = read(written.as_bytes()).unwrap();
    assert_eq!(import.outlines, tree);
    assert_eq!(import.skipped, 0);
    assert_eq!(write(&tree), written);
    assert_eq!(write(&import.outlines), written);
}

#[test]
fn an_empty_list_is_a_file_too() {
    assert_eq!(read(write(&[]).as_bytes()).unwrap().outlines, []);
}

#[test]
fn a_written_file_has_what_other_readers_need() {
    let feed = Outline::Feed(NewFeed {
        url: url("https://a.example/feed"),
        name: Some("A".to_string()),
        site: Some(url(SITE)),
    });
    let expected = r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <head>
    <title>feedstone</title>
  </head>
  <body>
    <outline text="F" title="F">
      <outline type="rss" text="A" title="A" xmlUrl="https://a.example/feed" htmlUrl="https://a.example/"/>
    </outline>
    <outline text="Empty" title="Empty"/>
  </body>
</opml>
"#;
    let written = write(&[folder("F", vec![feed]), folder("Empty", vec![])]);
    assert_eq!(written, expected);
}

#[test]
fn control_characters_are_never_written() {
    let name = "a\u{1}b\nc\u{fffe}d\u{85}e\r\n";
    let written = write(&[
        folder(name, vec![feed(name, "https://a.example/")]),
        feed("\u{1}", "https://b.example/"),
    ]);
    let is_bad = |c: char| (c.is_control() && c != '\n') || matches!(c, '\u{fffe}' | '\u{ffff}');
    assert!(!written.contains(is_bad), "{written:?}");
    let read = read(written.as_bytes()).unwrap().outlines;
    assert_eq!(names(&read), "a b c d e  (a b c d e  ) ");
}

#[test]
fn no_message_holds_an_address() {
    let import = import(r#"<outline text="A" xmlUrl="https://a.example/secret"/>"#);
    assert!(!format!("{import:?}").contains("secret"));
    for error in [OpmlError::NotOpml, OpmlError::TooLarge] {
        assert!(!format!("{error} {error:?}").contains("http"));
    }
}
