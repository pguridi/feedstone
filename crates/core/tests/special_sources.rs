//! arXiv, Hacker News and podcasts, with friendly and hostile answers.

use std::time::Duration;

use feedstone_core::blocks::plain_text;
use feedstone_core::extract::metadata::Sourced;
use feedstone_core::fetch::{Request, Response};
use feedstone_core::sources::{
    Arxiv, HackerNews, MAX_MORE, ParsedFeed, ParsedItem, Resolution, Source, Sources,
};
use url::Url;

fn url(link: &str) -> Url {
    Url::parse(link).unwrap()
}

fn response(from: &str, body: &str) -> Response {
    Response {
        final_url: url(from),
        status: 200,
        content_type: None,
        body: body.to_string(),
        etag: None,
        last_modified: None,
        retry_after: None,
    }
}

/// The feed that a source gives for a link.
fn feed_of(source: &dyn Source, link: &str) -> Option<String> {
    source.resolve(&url(link)).map(|found| match found {
        Resolution::Feed(feed) => feed.into(),
        Resolution::Ask(_) => panic!("{link} asks"),
    })
}

/// The address and the limit of a request.
fn asked(request: &Request) -> (&str, usize) {
    (request.url.as_str(), request.max_bytes)
}

fn text(item: &ParsedItem) -> String {
    plain_text(&item.blocks)
}

fn description(item: &ParsedItem) -> Option<&str> {
    let description = item.metadata.description.as_ref();
    description.map(|Sourced { value, .. }| value.as_str())
}

fn keys(feed: &ParsedFeed) -> Vec<&str> {
    feed.items.iter().map(|item| item.key.as_str()).collect()
}

// arXiv

const PAPERS: &str = "https://rss.arxiv.org/rss/cs.CL";

fn papers(items: &str) -> ParsedFeed {
    let body = format!(
        r#"<rss xmlns:arxiv="http://arxiv.org/schemas/atom" xmlns:dc="http://purl.org/dc/elements/1.1/" version="2.0">
            <channel><title>cs.CL updates on arXiv.org</title>
            <link>http://rss.arxiv.org/rss/cs.CL</link>{items}</channel></rss>"#
    );
    Arxiv.parse(&response(PAPERS, &body)).unwrap()
}

/// A paper as arXiv writes it.
fn paper(id: &str, kind: &str) -> String {
    format!(
        "<item><title>Paper {id}</title><link>https://arxiv.org/abs/{id}</link>
         <description>arXiv:{id} Announce Type: {kind} \nAbstract: We study &lt;b&gt;words&lt;/b&gt; and what they do.</description>
         <guid isPermaLink=\"false\">oai:arXiv.org:{id}</guid><category>cs.CL</category>
         <arxiv:announce_type>{kind}</arxiv:announce_type><dc:creator>Ada L., Alan T.</dc:creator></item>"
    )
}

#[test]
fn the_list_of_an_arxiv_category_leads_to_its_feed() {
    for (link, category) in [
        ("https://arxiv.org/list/cs.CL/recent", "cs.CL"),
        ("https://arxiv.org/list/cs.CL/new", "cs.CL"),
        (
            "http://www.arxiv.org/list/astro-ph.GA/recent?skip=5&show=25",
            "astro-ph.GA",
        ),
        ("https://arxiv.org/list/hep-th", "hep-th"),
    ] {
        let feed = format!("https://rss.arxiv.org/rss/{category}");
        assert_eq!(feed_of(&Arxiv, link), Some(feed.clone()), "{link}");
        assert_eq!(Sources::built_in().of(&url(&feed)).id(), "arxiv");
    }
    for link in [
        "https://arxiv.org/abs/2203.01250",
        "https://arxiv.org/",
        "https://arxiv.org/list",
        "https://arxiv.org/list//recent",
        "https://arxiv.org/list/..%2f..%2fx/recent",
        "https://arxiv.org.evil.example/list/cs.CL/recent",
        "https://site.example/list/cs.CL/recent",
        // Already a feed.
        PAPERS,
    ] {
        assert_eq!(feed_of(&Arxiv, link), None, "{link}");
    }
}

#[test]
fn every_feed_of_arxiv_waits_three_seconds() {
    assert_eq!(Arxiv.gap(), Duration::from_secs(3));
    for feed in [
        PAPERS,
        "https://rss.arxiv.org/atom/cs.CL",
        "http://export.arxiv.org/rss/cs.CL",
        "http://arxiv.org/rss/cs.CL",
    ] {
        assert!(Arxiv.reads(&url(feed)), "{feed}");
    }
    for feed in [
        "https://notarxiv.org/rss/cs.CL",
        "https://arxiv.org.evil.example/rss/cs.CL",
    ] {
        assert!(!Arxiv.reads(&url(feed)), "{feed}");
    }
}

#[test]
fn all_versions_of_a_paper_are_one_item() {
    for (id, key) in [
        ("2203.01250v1", "arxiv:2203.01250"),
        ("2203.01250v3", "arxiv:2203.01250"),
        ("2203.01250", "arxiv:2203.01250"),
        ("math/0601001v12", "arxiv:math/0601001"),
    ] {
        assert_eq!(keys(&papers(&paper(id, "new"))), [key]);
    }
    let twice = paper("2203.01250v1", "new") + &paper("2203.01250v2", "cross");
    assert_eq!(keys(&papers(&twice)), ["arxiv:2203.01250"]);
    // The same entry twice, which gets a longer key from the feed.
    let twice = paper("2203.01250v1", "new").repeat(2);
    assert_eq!(keys(&papers(&twice)), ["arxiv:2203.01250"]);
}

#[test]
fn replaced_papers_are_left_out() {
    let kinds = ["new", "replace", "cross", "replace-cross"];
    let items: String = (1..)
        .zip(kinds)
        .map(|(n, kind)| paper(&format!("2203.0000{n}v2"), kind))
        .collect();
    let feed = papers(&items);
    assert_eq!(keys(&feed), ["arxiv:2203.00001", "arxiv:2203.00003"]);
}

#[test]
fn the_text_of_a_paper_is_its_abstract() {
    for kind in ["new", "cross"] {
        let item = papers(&paper("2203.01250v1", kind)).items.remove(0);
        let words = "Abstract: We study words and what they do.";
        assert_eq!(text(&item), words);
        assert_eq!(item.metadata.word_count, 8);
        assert!(description(&item).is_none_or(|text| text == words));
        assert_eq!(item.link, Some(url("https://arxiv.org/abs/2203.01250v1")));
    }
    // In Atom the first line really is one.
    let body = "<feed xmlns='http://www.w3.org/2005/Atom'><title>T</title><entry>
        <id>oai:arXiv.org:2203.01250v1</id><title>One</title>
        <summary>arXiv:2203.01250v1 Announce Type: new\nAbstract: Words.</summary></entry></feed>";
    let answer = response("https://rss.arxiv.org/atom/cs.CL", body);
    let item = Arxiv.parse(&answer).unwrap().items.remove(0);
    assert_eq!(text(&item), "Abstract: Words.");
}

#[test]
fn an_entry_that_is_no_paper_stays_as_it_is() {
    for words in [
        "Maintenance on Monday.",
        "arXiv: Announce Type: x",
        "Announce Type: replace",
        "About arXiv:1 Announce Type: replace",
    ] {
        let item = format!(
            "<item><title>Note</title><guid isPermaLink=\"false\">note v1</guid><description>{words}</description></item>"
        );
        let feed = papers(&item);
        assert_eq!(keys(&feed), ["note v1"], "{words}");
        assert_eq!(text(&feed.items[0]), words);
    }
    // Nothing but the first line.
    let item = "<item><title>A</title><guid>oai:arXiv.org:v1</guid><description>arXiv:1 Announce Type: new</description></item>";
    let feed = papers(item);
    assert_eq!(keys(&feed), ["oai:arXiv.org:v1"]);
    assert_eq!(text(&feed.items[0]), "");
}

#[test]
fn a_weekend_without_papers_is_a_feed() {
    let feed = papers("<skipDays><day>Sunday</day><day>Saturday</day></skipDays>");
    assert_eq!(feed.title, "cs.CL updates on arXiv.org");
    assert!(feed.items.is_empty());
}

// Hacker News

const FRONT: &str = "https://news.ycombinator.com/rss";

fn front(items: &str) -> ParsedFeed {
    let body = format!(
        "<rss version=\"2.0\"><channel><title>Hacker News</title><link>https://news.ycombinator.com/</link>{items}</channel></rss>"
    );
    HackerNews.parse(&response(FRONT, &body)).unwrap()
}

/// A story as Hacker News writes it.
fn story(link: &str, comments: &str) -> String {
    format!(
        "<item><title>Story</title><link>{link}</link><pubDate>Mon, 28 Dec 2026 00:56:44 +0000</pubDate>
         <comments>{comments}</comments><description><![CDATA[<a href=\"{comments}\">Comments</a>]]></description></item>"
    )
}

fn talk(id: u64) -> String {
    format!("https://news.ycombinator.com/item?id={id}")
}

fn stories(ids: impl IntoIterator<Item = u64>) -> ParsedFeed {
    let story = |id| story(&format!("https://site.example/{id}"), &talk(id));
    front(&ids.into_iter().map(story).collect::<String>())
}

fn answer(body: &str) -> Response {
    response("https://hacker-news.firebaseio.com/v0/item/1.json", body)
}

fn points(feed: &ParsedFeed) -> Vec<Option<u32>> {
    feed.items.iter().map(|item| item.points).collect()
}

#[test]
fn the_front_page_of_hacker_news_leads_to_its_feed() {
    for link in [
        "https://news.ycombinator.com/",
        "http://news.ycombinator.com",
        "https://news.ycombinator.com/news",
        "https://news.ycombinator.com/news?p=2",
        FRONT,
    ] {
        assert_eq!(feed_of(&HackerNews, link).as_deref(), Some(FRONT), "{link}");
    }
    for link in [
        "https://news.ycombinator.com/item?id=1",
        "https://news.ycombinator.com/newest",
        "https://ycombinator.com/",
        "https://site.example/news",
    ] {
        assert_eq!(feed_of(&HackerNews, link), None, "{link}");
    }
    assert_eq!(Sources::built_in().of(&url(FRONT)).id(), "hacker_news");
    assert!(!HackerNews.reads(&url("https://hnrss.org/frontpage")));
    assert!(!HackerNews.reads(&url("https://site.example/rss")));
}

#[test]
fn a_story_has_the_number_of_its_discussion() {
    let item = front(&story("https://site.example/a", &talk(51080048)));
    assert_eq!(keys(&item), ["51080048"]);
    let item = &item.items[0];
    assert_eq!(item.link, Some(url("https://site.example/a")));
    assert_eq!(item.discussion, Some(url(&talk(51080048))));
    assert_eq!(item.points, None);
    // "Comments" is no text of the story.
    assert!(item.blocks.is_empty() && item.is_excerpt);
    assert_eq!((description(item), item.metadata.word_count), (None, 0));
}

#[test]
fn a_story_without_a_page_of_its_own_has_a_discussion() {
    let feed = front(&story(&talk(51082303), &talk(51082303)));
    assert_eq!(keys(&feed), ["51082303"]);
    assert_eq!(feed.items[0].link, Some(url(&talk(51082303))));
    assert_eq!(feed.items[0].discussion, Some(url(&talk(51082303))));
}

#[test]
fn other_words_of_a_story_stay() {
    let item = "<item><title>Jobs</title><link>https://site.example/</link><description>Comments are closed.</description></item>";
    assert_eq!(text(&front(item).items[0]), "Comments are closed.");
}

#[test]
fn a_story_that_comes_twice_is_one_item() {
    assert_eq!(keys(&stories([7, 7, 8])), ["7", "8"]);
}

#[test]
fn points_are_asked_for_the_first_stories() {
    let requests = HackerNews.more(&stories(1..=40));
    assert_eq!(requests.len(), MAX_MORE);
    let first = "https://hacker-news.firebaseio.com/v0/item/1.json";
    assert_eq!(asked(&requests[0]), (first, 100_000));
    let last = "https://hacker-news.firebaseio.com/v0/item/30.json";
    assert_eq!(asked(&requests[29]), (last, 100_000));
}

#[test]
fn only_a_discussion_on_hacker_news_is_asked_about() {
    for comments in [
        "https://evil.example/item?id=1",
        "https://news.ycombinator.com.evil.example/item?id=1",
        "https://news.ycombinator.com:8443/item?id=1",
        "https://news.ycombinator.com/user?id=1",
        "https://news.ycombinator.com/item?id=1/../../x",
        "https://news.ycombinator.com/item?id=-1",
        "https://news.ycombinator.com/item?id=99999999999999999999999",
        "https://news.ycombinator.com/item",
    ] {
        let feed = front(&story("https://site.example/a", comments));
        assert_eq!(keys(&feed), ["https://site.example/a"], "{comments}");
        assert!(HackerNews.more(&feed).is_empty(), "{comments}");
    }
}

#[test]
fn points_are_matched_by_the_number_of_the_story() {
    let mut feed = stories([1, 2, 3]);
    let answers = [
        r#"{"id": 3, "score": 30, "type": "story", "kids": [5, 6]}"#,
        r#"{"id": 1, "score": 0}"#,
    ];
    HackerNews.parse_more(&mut feed, &answers.map(answer));
    assert_eq!(points(&feed), [Some(0), None, Some(30)]);
}

#[test]
fn an_answer_without_usable_points_changes_nothing() {
    let mut feed = stories(1..=31);
    feed.items[0].points = Some(9);
    let before = feed.clone();
    let mut answers: Vec<_> = [
        "null",
        "",
        "<html>",
        "[]",
        r#"{"id": 1}"#,
        r#"{"id": 1, "score": "x"}"#,
        r#"{"id": 1, "score": -5}"#,
        r#"{"id": 1, "score": 1000000000000}"#,
        r#"{"id": 1, "score": 1.5}"#,
        r#"{"id": "1", "score": 5}"#,
        r#"{"score": 5}"#,
        r#"{"id": 77, "score": 5}"#,
        // In the feed, but beyond those that were asked about.
        r#"{"id": 31, "score": 5}"#,
    ]
    .map(answer)
    .into();
    answers.push(answer(&"[".repeat(90_000)));
    answers.push(Response {
        status: 500,
        ..answer(r#"{"id": 1, "score": 5}"#)
    });
    HackerNews.parse_more(&mut feed, &answers);
    assert_eq!(feed, before);
}
