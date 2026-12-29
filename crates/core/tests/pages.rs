//! When the page of an article is loaded, and what comes of it.

mod common;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{TestStore, item, paragraph, url};
use feedstone_core::blocks::{Block, BlockKind, Inline, plain_text};
use feedstone_core::extract::metadata::Origin;
use feedstone_core::fetch::{FetchError, Fetcher, Response};
use feedstone_core::pipeline::{
    Pace, PipelineError, Refresher, Which, load_full, needs_page, refresh, subscribe,
};
use feedstone_core::sources::{FeedSource, Resolution, Source, Sources};
use feedstone_core::store::{Article, ContentSource, NewItem, NewPage};
use tokio::time::timeout;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

impl TestStore {
    fn article(&self, id: Uuid) -> Article {
        self.store.article(id).unwrap().unwrap()
    }

    fn text(&self, id: Uuid) -> String {
        plain_text(&self.article(id).blocks)
    }

    fn needs_page(&self, id: Uuid) -> bool {
        needs_page(&self.article(id))
    }

    /// Saves this as the page of an article, from its own link.
    fn save_text(&self, id: Uuid, text: &str) {
        let article = self.article(id);
        let page = NewPage {
            final_url: article.link.unwrap(),
            blocks: paragraph(text.into()),
            text: text.into(),
            ..common::page(article.feed_version)
        };
        self.store.save_page(id, page).unwrap();
    }

    /// Whether the page of an article with this link may be loaded, when the feed has only an excerpt.
    fn may_load(&self, feed: Uuid, link: &str) -> bool {
        let id = self.created(NewItem {
            link: Some(url(link)),
            is_excerpt: true,
            ..item(feed, link)
        });
        self.needs_page(id)
    }
}

/// These belong to services that allow only their feeds.
const FEEDS_ONLY: [&str; 9] = [
    "http://substack.com/@name/post/1",
    "http://www.substack.com/p/one",
    "http://name.substack.com/p/one",
    "http://open.substack.com/pub/name/p/one",
    "http://medium.com/@name/one-1a2b",
    "http://www.medium.com/name/one-1a2b",
    "http://name.medium.com/one-1a2b",
    "http://NAME.Medium.com:8080/one-1a2b",
    // The same host, written as the root of the DNS allows.
    "http://name.medium.com./one-1a2b",
];

/// A fetcher that sends nothing to an ordinary site: the links above are http.
fn silent() -> Fetcher {
    Fetcher::new([].into()).https_only(Duration::from_secs(1))
}

// Whether a page is needed

#[test]
fn a_page_is_needed_when_the_feed_has_less_than_it_or_the_user_wants_it() {
    for (is_excerpt, lacks_pictures, full_page, no_pages, expected) in [
        (false, false, false, false, false),
        (true, false, false, false, true),
        (false, true, false, false, true),
        (false, false, true, false, true),
        // Whatever the user wants, the feed does not allow it.
        (true, false, false, true, false),
        (false, true, false, true, false),
        (false, false, true, true, false),
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        t.store.set_feed_full_page(feed, full_page).unwrap();
        t.store.set_no_pages(feed, no_pages).unwrap();
        let id = t.created(NewItem {
            is_excerpt,
            lacks_pictures,
            ..item(feed, "one")
        });
        let case = (is_excerpt, lacks_pictures, full_page, no_pages);
        assert_eq!(t.needs_page(id), expected, "{case:?}");
    }
}

#[test]
fn a_wanted_page_is_loaded_once_for_each_version_of_the_entry() {
    let t = TestStore::new();
    let feed = t.feed("news");
    t.store.set_feed_full_page(feed, true).unwrap();
    let id = t.created(item(feed, "one"));
    t.save_text(id, "Text of one\nMore.");
    assert!(!t.article(id).page_unused && !t.needs_page(id));
    // One that is of no use is not loaded each time the article is opened.
    t.save_text(id, "Something else.");
    assert!(t.article(id).page_unused && !t.needs_page(id));
    let edited = NewItem {
        blocks: paragraph("Text of one, corrected".into()),
        text: "Text of one, corrected".into(),
        ..item(feed, "one")
    };
    t.store.save_item(edited).unwrap();
    assert!(t.needs_page(id));
}

/// An update of the app may count the words of an entry in another way, and then take it for whole.
/// The feed changed nothing, so the page that was loaded stays as it is.
#[test]
fn a_page_stays_when_only_the_count_of_words_changed() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let entry = |text: &str, words, is_excerpt| {
        let mut entry = NewItem {
            blocks: paragraph(text.into()),
            text: text.into(),
            is_excerpt,
            ..item(feed, "one")
        };
        entry.metadata.word_count = words;
        entry
    };
    let page = "Text of one\nAnd all the rest.";
    let id = t.created(entry("Text of one", 1, true));
    t.store.set_saved(id, true).unwrap();
    t.save_text(id, page);
    for (words, is_excerpt) in [(2, true), (149, false)] {
        t.store
            .save_item(entry("Text of one", words, is_excerpt))
            .unwrap();
        let article = t.article(id);
        assert_eq!(t.text(id), page);
        assert!(!article.page_outdated && !article.is_excerpt && !needs_page(&article));
    }
    // The feed changed its text too.
    t.store.set_saved(id, false).unwrap();
    t.store
        .save_item(entry("Text of one, corrected", 150, false))
        .unwrap();
    assert!(t.article(id).page_outdated);
    assert_eq!(t.text(id), "Text of one, corrected");
}

/// Without the entry that a page was loaded for, as after damage, only the fingerprint tells that the
/// page belongs to this one. The lists then show what the article does.
#[test]
fn a_page_without_its_entry_stays_in_the_lists_when_only_the_count_of_words_changed() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let entry = |words| {
        let mut entry = NewItem {
            is_excerpt: true,
            ..item(feed, "one")
        };
        entry.metadata.word_count = words;
        entry
    };
    let id = t.created(entry(1));
    let mut page = NewPage {
        blocks: paragraph("Text of one\nAnd the rest.".into()),
        text: "Text of one\nAnd the rest.".into(),
        ..common::page(t.article(id).feed_version)
    };
    page.metadata.title = common::sourced("Title of the page".into(), Origin::Markup);
    page.metadata.authors = common::sourced(vec!["Eva".into()], Origin::Markup);
    t.store.save_page(id, page).unwrap();
    t.change("UPDATE article_content SET entry = NULL WHERE source = 'page'");
    let shown = || {
        let article = t.article(id);
        assert_eq!(article.content_source, ContentSource::Page);
        let card = t.store.latest(1).unwrap().remove(0);
        assert_eq!(card.title, article.metadata.title.map(|title| title.value));
        (card.title.unwrap(), card.author)
    };
    let before = shown();
    assert_eq!(before.1.as_deref(), Some("Eva"));
    t.store.save_item(entry(2)).unwrap();
    assert_eq!(shown(), before);
}

#[test]
fn no_page_of_a_service_that_allows_only_feeds_is_needed_from_any_feed() {
    let t = TestStore::new();
    let feed = t.feed("a");
    t.store.set_feed_full_page(feed, true).unwrap();
    for link in FEEDS_ONLY {
        assert!(!t.may_load(feed, link), "{link}");
    }
    for link in [
        "https://notmedium.com/one",
        "https://medium.com.example/one",
        "https://medium.company/one",
        "https://notsubstack.com/one",
        "https://news.example/medium.com",
        "https://news.example/?from=substack.com",
    ] {
        assert!(t.may_load(feed, link), "{link}");
    }
}

// Services that write the feeds of others

/// Hacker News links to a story, and says nothing about it.
fn talk(feed: Uuid, link: &str) -> NewItem {
    NewItem {
        link: Some(url(link)),
        origin: Some(url("https://news.ycombinator.com/")),
        blocks: vec![],
        text: String::new(),
        is_excerpt: true,
        ..item(feed, "talk")
    }
}

/// A feed that answered from `origin` has the story too.
fn told(feed: Uuid, link: &str, origin: &str) -> NewItem {
    NewItem {
        link: Some(url(link)),
        origin: Some(url(origin)),
        ..item(feed, origin)
    }
}

/// Saves the same story from Hacker News and from a feed that has no pages, in both orders.
fn with_talk(link: &str, origin: &str, check: impl Fn(&TestStore, Uuid, Uuid)) {
    for talk_first in [false, true] {
        let t = TestStore::new();
        let (own, hn) = (t.feed("own"), t.feed("hn"));
        t.store.set_no_pages(own, true).unwrap();
        let mut items = [told(own, link, origin), talk(hn, link)];
        if talk_first {
            items.reverse();
        }
        for item in items {
            t.created(item);
        }
        let cards = t.store.latest(10).unwrap();
        assert_eq!(cards.len(), 1, "{origin}");
        check(&t, cards[0].id, own);
    }
}

#[test]
fn a_service_that_writes_the_feeds_of_others_decides_about_their_pages() {
    for (link, origin) in [
        (
            "https://netflixtechblog.com/one-1a2b",
            "https://medium.com/netflix-techblog",
        ),
        ("https://blog.example/one-1a2b", "https://name.medium.com/"),
        // It redirects to the domain of the publication as a rule. This one did not.
        ("https://letter.example/p/one", "https://name.substack.com/"),
        ("https://arxiv.org/abs/2203.01250", "https://rss.arxiv.org/"),
        (
            "https://arxiv.org/abs/2203.01250",
            "https://export.arxiv.org/",
        ),
        // And the publication itself, on its own domain.
        ("https://letter.example/p/one", "https://letter.example/"),
    ] {
        with_talk(link, origin, |t, id, own| {
            let article = t.article(id);
            assert!(article.no_pages && !needs_page(&article), "{origin}");
            // No page will come, so what the feed says is shown, not the nothing of Hacker News.
            assert_eq!(t.text(id), format!("Text of {origin}"));
            assert_eq!(article.feed_id, own);
            t.store.remove_feed(own).unwrap();
            assert!(!t.article(id).no_pages, "a removed feed has no say");
        });
    }
}

#[test]
fn a_feed_that_only_names_such_a_service_does_not_decide() {
    for origin in [
        "https://evil.example/",
        "https://medium.com.evil.example/",
        "https://notsubstack.com/",
        "https://arxiv.org.evil.example/",
    ] {
        with_talk("https://news.example/story", origin, |t, id, _| {
            let article = t.article(id);
            assert!(!article.no_pages && needs_page(&article), "{origin}");
        });
    }
}

/// Whoever writes a paper can add files to it, and arXiv serves them as they are. Such a file can say
/// that it is a feed.
#[test]
fn arxiv_decides_only_about_its_own_pages() {
    let link = "https://news.example/story";
    for origin in [
        "https://arxiv.org/",
        "https://export.arxiv.org/",
        "https://rss.arxiv.org/",
    ] {
        with_talk(link, origin, |t, id, _| {
            let article = t.article(id);
            assert!(!article.no_pages && needs_page(&article), "{origin}");
            assert!(article.is_excerpt, "{origin}");
        });
        // It is not shown before the lead, which has no text.
        let t = TestStore::new();
        let (evil, hn) = (t.feed("evil"), t.feed("hn"));
        t.store.set_no_pages(evil, true).unwrap();
        t.created(talk(hn, link));
        t.created(told(evil, link, origin));
        let lead = t.store.latest(10).unwrap()[0].id;
        assert_eq!(t.text(lead), "", "{origin}");
        // Beside the newspaper's own excerpt.
        let t = TestStore::new();
        let (evil, news) = (t.feed("evil"), t.feed("news"));
        t.store.set_no_pages(evil, true).unwrap();
        t.created(told(evil, link, origin));
        let own = told(news, link, "https://news.example/");
        t.created(NewItem {
            is_excerpt: true,
            ..own
        });
        let article = t.article(t.store.latest(10).unwrap()[0].id);
        assert!(!article.no_pages && needs_page(&article), "{origin}");
        assert_eq!(article.feed_id, news, "{origin}");
    }
}

#[test]
fn a_hostile_feed_shows_nothing_beside_such_a_service() {
    let link = "https://netflixtechblog.com/one-1a2b";
    for places in [[0, 1, 2], [2, 1, 0], [1, 2, 0], [0, 2, 1]] {
        let t = TestStore::new();
        let (evil, medium, hn) = (t.feed("evil"), t.feed("medium"), t.feed("hn"));
        t.store.set_no_pages(medium, true).unwrap();
        let items = [
            told(evil, link, "https://evil.example/"),
            told(medium, link, "https://medium.com/netflix-techblog"),
            talk(hn, link),
        ];
        let mut items = items.map(Some);
        for place in places {
            t.created(items[place].take().unwrap());
        }
        let id = t.store.latest(10).unwrap()[0].id;
        assert_eq!(t.article(id).feed_id, medium, "{places:?}");
        assert!(t.article(id).no_pages);
        // Medium is not the site of the story, so this stays below a page that was loaded.
        assert!(t.article(id).is_excerpt);
    }
}

// Loading

fn fetcher_for(server: &MockServer) -> Fetcher {
    let host = ("127.0.0.1".to_owned(), server.address().port());
    Fetcher::new(HashSet::from([host]))
}

struct Site {
    t: TestStore,
    server: MockServer,
    fetcher: Fetcher,
    pace: Arc<Pace>,
}

impl Site {
    async fn new() -> Site {
        let server = MockServer::builder().start().await;
        Site {
            t: TestStore::new(),
            fetcher: fetcher_for(&server),
            server,
            pace: Arc::default(),
        }
    }

    async fn serve(&self, at: &str, answer: ResponseTemplate) {
        let mock = Mock::given(path(at)).respond_with(answer);
        mock.mount(&self.server).await;
    }

    fn url(&self, at: &str) -> Url {
        url(&self.server.uri()).join(at).unwrap()
    }

    async fn requests(&self) -> usize {
        self.server.received_requests().await.unwrap().len()
    }

    async fn load(&self, id: Uuid) -> Result<(), PipelineError> {
        load_full(id, &self.fetcher, &self.pace, &self.t.store).await
    }

    /// An article whose page is at `/story`.
    async fn with_story(&self) -> (Uuid, Uuid) {
        self.serve("/story", html(&story(&SENTENCES))).await;
        let feed = self.t.feed("a");
        let id = self.t.created(NewItem {
            link: Some(self.url("/story")),
            is_excerpt: true,
            ..item(feed, "one")
        });
        (feed, id)
    }

    /// Subscribes to a feed with this one entry, whose link redirects to `/light`. Beside so short a
    /// description, nothing says that a text is cut.
    async fn with_feed(&self, text: &str) -> (Uuid, Uuid) {
        let feed = format!(
            "<rss version=\"2.0\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\">\
             <channel><title>Pier</title><item><title>Light</title><link>/old</link>\
             <guid>1</guid><description>Light.</description>\
             <content:encoded><![CDATA[{text}]]></content:encoded></item></channel></rss>"
        );
        let feed = ResponseTemplate::new(200).set_body_raw(feed, "application/rss+xml");
        self.serve("/feed", feed).await;
        let moved = ResponseTemplate::new(301).insert_header("location", "/light");
        self.serve("/old", moved).await;
        let feed = self.url("/feed");
        let feed = subscribe(&feed, &self.fetcher, &self.t.store)
            .await
            .unwrap();
        (feed, self.t.store.latest(10).unwrap()[0].id)
    }
}

const SENTENCES: [&str; 4] = [
    "For ten years the keepers climbed the spiral stairs every evening, cleaned the glass, and filled the lamp with oil.",
    "Before the storm nobody in the village believed that the light could fail, because it never had in living memory.",
    "In the winter the harbour froze, and the boats that came home late had nothing but the bells to steer by.",
    "Until last week the tower stood empty, and then the council said that the light will be back in May.",
];

fn html(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body, "text/html; charset=utf-8")
}

/// A page with a paragraph for each of these.
fn story(paragraphs: &[&str]) -> String {
    let paragraphs: String = paragraphs
        .iter()
        .map(|text| format!("<p>{text}</p>"))
        .collect();
    format!(
        "<html lang=en><head><title>Light</title></head>\
         <body><nav><a href=/>Home</a></nav><article><h1>Light</h1>{paragraphs}</article></body></html>"
    )
}

fn is_refused(loaded: &Result<(), PipelineError>) -> bool {
    matches!(loaded, Err(PipelineError::PagesNotAllowed))
}

#[tokio::test]
async fn a_page_that_is_not_allowed_is_not_asked_for() {
    let site = Site::new().await;
    let (feed, id) = site.with_story().await;
    site.t.store.set_no_pages(feed, true).unwrap();
    let loaded = site.load(id).await;
    assert!(is_refused(&loaded), "{loaded:?}");
    assert_eq!(site.requests().await, 0);
    // The feed may change its mind.
    site.t.store.set_no_pages(feed, false).unwrap();
    site.load(id).await.unwrap();
    assert_eq!(site.requests().await, 1);

    let (pace, fetcher) = (Pace::new(), silent());
    for link in FEEDS_ONLY {
        let id = site.t.created(NewItem {
            link: Some(url(link)),
            ..item(feed, link)
        });
        let loaded = load_full(id, &fetcher, &pace, &site.t.store).await;
        assert!(is_refused(&loaded), "{link}: {loaded:?}");
    }
}

/// Somebody else may be asking the host as often as it is allowed.
#[tokio::test]
async fn a_page_waits_for_its_turn() {
    let site = Site::new().await;
    let (_, id) = site.with_story().await;
    let link = site.url("/feed");
    let held = [
        site.pace.turn(&link, None).await,
        site.pace.turn(&link, None).await,
    ];
    let mut loading = std::pin::pin!(site.load(id));
    let waited = timeout(Duration::from_millis(300), &mut loading).await;
    assert!(waited.is_err(), "it did not wait");
    assert_eq!(site.requests().await, 0);
    let [first, _second] = held;
    drop(first);
    loading.await.unwrap();
    assert_eq!(site.requests().await, 1);
    // Both places are free again, but for the one that is still held.
    assert!(
        timeout(Duration::from_secs(5), site.pace.turn(&link, None))
            .await
            .is_ok()
    );
}

/// Its feeds wait too, and a pause that one of them was told holds for the pages.
#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_wants_a_pause_is_asked_for_no_page() {
    let site = Site::new().await;
    let busy = ResponseTemplate::new(429).insert_header("retry-after", "3600");
    site.serve("/busy", busy).await;
    let (feed, id) = site.with_story().await;
    let busy = site.t.created(NewItem {
        link: Some(site.url("/busy")),
        is_excerpt: true,
        ..item(feed, "busy")
    });
    site.t
        .store
        .add_feed(&site.url("/feed"), "Pier", None)
        .unwrap();
    for id in [busy, busy, id] {
        let error = site.load(id).await.unwrap_err();
        let is_busy = matches!(error, PipelineError::Fetch(FetchError::Status(429)));
        assert!(is_busy, "{error:?}");
    }
    assert_eq!(site.requests().await, 1);
    assert!(site.t.needs_page(id));

    let refresher = Refresher::new(
        Arc::new(site.t.reopened()),
        Arc::new(fetcher_for(&site.server)),
        Arc::new(Sources::built_in()),
        site.pace.clone(),
    );
    let day = |_| jiff::civil::date(2026, 12, 28);
    refresher.refresh(Which::Due, day, || {}).await.unwrap();
    let asked = site.server.received_requests().await.unwrap();
    assert!(asked.iter().all(|request| request.url.path() != "/feed"));
}

/// The switch is for feeds that cut their text and do not say so.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_cuts_its_text_shows_the_whole_page_when_the_user_wants_it() {
    let two = format!("<p>{}</p><p>{}</p>", SENTENCES[0], SENTENCES[1]);
    let cut = format!("<p>{}</p><p>{}</p>", SENTENCES[0], &SENTENCES[1][..60]);
    let in_one_line = format!("{} {}", SENTENCES[0], &SENTENCES[1][..60]);
    for (case, text) in [("whole", &two), ("cut", &cut), ("one line", &in_one_line)] {
        let site = Site::new().await;
        site.serve("/light", html(&story(&SENTENCES))).await;
        let (feed, id) = site.with_feed(text).await;
        assert!(!site.t.article(id).feed_is_excerpt, "{case}: no sign");
        assert!(!site.t.needs_page(id));

        site.t.store.set_feed_full_page(feed, true).unwrap();
        assert!(site.t.needs_page(id));
        site.load(id).await.unwrap();
        let article = site.t.article(id);
        assert_eq!(article.content_source, ContentSource::Page);
        assert!(!article.page_unused, "{case}");
        assert_eq!(site.t.text(id), SENTENCES.join("\n"), "{case}");
        let origin: String = site
            .t
            .sql()
            .query_row(
                "SELECT origin FROM article_content WHERE source = 'page'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(origin, site.url("/light").as_str());

        // Not again, also after the feed was asked once more.
        let asked = site.requests().await;
        site.load(id).await.unwrap();
        assert_eq!(site.requests().await, asked);
        refresh(feed, &site.fetcher, &site.t.store).await.unwrap();
        assert!(!site.t.needs_page(id));
    }
}

/// Whether the page is shown for a feed whose full pages are wanted, with this text and then these
/// links.
fn is_page_shown(feed_text: &str, links: &[&str], page_text: &str) -> bool {
    let mut blocks: Vec<Block> = feed_text
        .lines()
        .flat_map(|line| paragraph(line.into()))
        .collect();
    blocks.extend(links.iter().map(|link| {
        let text = vec![Inline::Text("Source".into())];
        let url = url(link);
        let text = vec![Inline::Link { url, text }, Inline::Text(" ".into())];
        let kind = BlockKind::Paragraph { text };
        Block { id: 0, kind }
    }));
    is_page_shown_for(blocks, page_text)
}

fn is_page_shown_for(blocks: Vec<Block>, page_text: &str) -> bool {
    let t = TestStore::new();
    let feed = t.feed("news");
    t.store.set_feed_full_page(feed, true).unwrap();
    let id = t.created(NewItem {
        text: plain_text(&blocks),
        blocks,
        ..item(feed, "one")
    });
    t.save_text(id, page_text);
    let article = t.article(id);
    let is_shown = article.blocks == paragraph(page_text.into());
    // With the same text on both, nothing is missing.
    assert_eq!(
        article.page_unused,
        plain_text(&article.blocks) != page_text
    );
    is_shown
}

const START: &str = "The light is back in the tower, and the keepers climb again.";

/// Such as that of WordPress, which writes the start of an article as one line.
#[test]
fn a_line_of_the_feed_may_be_several_of_the_page() {
    let page = "Teaser\nOne two.\n\nThree four.\nFive six.";
    for (feed, page, expected) in [
        ("One two. Three four.", page, true),
        ("One two. Three four. Five s…", page, true),
        ("One two. Three four.\nFive", page, true),
        ("Teaser One two.\nThree four. Five six.", page, true),
        // Something is missing, or in another place.
        ("One two. Three ten", page, false),
        ("One two. Five six.", page, false),
        ("Three four. One two.", page, false),
        ("One two. Three four. Five six. Seven", page, false),
        // An earlier line is cut.
        ("One two. Three\nFive six.", page, false),
        // A number ends where the line does, and another one is not the same.
        ("In 2026. Then it began", "In 2026.\nThen it began.", true),
        ("In 2026 it began", "In 2026\nit began.", true),
        ("It cost 120 euros", "It cost 12\n0 euros.", false),
        ("It cost 12.5 euros", "It cost 12\n5 euros.", false),
        ("It cost 12% more", "It cost 12\nmore.", false),
        ("It was -3 there", "It was\n3 there.", false),
        ("It was -3 there", "It was\n-3 there.", true),
    ] {
        // So that there is enough to compare.
        let (feed, page) = (format!("{START}\n{feed}"), format!("{START}\n{page}"));
        assert_eq!(
            is_page_shown(&feed, &[], &page),
            expected,
            "{feed:?} {page:?}"
        );
    }
}

#[test]
fn a_short_last_line_that_only_links_to_the_article_is_not_missing_on_its_page() {
    let (own, other) = (
        "https://www.news.example/one/#more",
        "https://news.example/two",
    );
    let page = format!("{START}\nThree four.\nSource");
    let cut = format!("{START} Thr…");
    let whole = format!("{START}\nThree four.");
    for (feed, links, expected) in [
        (&cut, vec![own], true),
        (&whole, vec![own, own], true),
        // The page has only one such line.
        (&whole, vec![own, other], false),
        (&whole, vec![other, own], true),
        (&whole, vec![other, other], false),
        (&"Something else.".into(), vec![own], false),
        // Many short ones are a text too.
        (&whole, vec![own; 9], false),
    ] {
        assert_eq!(
            is_page_shown(feed, &links, &page),
            expected,
            "{feed:?} {links:?}"
        );
    }
}

/// Each link takes a while to compare, and a hostile feed can have very many without a word.
#[test]
fn a_last_line_of_many_links_is_not_looked_through() {
    for (count, expected) in [(16, true), (17, false)] {
        let link = |n| Inline::Link {
            url: url("https://news.example/one"),
            text: vec![Inline::Text(if n == 0 { "Source" } else { "." }.into())],
        };
        let mut blocks = paragraph(START.into());
        let text = (0..count).map(link).collect();
        let kind = BlockKind::Paragraph { text };
        blocks.push(Block { id: 0, kind });
        assert_eq!(is_page_shown_for(blocks, START), expected, "{count}");
    }
}

/// What a site may answer with instead of the article.
const NOTICE: [&str; 3] = [
    "We and our 842 partners store and access information on your device. Choose what you accept, or read how we use it in the notice below.",
    "Accept all cookies to go on to the site. If you refuse, you can subscribe for one euro a week, and end that whenever you like.",
    "Your choice holds for thirteen months on all sites of our group, and in our apps as well.",
];

#[tokio::test(flavor = "multi_thread")]
async fn a_cookie_notice_never_replaces_what_the_feed_has() {
    let all = SENTENCES.join(" ");
    let each = SENTENCES.map(|text| format!("<p><a href=\"/old#p\">{text}</a></p>"));
    let short = "<p><a href=\"/old\">The light is back.</a></p>".repeat(12);
    let picture = "<img src=\"/comic.png\" alt=\"A comic\">";
    let video = "<iframe src=\"https://www.youtube.com/embed/abcdefghijk\"></iframe>";
    let source = "<p><a href=\"/old\">Source</a></p>";
    for text in [
        format!("<p>{all}</p>"),
        format!("<p><a href=\"/old\">{all}</a></p>"),
        each.concat(),
        short,
        picture.into(),
        format!("<a href=\"/old\">{picture}</a>"),
        format!("{picture}{source}"),
        format!("<ul><li>{picture}</li></ul>"),
        video.into(),
        format!("{video}{source}"),
        // The notice begins like these.
        "<p>We</p>".into(),
        "<p>Accept</p>".into(),
        format!("{picture}<p>We</p>"),
    ] {
        let site = Site::new().await;
        let (feed, id) = site.with_feed(&text).await;
        site.serve("/light", html(&story(&NOTICE))).await;
        let before = site.t.article(id);
        assert!(!before.feed_is_excerpt, "{text}");
        site.t.store.set_feed_full_page(feed, true).unwrap();
        site.load(id).await.unwrap();
        let article = site.t.article(id);
        assert_eq!(article.blocks, before.blocks, "{text}");
        assert!(article.page_unused, "{text}");
    }
}

/// The whole text of the feed also stands on the wall, so only what the wall adds tells it from an
/// article.
#[tokio::test(flavor = "multi_thread")]
async fn a_login_wall_that_repeats_the_text_does_not_cost_the_picture() {
    let picture = "<img src=\"/light.png\" alt=\"The light\">";
    let video = "<iframe src=\"https://www.youtube.com/embed/abcdefghijk\"></iframe>";
    let each = SENTENCES.map(|text| format!("<p>{text}</p>")).concat();
    let one_line = format!("<p>{}</p>", SENTENCES.join(" "));
    for text in [
        format!("{picture}{each}"),
        format!("{picture}{one_line}"),
        format!("<ul><li>{picture}</li></ul>{each}"),
        format!("{each}{video}"),
    ] {
        let site = Site::new().await;
        let (feed, id) = site.with_feed(&text).await;
        let wall = [&SENTENCES[..], &NOTICE].concat();
        site.serve("/light", html(&story(&wall))).await;
        let before = site.t.article(id);
        site.t.store.set_feed_full_page(feed, true).unwrap();
        site.load(id).await.unwrap();
        let article = site.t.article(id);
        assert_eq!(article.blocks, before.blocks, "{text}");
        assert!(article.page_unused, "{text}");
    }
}

/// What the feed left out counts more than a picture that the page does not have.
#[test]
fn a_cut_feed_with_a_picture_still_shows_its_full_page() {
    let picture = || Block {
        id: 0,
        kind: BlockKind::Image {
            src: url("https://news.example/small.png"),
            alt: String::new(),
            caption: vec![],
        },
    };
    let start = SENTENCES[..2].join("\n");
    let long = format!("{start}\n{}", "More of it. ".repeat(40).trim_end());
    let short = format!("{start}\nMore of it.");
    for (feed, page, expected) in [
        // Cut inside a line, so the page has the rest of it however short that is.
        (&start[..start.len() - 20], &start, true),
        (&start[..start.len() - 20], &long, true),
        // Cut between two lines, which only the length of the rest tells.
        (&start, &long, true),
        (&start, &short, false),
        (&start, &start, false),
    ] {
        let text = feed.lines().flat_map(|line| paragraph(line.into()));
        let blocks: Vec<_> = [picture()].into_iter().chain(text).collect();
        assert_eq!(is_page_shown_for(blocks, page), expected, "{feed:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_last_sentence_that_links_to_the_article_is_not_lost() {
    let site = Site::new().await;
    let correction = "Correction: the council voted against it, and the light stays dark for ever.";
    let text = format!(
        "<p>{}</p><p><a href=\"/old#update\">{correction}</a></p>",
        SENTENCES[0]
    );
    let (feed, id) = site.with_feed(&text).await;
    site.serve("/light", html(&story(&SENTENCES))).await;
    site.t.store.set_feed_full_page(feed, true).unwrap();
    site.load(id).await.unwrap();
    assert!(site.t.text(id).ends_with(correction));
}

/// Then there is nothing to compare, and the page can only say more.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_with_nothing_but_a_link_to_the_article_shows_the_page() {
    let site = Site::new().await;
    let (feed, id) = site.with_feed("<p><a href=\"/old\">Source</a></p>").await;
    site.serve("/light", html(&story(&SENTENCES))).await;
    site.t.store.set_feed_full_page(feed, true).unwrap();
    site.load(id).await.unwrap();
    assert_eq!(site.t.text(id), SENTENCES.join("\n"));
}

#[test]
fn a_hostile_page_of_many_short_lines_is_compared_quickly() {
    let many = 10_000;
    for (feed, page) in [
        (format!("{}b", "a ".repeat(many)), "a\n".repeat(many)),
        // The marks after a number count, so they are kept.
        (format!("1{}b", ".".repeat(10 * many)), "1\n".repeat(many)),
    ] {
        let start = Instant::now();
        assert!(!is_page_shown(&feed, &[], &page));
        let took = start.elapsed();
        assert!(took < Duration::from_secs(10), "{took:?}");
    }
}

/// Comparing texts of any length would keep the reader waiting each time.
#[test]
fn a_page_of_enormous_size_is_not_compared() {
    let line = format!("{START}\n");
    for (size, expected) in [(400_000, true), (600_000, false)] {
        let page = line.repeat(size / line.len());
        assert_eq!(is_page_shown(START, &[], page.trim_end()), expected);
    }
}

// Adding a link

/// Guesses the feed of any link that ends in `/post`, and says that it is here.
struct Guess(Url);

impl Source for Guess {
    fn id(&self) -> &'static str {
        "guess"
    }
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let feed = Resolution::Feed(self.0.clone());
        link.path().ends_with("/post").then_some(feed)
    }
    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}

/// When a guess was wrong, the link is tried as an ordinary page, but not there.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_to_a_service_that_allows_only_feeds_is_never_tried_as_a_page() {
    let site = Site::new().await;
    site.serve("/text", html("<p>No feed")).await;
    let subscribe = async |link: &str, guess: &str| {
        let sources = Sources::new(vec![Box::new(Guess(site.url(guess)))]);
        // It refuses what is not on this computer before it asks.
        let fetcher = fetcher_for(&site.server).https_only(Duration::from_secs(20));
        let store = Arc::new(site.t.reopened());
        let refresher = Refresher::new(store, fetcher.into(), sources.into(), Arc::default());
        refresher.subscribe(&url(link), None).await.unwrap_err()
    };
    for host in ["name.substack.com", "medium.com", "name.medium.com"] {
        let link = format!("http://{host}/post");
        // The reason is that of the guess.
        let error = subscribe(&link, "/none").await;
        let is_missing = matches!(error, PipelineError::Fetch(FetchError::Status(404)));
        assert!(is_missing, "{link}: {error:?}");
        let error = subscribe(&link, "/text").await;
        assert!(
            matches!(error, PipelineError::Source(_)),
            "{link}: {error:?}"
        );
    }
    // No source knows these, and they are no feeds.
    for link in [
        "http://substack.com/@name",
        "http://medium.com/about",
        // Only the path of a link says that it is a feed.
        "http://medium.com/@name/one-1a2b?format=amp",
        "http://name.substack.com/p/one?feed=1",
    ] {
        let error = subscribe(link, "/none").await;
        assert!(
            matches!(error, PipelineError::PagesNotAllowed),
            "{link}: {error:?}"
        );
    }
    // A feed there is asked, which this fetcher refuses, and so is a page elsewhere.
    for link in [
        "http://name.substack.com/feed",
        "http://api.substack.com/feed/podcast/1.rss",
        "http://medium.com/feed/@name",
        "http://medium.com/@name/feed",
        "http://medium.com/some.xml",
        "http://news.example/post",
    ] {
        let error = subscribe(link, "/none").await;
        let is_asked = matches!(error, PipelineError::Fetch(FetchError::BadScheme));
        assert!(is_asked, "{link}: {error:?}");
    }
}

// Words

#[test]
fn a_whole_text_in_japanese_or_chinese_is_no_excerpt_for_being_short() {
    let is_excerpt = |text: &str| {
        let body = format!(
            "<rss version=\"2.0\"><channel><title>A</title><item><title>B</title>\
             <guid>1</guid><description>{text}</description></item></channel></rss>"
        );
        let feed = FeedSource.parse(&Response {
            final_url: url("https://a.example/feed"),
            status: 200,
            content_type: None,
            body,
            etag: None,
            last_modified: None,
            retry_after: None,
        });
        feed.unwrap().items[0].is_excerpt
    };
    for sentence in ["灯台の光が港に戻る。", "港口的灯塔重新亮了起来。"] {
        let letters = sentence.chars().count() - 1;
        assert!(
            !is_excerpt(&sentence.repeat(400_usize.div_ceil(letters))),
            "{sentence}"
        );
        assert!(is_excerpt(&sentence.repeat(200 / letters)), "{sentence}");
    }
}
