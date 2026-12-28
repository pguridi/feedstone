//! arXiv, Hacker News and podcasts, with friendly and hostile answers.

use std::time::Duration;

use feedstone_core::blocks::plain_text;
use feedstone_core::extract::metadata::Sourced;
use feedstone_core::fetch::{Request, Response};
use feedstone_core::sources::podcasts::{FoundPodcast, read_results, search_request};
use feedstone_core::sources::{
    ApplePodcasts, Arxiv, HackerNews, ParsedFeed, ParsedItem, Resolution, Source, SourceError,
    Sources,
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
        // An ordinary blog, whose pages may be loaded.
        "https://blog.arxiv.org/feed/",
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
        let words = "We study <b>words</b> and what they do.";
        assert_eq!(text(&item), words);
        assert!(item.metadata.word_count > 0);
        assert_eq!((description(&item), item.is_excerpt), (None, false));
        assert_eq!(item.link, Some(url("https://arxiv.org/abs/2203.01250v1")));
    }
    // In Atom the first line really is one.
    let body = "<feed xmlns='http://www.w3.org/2005/Atom'><title>T</title><entry>
        <id>oai:arXiv.org:2203.01250v1</id><title>One</title>
        <summary>arXiv:2203.01250v1 Announce Type: new\nAbstract: Words.</summary></entry></feed>";
    let answer = response("https://rss.arxiv.org/atom/cs.CL", body);
    let item = Arxiv.parse(&answer).unwrap().items.remove(0);
    assert_eq!(text(&item), "Words.");
}

/// A paper with this in its feed, as it is written there.
fn paper_with(title: &str, words: &str, authors: &str) -> ParsedItem {
    let item = format!(
        "<item><title>{title}</title><description>arXiv:1.1v1 Announce Type: new \nAbstract: {words}</description>
         <guid isPermaLink=\"false\">oai:arXiv.org:1.1v1</guid><dc:creator>{authors}</dc:creator></item>"
    );
    papers(&item).items.remove(0)
}

#[test]
fn only_the_words_of_an_abstract_are_counted() {
    assert_eq!(paper_with("T", "Two words", "A").metadata.word_count, 2);
    let empty = paper_with("T", "", "A");
    assert!(empty.blocks.is_empty() && empty.is_excerpt);
}

/// The key of an entry in the other feeds of arXiv, which name a paper by its address.
fn listed(id: &str) -> String {
    let body = format!(
        "<feed xmlns='http://www.w3.org/2005/Atom'><title>T</title><entry>
         <id>{id}</id><title>One</title><summary>Words.</summary></entry></feed>"
    );
    let answer = response("https://export.arxiv.org/api/query?search_query=x", &body);
    Arxiv.parse(&answer).unwrap().items.remove(0).key
}

#[test]
fn versions_are_one_item_in_every_feed_of_arxiv() {
    for (id, key) in [
        ("http://arxiv.org/abs/2612.41450v1", "arxiv:2612.41450"),
        ("https://arxiv.org/abs/2612.41450v2", "arxiv:2612.41450"),
        ("http://arxiv.org/abs/math/0601001v1", "arxiv:math/0601001"),
    ] {
        assert_eq!(listed(id), key);
    }
    for id in [
        "http://arxiv.org/a/warner_s_1",
        "http://evil.example/abs/2612.41450v1",
    ] {
        assert_eq!(listed(id), id);
    }
}

#[test]
fn replaced_papers_take_no_place_of_new_ones() {
    let many = |from: usize, kind| -> String {
        let papers = (from..from + 450).map(|n| paper(&format!("2203.{n:05}v2"), kind));
        papers.collect()
    };
    let feed = papers(&(many(0, "replace") + &many(1_000, "new")));
    assert_eq!(feed.items.len(), 450);
    assert_eq!(feed.items[0].key, "arxiv:2203.01000");
    // Words of an abstract replace nothing.
    let item = paper_with("T", "See arXiv:1 Announce Type: replace now", "A");
    assert_eq!(text(&item), "See arXiv:1 Announce Type: replace now");
}

#[test]
fn the_pages_of_papers_are_not_loaded() {
    let feed = papers(&paper("2203.01250v1", "new"));
    assert!(feed.no_pages && !feed.items[0].is_excerpt);
    assert!(papers("").no_pages);
}

#[test]
fn an_abstract_is_plain_text() {
    for (written, shown) in [
        ("If $a&lt;b$ then $b&gt;a$.", "If $a<b$ then $b>a$."),
        ("Where x &lt; y holds.", "Where x < y holds."),
        ("If $a &#60;b$, x &#x3c;y &#38; z.", "If $a <b$, x <y & z."),
        (
            "A &quot;b&quot; &apos;c&apos; & d &amp;#60;.",
            "A \"b\" 'c' & d &#60;.",
        ),
        ("Models &amp; data \\&amp; more.", "Models & data \\& more."),
        (
            "The sign &amp;lt; and &amp;amp; too.",
            "The sign &lt; and &amp; too.",
        ),
        (
            "&lt;script&gt;alert(1)&lt;/script&gt;&lt;img src=x onerror=alert(1)&gt;",
            "<script>alert(1)</script><img src=x onerror=alert(1)>",
        ),
    ] {
        let item = paper_with("$a&lt;b$ &amp; x &lt; y", written, "A");
        assert_eq!(text(&item), shown);
        assert_eq!(item.blocks.len(), 1);
        let title = item.metadata.title.unwrap().value;
        assert_eq!(title, "$a<b$ & x < y");
    }
}

#[test]
fn each_author_of_a_paper_has_a_name() {
    let of = |names: &str| {
        let authors = paper_with("T", "W", names).metadata.authors;
        authors.map_or(String::new(), |authors| authors.value.join("|"))
    };
    assert_eq!(of("Ada L., Alan T."), "Ada L.|Alan T.");
    assert_eq!(of("Ada L"), "Ada L");
    // Some put a sign after the name of their group.
    assert_eq!(of("Some Group, :, Ada L"), "Some Group|Ada L");
    // The commas of an affiliation separate no names.
    let affiliated = "Ada L (LORIA, UL (Nancy, France)), Tom &amp; Co, Alan T (MIT)";
    let expected = "Ada L (LORIA, UL (Nancy, France))|Tom & Co|Alan T (MIT)";
    assert_eq!(of(affiliated), expected);
    // More letters than one name may have.
    let many: Vec<_> = (0..100).map(|n| format!("Somebody Number{n}")).collect();
    assert_eq!(of(&many.join(", ")), many[..20].join("|"));
}

#[test]
fn accents_of_tex_in_names_become_letters() {
    for (written, shown) in [
        (r#"Tim Baumg\"artner"#, "Tim Baumgärtner"),
        (r"Andr\'e F. T. Martins", "André F. T. Martins"),
        (r"Osman \.Ince", "Osman İnce"),
        (r"Pe\~nas \`a \^o \=u", "Peñas à ô ū"),
        (r#"M{\"u}ller M\"{u}ller {\"U}"#, "Müller Müller Ü"),
        (
            r"Mi\v{s}i\'c \c{C} \c c \H{o} \u{g} \k{a} \r{u}",
            "Mišić Ç ç ő ğ ą ů",
        ),
        (
            r"S{\o}ren \O stergaard, \L{}ukasz, Gro\ss",
            "Søren Østergaard|Łukasz|Groß",
        ),
        (r"Garc\'{\i}a D\'\i az", "García Díaz"),
    ] {
        let authors = paper_with("T", "W", written).metadata.authors.unwrap();
        assert_eq!(authors.value.join("|"), shown, "{written}");
    }
    // Whatever is not known stays.
    for written in [
        r"\alpha \'x\ \'{ab} \v \\ {A} \cc \'",
        r"A \'{e",
        r"A \'ñ \é \",
        r"A \'{} \c{}",
    ] {
        let authors = paper_with("T", "W", written).metadata.authors.unwrap();
        assert_eq!(authors.value.join("|"), written);
    }
}

#[test]
fn damaged_authors_break_no_feed() {
    for names in [
        "",
        ", ,",
        "(((a, b",
        "a)), b",
        "<![CDATA[Ada, Alan]]>",
        "<b>a, b</b>",
    ] {
        assert_eq!(text(&paper_with("T", "W", names)), "W", "{names}");
    }
    let open = "<item><title>A</title><dc:creator>a, b<description>&lt;";
    let _ = Arxiv.parse(&response(PAPERS, open));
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

/// What the search answers with these posts.
fn posts(hits: &str) -> Response {
    let body = format!(r#"{{"hits": [{hits}], "nbHits": 3, "page": 0}}"#);
    response("https://hn.algolia.com/api/v1/search", &body)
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
    let show = "https://news.ycombinator.com/showrss";
    assert!(HackerNews.reads(&url(show)));
    assert_eq!(feed_of(&HackerNews, show).as_deref(), Some(show));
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
fn signs_in_the_title_of_a_story_stay() {
    for (written, shown) in [
        ("Why $a&lt;b$ &amp; x &lt; y", "Why $a<b$ & x < y"),
        (
            "A &#x3C;1.44MB catalog, don&#x27;t",
            "A <1.44MB catalog, don't",
        ),
        ("The &lt;b&gt; tag", "The <b> tag"),
    ] {
        let item = story("https://site.example/a", &talk(1)).replace("Story", written);
        let title = front(&item).items.remove(0).metadata.title.unwrap();
        assert_eq!(title.value, shown);
    }
}

#[test]
fn a_story_that_comes_twice_is_one_item() {
    assert_eq!(keys(&stories([7, 7, 8])), ["7", "8"]);
}

#[test]
fn the_points_of_all_stories_are_asked_for_at_once() {
    let requests = HackerNews.more(&stories([51080048, 7, u64::MAX]));
    assert_eq!(requests.len(), 1);
    let search = "https://hn.algolia.com/api/v1/search?tags=story,(story_51080048,story_7,story_18446744073709551615)&hitsPerPage=100&attributesToRetrieve=points&attributesToHighlight=none";
    assert_eq!(asked(&requests[0]), (search, 100_000));
    assert!(HackerNews.more(&stories([])).is_empty());
}

/// The answer has no room for more.
#[test]
fn points_are_asked_for_the_first_100_stories() {
    let requests = HackerNews.more(&stories(1..=140));
    assert_eq!(requests.len(), 1);
    let search = requests[0].url.as_str();
    assert_eq!(search.matches("story_").count(), 100);
    assert!(search.contains(",story_100)") && !search.contains("story_101"));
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

/// Only the number that was read gets into the address.
#[test]
fn nothing_of_the_feed_gets_into_the_question_as_text() {
    for (written, number) in [
        ("007", "story_7)"),
        ("%2B7", "story_7)"),
        ("7&tags=x", "story_7)"),
    ] {
        let comments = format!("https://news.ycombinator.com/item?id={written}");
        let feed = front(&story(
            "https://site.example/a",
            &comments.replace('&', "&amp;"),
        ));
        let search = HackerNews.more(&feed).remove(0).url;
        let tags = search.query_pairs().filter(|(name, _)| name == "tags");
        let tags: Vec<_> = tags.map(|(_, value)| value.into_owned()).collect();
        assert_eq!(tags, [format!("story,({number}")], "{written}");
    }
}

#[test]
fn points_are_matched_by_the_number_of_the_story() {
    let mut feed = stories([1, 2, 3]);
    let hits = r#"{"objectID": "3", "points": 30, "_highlightResult": {"title": {"value": "x"}}},
        {"objectID": "1", "points": 0}"#;
    HackerNews.parse_more(&mut feed, &[posts(hits)]);
    assert_eq!(points(&feed), [Some(0), None, Some(30)]);
}

#[test]
fn a_damaged_post_hides_no_others() {
    let nested = "[".repeat(1_000) + &"]".repeat(1_000);
    for damaged in [
        "null",
        "7",
        "[]",
        "{}",
        r#""<b>x</b>""#,
        r#"{"objectID": "1"}"#,
        r#"{"points": 5}"#,
        r#"{"objectID": "1", "points": null}"#,
        r#"{"objectID": "1", "points": "5"}"#,
        r#"{"objectID": "1", "points": "<b>5</b>"}"#,
        r#"{"objectID": "1", "points": -5}"#,
        r#"{"objectID": "1", "points": 1.5}"#,
        r#"{"objectID": "1", "points": 1000000000000}"#,
        r#"{"objectID": "1", "points": 1e999}"#,
        r#"{"objectID": "1", "points": 5, "points": 6}"#,
        r#"{"objectID": 1, "points": 5}"#,
        r#"{"objectID": "-1", "points": 5}"#,
        r#"{"objectID": "1x", "points": 5}"#,
        r#"{"objectID": "99999999999999999999999", "points": 5}"#,
        // Nobody asked for it.
        r#"{"objectID": "77", "points": 5}"#,
        &format!(r#"{{"objectID": "1", "points": {nested}}}"#),
    ] {
        let mut feed = stories([1, 2]);
        feed.items[0].points = Some(9);
        let hits = format!(r#"{damaged}, {{"objectID": "2", "points": 20}}"#);
        HackerNews.parse_more(&mut feed, &[posts(&hits)]);
        assert_eq!(points(&feed), [Some(9), Some(20)], "{damaged}");
    }
}

#[test]
fn the_first_answer_about_a_story_counts() {
    let mut feed = stories([1, 2]);
    let hits = r#"{"objectID": "1", "points": null}, {"objectID": "1", "points": 5},
        {"objectID": "1", "points": 4000000000}, {"objectID": "01", "points": 6}"#;
    HackerNews.parse_more(&mut feed, &[posts(hits)]);
    assert_eq!(points(&feed), [Some(5), None]);
}

#[test]
fn an_answer_without_usable_points_changes_nothing() {
    let mut feed = stories(1..=101);
    feed.items[0].points = Some(9);
    let before = feed.clone();
    let good = r#"{"objectID": "1", "points": 5}"#;
    let mut answers: Vec<_> = [
        "",
        "null",
        "[]",
        "{}",
        "<html><body>Too many requests</body></html>",
        r#"{"hits": null}"#,
        r#"{"hits": "<b>x</b>"}"#,
        r#"{"hits": {"objectID": "1", "points": 5}}"#,
        // It was cut.
        r#"{"hits": [{"objectID": "1", "points": 5}"#,
        &"[".repeat(90_000),
        &format!(r#"{{"hits": {}"#, "[".repeat(90_000)),
    ]
    .map(|body| response("https://hn.algolia.com/api/v1/search", body))
    .into();
    // In the feed, but beyond those that were asked about.
    answers.push(posts(r#"{"objectID": "101", "points": 5}"#));
    answers.push(Response {
        status: 500,
        ..posts(good)
    });
    HackerNews.parse_more(&mut feed, &answers);
    assert_eq!(feed, before);
    HackerNews.parse_more(&mut feed, &[]);
    assert_eq!(feed, before);
    HackerNews.parse_more(&mut feed, &[posts(good)]);
    assert_eq!(feed.items[0].points, Some(5), "the others were read");
}

// Podcasts

const SHOW: &str = "https://podcasts.apple.com/us/podcast/x/id527522523";

/// What Apple answers about these shows.
fn shows(results: &str) -> Response {
    let body = format!(r#"{{"resultCount": 1, "results": [{results}]}}"#);
    response("https://itunes.apple.com/search", &body)
}

fn found(results: &str) -> Vec<FoundPodcast> {
    read_results(&shows(results)).unwrap()
}

/// The value of a parameter of a search. Each is there once.
fn parameter(request: &Request, name: &str) -> String {
    let mut values = request.url.query_pairs().filter(|pair| pair.0 == name);
    let value = values.next().unwrap().1.into_owned();
    assert!(values.next().is_none(), "{name} is there twice");
    value
}

#[test]
fn the_page_of_a_podcast_leads_to_a_question() {
    for link in [
        SHOW,
        "https://podcasts.apple.com/podcast/id527522523",
        "https://podcasts.apple.com/es/podcast/x/id527522523?i=1000&l=en",
        "https://itunes.apple.com/us/podcast/x/id527522523?mt=2",
        "https://podcasts.apple.com/us/podcast/x/id527522523/",
        "https://podcasts.apple.com/us/podcast/id527522523",
        "https://podcasts.apple.com/podcast/x/id527522523",
    ] {
        let Some(Resolution::Ask(request)) = ApplePodcasts.resolve(&url(link)) else {
            panic!("{link} asks nothing");
        };
        let lookup = "https://itunes.apple.com/lookup?id=527522523&entity=podcast";
        assert_eq!(asked(&request), (lookup, 1_000_000));
    }
    for link in [
        "https://podcasts.apple.com/us/artist/npr/id125443881",
        "https://podcasts.apple.com/us/artist/podcast/id5",
        "https://podcasts.apple.com/artist/podcast/id5",
        "https://podcasts.apple.com/us/podcast/x/y/id5",
        "https://podcasts.apple.com/us/podcast/x",
        "https://podcasts.apple.com/us/podcast/x/id5&term=a",
        "https://podcasts.apple.com/us/podcast/x/id",
        "https://podcasts.apple.com.evil.example/us/podcast/x/id5",
        "https://site.example/us/podcast/x/id5",
    ] {
        assert!(ApplePodcasts.resolve(&url(link)).is_none(), "{link}");
    }
    // Its feed can be on any host, and is an ordinary one.
    assert!(!ApplePodcasts.reads(&url("https://site.example/podcast.rss")));
}

#[test]
fn the_answer_about_a_podcast_has_its_feed() {
    let read = |answer: &Response| ApplePodcasts.read_answer(&url(SHOW), answer);
    let named = r#"{"collectionName": "A", "feedUrl": "https://a.example/rss"}"#;
    assert_eq!(read(&shows(named)), Ok(url("https://a.example/rss")));
    let nameless = r#"{"feedUrl": "http://a.example/rss"}"#;
    assert_eq!(read(&shows(nameless)), Ok(url("http://a.example/rss")));
    for none in [
        "",
        "{}",
        r#"{"feedUrl": "file:///etc/passwd"}"#,
        r#"{"feedUrl": "https://user:pw@a.example/rss"}"#,
    ] {
        assert_eq!(read(&shows(none)), Err(SourceError::NotAFeed), "{none}");
    }
    // `Fetcher` leaves the body of an error empty.
    let failed = Response {
        status: 403,
        ..response(SHOW, "")
    };
    assert_eq!(read(&failed), Err(SourceError::Malformed));
}

#[test]
fn a_search_for_podcasts_is_one_limited_request() {
    let request = search_request("  radio ambulante ", "ar").unwrap();
    assert_eq!(request.url.host_str(), Some("itunes.apple.com"));
    assert_eq!(
        (request.url.scheme(), request.url.path()),
        ("https", "/search")
    );
    assert_eq!(request.max_bytes, 1_000_000);
    for (name, value) in [
        ("media", "podcast"),
        ("entity", "podcast"),
        ("limit", "25"),
        ("country", "AR"),
        ("term", "radio ambulante"),
    ] {
        assert_eq!(parameter(&request, name), value);
    }
    for text in ["", "  \n\t"] {
        assert!(search_request(text, "US").is_none());
    }
}

#[test]
fn a_search_cannot_change_the_request() {
    let text = "a&limit=200#x%26country=FR";
    let request = search_request(text, "US").unwrap();
    assert_eq!(parameter(&request, "term"), text);
    assert_eq!(parameter(&request, "limit"), "25");
    assert_eq!(request.url.fragment(), None);

    let request = search_request(&"ñ".repeat(5_000), "US").unwrap();
    assert_eq!(parameter(&request, "term"), "ñ".repeat(100));
    for country in ["", "U", "USA", "U1", "ñ", "&a", "12"] {
        let request = search_request("a", country).unwrap();
        assert_eq!(parameter(&request, "country"), "US", "{country}");
    }
}

#[test]
fn reads_the_podcasts_that_were_found() {
    let results = found(
        r#"{"kind": "podcast", "collectionName": "Radio Ambulante", "artistName": "NPR",
            "feedUrl": "https://a.example/rss", "artworkUrl600": "https://art.example/a.jpg"},
           {"collectionName": "No feed", "artistName": "B"},
           {"collectionName": "Bad", "artistName": "B", "feedUrl": "javascript:alert(1)"},
           {"collectionName": "Bad", "artistName": "B", "feedUrl": "/rss"},
           {"collectionName": "Bad", "artistName": "B", "feedUrl": 5},
           null, 7, [],
           {"collectionName": 5, "feedUrl": "https://b.example/rss"}"#,
    );
    let results: Vec<_> = results
        .iter()
        .map(|show| (&*show.title, &*show.author, show.feed.as_str()))
        .collect();
    assert_eq!(
        results,
        [
            ("Radio Ambulante", "NPR", "https://a.example/rss"),
            // Without a name, the site is all that tells what it is.
            ("b.example", "", "https://b.example/rss"),
        ]
    );
    assert!(found("").is_empty());
}

#[test]
fn a_damaged_podcast_hides_no_others() {
    let nested = "[".repeat(1_000) + &"]".repeat(1_000);
    for damage in ["1e999", r#""\ud800""#, &nested] {
        let results = found(&format!(
            r#"{{"collectionName": "A", "feedUrl": "https://a.example/rss"}},
               {{"collectionName": "B", "feedUrl": "https://b.example/rss", "trackCount": {damage}}},
               {{"collectionName": "C", "feedUrl": "https://c.example/rss"}}"#
        ));
        let titles: Vec<_> = results.iter().map(|show| &*show.title).collect();
        assert!(titles.starts_with(&["A"]) && titles.ends_with(&["C"]));
    }
}

#[test]
fn names_of_podcasts_are_short_plain_text() {
    let long = "x".repeat(900);
    let results = found(&format!(
        r#"{{"collectionName": "<b>A</b>\u202e &amp;\nB", "artistName": "{long}", "feedUrl": "https://a.example/rss"}},
           {{"collectionName": "{long}", "artistName": "\u200b", "feedUrl": "https://a.example/2"}}"#
    ));
    assert_eq!(results[0].title, "<b>A</b> &amp; B");
    assert_eq!(results[0].author.len(), 500);
    assert_eq!(results[1].title.len(), 500);
    assert_eq!(results[1].author, "");
}

#[test]
fn a_podcast_with_a_very_long_address_is_left_out() {
    let long = "x".repeat(3_000);
    let show = format!(r#"{{"collectionName": "A", "feedUrl": "https://a.example/{long}"}}"#);
    assert!(found(&show).is_empty());
}

#[test]
fn no_more_podcasts_are_read_than_were_asked_for() {
    let one = r#"{"collectionName": "A", "feedUrl": "https://a.example/rss"}"#;
    assert_eq!(found(&vec![one; 5_000].join(",")).len(), 25);
}

#[test]
fn an_answer_that_is_no_list_of_podcasts_is_refused() {
    let nested = "[".repeat(900_000);
    for body in [
        "",
        "null",
        "[]",
        "<html>",
        "{}",
        r#"{"results": 5}"#,
        &nested,
    ] {
        let answer = response("https://itunes.apple.com/search", body);
        assert_eq!(read_results(&answer).err(), Some(SourceError::Malformed));
    }
}
