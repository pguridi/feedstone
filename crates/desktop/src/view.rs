//! Turns core's articles into what the reader gets.

use std::collections::{HashMap, HashSet};

use feedstone_core::{
    blocks::{Block, BlockKind, Inline, VideoRef},
    catalogue::CatalogueFeed,
    extract::metadata::{ArticleDate, Sourced},
    fetch::is_web,
    home,
    pictures::file_name,
    pipeline::{is_paused, may_ask_site},
    store::{self, Article, ArticleSummary, ContentSource, FetchState},
};
use jiff::{Timestamp, tz::TimeZone};
use url::Url;
use uuid::Uuid;

use crate::api::{
    ArticleHistory, ArticleSource, ArticleView, Card, CardPictures, CatalogueTopic, Comment,
    Episode, ErrorCode, FeedInfo, FeedTopic, Home, Instead, ListPage, Missing, Page, PageError,
    Reason, Replacement, Stopped, TextSource, Topics, TreeNode, Unread, VersionInfo, Waiting, Why,
};
use crate::images::hash_of;

/// The addresses in an article, in reading order. The UI names one by its position, so it never chooses
/// an address itself.
#[derive(Default)]
pub struct Addresses<'a> {
    /// Each once.
    pub links: Vec<&'a Url>,
    /// Each once.
    pub images: Vec<&'a Url>,
    /// One for each block with a file of sound or video, whatever its scheme, because the UI counts
    /// the blocks.
    pub media: Vec<&'a Url>,
}

impl<'a> Addresses<'a> {
    /// Those of its comment come last.
    pub fn of(article: &'a Article) -> Self {
        let comment = article.comment.as_ref();
        Self::in_texts(&[
            &article.blocks,
            comment.map_or(&[], |comment| &comment.blocks),
        ])
    }

    fn in_texts(texts: &[&'a [Block]]) -> Self {
        let mut addresses = Self::default();
        for blocks in texts {
            addresses.add_blocks(blocks);
        }
        for list in [&mut addresses.links, &mut addresses.images] {
            let mut seen = HashSet::new();
            list.retain(|url| seen.insert(*url));
        }
        addresses
    }

    fn add_blocks(&mut self, blocks: &'a [Block]) {
        for block in blocks {
            match &block.kind {
                BlockKind::Paragraph { text } | BlockKind::Heading { text, .. } => {
                    self.add_text(text);
                }
                BlockKind::Image { src, caption, .. } => {
                    if is_web(src) {
                        self.images.push(src);
                    }
                    self.add_text(caption);
                }
                BlockKind::List { items, .. } => {
                    items.iter().for_each(|item| self.add_blocks(item));
                }
                BlockKind::Quote { blocks } => self.add_blocks(blocks),
                BlockKind::Table { rows } => {
                    let cells = rows.iter().flatten();
                    cells.for_each(|cell| self.add_text(&cell.text));
                }
                BlockKind::Collapsible { summary, blocks } => {
                    self.add_text(summary);
                    self.add_blocks(blocks);
                }
                BlockKind::Audio { src }
                | BlockKind::Video {
                    src: VideoRef::File { src },
                } => self.media.push(src),
                // Other videos open the original page.
                BlockKind::Code { .. } | BlockKind::Divider | BlockKind::Video { .. } => {}
            }
        }
    }

    fn add_text(&mut self, text: &'a [Inline]) {
        for inline in text {
            match inline {
                Inline::Link { url, text } => {
                    if is_web(url) || url.scheme() == "mailto" {
                        self.links.push(url);
                    }
                    self.add_text(text);
                }
                Inline::Strong(text)
                | Inline::Emphasis(text)
                | Inline::Sub(text)
                | Inline::Sup(text) => self.add_text(text),
                Inline::Text(_) | Inline::Code(_) | Inline::LineBreak => {}
            }
        }
    }
}

/// The page of an article. The feed's own link comes first, because a page could name any other as
/// its canonical one. Never the address of the episode, which some feeds give as that of its page: it may
/// hold a token.
pub fn original(article: &Article) -> Option<&Url> {
    let canonical = article
        .metadata
        .canonical
        .as_ref()
        .map(|found| &found.value);
    let links = [article.link.as_ref(), canonical];
    let is_sound = |url: &Url| article.audio.as_ref().is_some_and(|audio| audio.is_at(url));
    let mut links = links.into_iter().flatten();
    links.find(|url| is_web(url) && !is_sound(url))
}

/// What is not shown because the page could not be loaded or used.
fn missing(article: &Article) -> Missing {
    if article.is_excerpt {
        Missing::Article
    } else if article.text_source == ContentSource::Page {
        // Its text is from an earlier load, whatever the feed gives by now.
        Missing::Update
    } else if article.feed_lacks_pictures {
        Missing::Pictures
    } else {
        Missing::Page
    }
}

impl ArticleView {
    /// A missing title stays empty: the UI has the words for it. `position` is how far the user heard
    /// the episode.
    pub fn new(article: Article, position: u32, page_error: Option<PageError>) -> Self {
        let texts = |urls: Vec<&Url>| urls.into_iter().map(Url::to_string).collect();
        let addresses = Addresses::of(&article);
        let (links, images) = (texts(addresses.links), texts(addresses.images));
        let hash = |url: &Url| format!("{:08x}", hash_of(url.as_str()));
        let media = addresses.media.into_iter().map(hash).collect();
        let episode = article.audio.as_ref().map(|audio| Episode {
            hash: hash(&audio.url),
            seconds: audio.seconds,
            position,
        });
        let url = original(&article).map(Url::to_string);
        let unusable = PageError::Instead(Instead::Unusable);
        let page_error = page_error.or(article.page_unused.then_some(unusable));
        let missing = page_error.map(|_| missing(&article));
        let metadata = article.metadata;
        ArticleView {
            id: article.id.to_string(),
            title: value(metadata.title).unwrap_or_default(),
            opening: article.opening.unwrap_or_default(),
            authors: value(metadata.authors).unwrap_or_default(),
            site: article.site,
            url,
            published: value(metadata.published).map(date),
            updated: value(metadata.updated).map(date),
            language: value(metadata.language),
            tags: article.tags.into_iter().map(|tag| tag.display).collect(),
            topics: article.topics,
            word_count: metadata.word_count,
            saved: article.saved,
            done: article.done,
            is_excerpt: article.is_excerpt,
            page_error,
            missing,
            sources: article.sources.into_iter().map(source).collect(),
            blocks: article.blocks,
            comment: article.comment.map(comment),
            icon: article.icon.map(file_name),
            links,
            images,
            episode,
            media,
            version: None,
            history: article.history.into(),
        }
    }

    /// An earlier text, or one that waits, of an article that shows another one. Sound belongs to the entry
    /// of now, so the files of the old blocks cannot be played.
    pub fn of_version(version: Article, id: Uuid, shown: &Article) -> Self {
        ArticleView {
            version: Some(id.to_string()),
            // What `open_original` opens. The link of the old entry can be the address of its episode, and
            // nobody knows that one any more.
            url: original(shown).map(Url::to_string),
            media: vec![],
            ..ArticleView::new(version, 0, None)
        }
    }
}

impl From<store::History> for ArticleHistory {
    fn from(history: store::History) -> Self {
        ArticleHistory {
            count: u32::try_from(history.count).unwrap_or(u32::MAX),
            updated_at: history.updated_at.map(|at| at.to_string()),
            compare_with: history.compare_with.map(|id| id.to_string()),
            waiting: history.waiting.map(|waiting| Waiting {
                id: waiting.id.to_string(),
                seen_at: waiting.seen_at.to_string(),
                why: match waiting.why {
                    store::Why::Saved => Why::Saved,
                    store::Why::Short => Why::Short,
                },
            }),
        }
    }
}

impl From<store::VersionInfo> for VersionInfo {
    fn from(info: store::VersionInfo) -> Self {
        VersionInfo {
            id: info.id.map(|id| id.to_string()),
            seen_at: info.seen_at.to_string(),
            source: match info.source {
                ContentSource::Feed => TextSource::Feed,
                ContentSource::Page => TextSource::Page,
            },
            is_newest: info.is_newest,
            is_first: info.is_first,
            is_read: info.is_read,
            is_saved: info.is_saved,
        }
    }
}

/// Where people talk about an article. Always a web page.
pub fn discussion(source: &store::ArticleSource) -> Option<&Url> {
    source.discussion.as_ref().filter(|url| is_web(url))
}

fn source(source: store::ArticleSource) -> ArticleSource {
    ArticleSource {
        discussion: discussion(&source).map(Url::to_string),
        title: source.title,
        points: source.points,
    }
}

fn comment(comment: store::Comment) -> Comment {
    Comment {
        feed: comment.feed,
        host: comment.host,
        language: comment.language,
        blocks: comment.blocks,
        icon: comment.icon.map(file_name),
    }
}

impl From<ArticleSummary> for Card {
    fn from(article: ArticleSummary) -> Self {
        Card {
            id: article.id.to_string(),
            title: article.title.or(article.opening).unwrap_or_default(),
            site: article.site,
            author: article.author,
            date: article.sort_date.to_string(),
            tags: article.tags.into_iter().map(|tag| tag.display).collect(),
            read: article.read,
            saved: article.saved,
            done: article.done,
            reason: article.reason.map(|reason| match reason {
                home::Reason::ImportantFeed => Reason::ImportantFeed,
                home::Reason::Topic(topic) => Reason::Topic { topic },
            }),
            feeds: article.feeds.iter().map(Uuid::to_string).collect(),
            icon: article.icon.map(file_name),
            thumbnail: article.thumbnail.map(file_name),
        }
    }
}

impl From<store::CardPictures> for CardPictures {
    fn from(card: store::CardPictures) -> Self {
        CardPictures {
            id: card.id.to_string(),
            site: card.site,
            icon: card.icon.map(file_name),
            thumbnail: card.thumbnail.map(file_name),
        }
    }
}

impl From<home::Home> for Home {
    fn from(home: home::Home) -> Self {
        let rest = Page::from(home.rest);
        Home {
            priority: home.priority.into_iter().map(Card::from).collect(),
            rest: rest.items,
            next: rest.next,
            can_show_more: home.can_show_more,
        }
    }
}

impl From<home::Page> for Page {
    fn from(page: home::Page) -> Self {
        Page {
            items: page.items.into_iter().map(Card::from).collect(),
            next: page.next.map(|cursor| cursor.to_string()),
        }
    }
}

impl From<home::Page> for ListPage {
    fn from(page: home::Page) -> Self {
        let moment = page.moment.map(|moment| moment.to_string());
        let Page { items, next } = page.into();
        ListPage {
            items,
            next,
            moment,
        }
    }
}

impl From<store::Node> for TreeNode {
    fn from(node: store::Node) -> Self {
        match node {
            store::Node::Folder { id, name, children } => TreeNode::Folder {
                id: id.to_string(),
                name,
                children: children.into_iter().map(TreeNode::from).collect(),
            },
            store::Node::Feed { id, feed_id } => TreeNode::Feed {
                id: id.to_string(),
                feed_id: feed_id.to_string(),
            },
        }
    }
}

impl From<store::FeedInfo> for FeedInfo {
    /// Never with more of the address of the feed than its host, because the rest may hold a token.
    fn from(info: store::FeedInfo) -> Self {
        let pause = FetchState {
            paused_until: info.paused_until,
            ..FetchState::default()
        };
        let is_paused = is_paused(&pause, Timestamp::now());
        let stopped = info.stopped.map(|stopped| Stopped {
            since: stopped.since.to_string(),
            can_look: info.site.as_ref().is_some_and(may_ask_site),
            // See `with_other`.
            replacement: None,
        });
        let is_hidden = info.private || info.at_home;
        let host = info.feed.url.host_str().filter(|_| !is_hidden);
        FeedInfo {
            id: info.feed.id.to_string(),
            title: info.title,
            own_title: info.own_title,
            named: info.named,
            site: info.site.filter(is_web).map(String::from),
            important: info.important,
            private: info.private,
            at_home: info.at_home,
            host: host.map(String::from),
            full_page: info.full_page,
            can_load_pages: !info.no_pages,
            interval: info.interval,
            checked_every: u32::try_from(info.checked_every.as_secs() / 60).unwrap_or(u32::MAX),
            paused_until: info
                .paused_until
                .filter(|_| is_paused)
                .map(|until| until.to_string()),
            last_error: info.last_error.map(ErrorCode::from),
            stopped,
            icon: info.icon.map(file_name),
            topics: info.topics,
            topic_choice: info.topic_choice.into(),
            lost_topics: info.lost_topics,
        }
    }
}

impl From<store::FeedTopic> for FeedTopic {
    fn from(topic: store::FeedTopic) -> Self {
        match topic {
            store::FeedTopic::Automatic => FeedTopic::Automatic,
            store::FeedTopic::None => FeedTopic::None,
            store::FeedTopic::Chosen(id) => FeedTopic::Topic { id: id.into() },
        }
    }
}

impl From<store::Topics> for Topics {
    fn from(topics: store::Topics) -> Self {
        Topics {
            all: CatalogueTopic::all(),
            chosen: topics.chosen,
            suggested: topics.suggested,
            feeds: topics.feeds.into_iter().collect(),
            without: topics.without.iter().map(Uuid::to_string).collect(),
        }
    }
}

impl FeedInfo {
    /// With the feed of the catalogue that can take its place, if it has stopped.
    pub fn with_other(info: store::FeedInfo, other: Option<&CatalogueFeed>) -> Self {
        let mut feed = FeedInfo::from(info);
        if let Some(stopped) = &mut feed.stopped {
            stopped.replacement = other.map(Replacement::from);
        }
        feed
    }
}

impl From<store::Unread> for Unread {
    fn from(unread: store::Unread) -> Self {
        let by_id = |counts: HashMap<Uuid, u32>| {
            let counts = counts.into_iter();
            counts.map(|(id, count)| (id.to_string(), count)).collect()
        };
        Unread {
            feeds: by_id(unread.feeds),
            folders: by_id(unread.folders),
            unchecked: unread.unchecked,
        }
    }
}

fn value<T>(sourced: Option<Sourced<T>>) -> Option<T> {
    sourced.map(|sourced| sourced.value)
}

/// Only the day when the exact time is not known.
fn date(date: ArticleDate) -> String {
    if date.exact {
        date.at.to_string()
    } else {
        TimeZone::UTC.to_datetime(date.at).date().to_string()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use feedstone_core::blocks::Cell;
    use feedstone_core::extract::metadata::{Metadata, Origin};
    use feedstone_core::extract::tags::clean_tags;
    use feedstone_core::settings::Interval;
    use feedstone_core::sources::Audio;
    use feedstone_core::store::{Feed, FeedError, FeedVersion, History};
    use jiff::SignedDuration;

    use super::*;

    fn url(text: &str) -> Url {
        text.parse().unwrap()
    }

    fn feed(address: &str) -> store::FeedInfo {
        store::FeedInfo {
            feed: Feed {
                id: Uuid::nil(),
                url: url(address),
                title: String::new(),
            },
            title: "Mine".into(),
            own_title: String::new(),
            named: true,
            site: None,
            important: false,
            private: false,
            at_home: false,
            full_page: false,
            no_pages: false,
            interval: None,
            checked_every: Duration::from_secs(3600),
            paused_until: None,
            last_error: Some(FeedError::Network),
            stopped: None,
            icon: None,
            topics: vec![],
            topic_choice: store::FeedTopic::Automatic,
            lost_topics: false,
        }
    }

    #[test]
    fn the_site_of_a_feed_is_only_a_web_address() {
        for (site, expected) in [
            ("https://a.example/", Some("https://a.example/")),
            ("http://a.example/", Some("http://a.example/")),
            ("javascript:alert(1)", None),
            ("file:///etc/passwd", None),
            ("data:text/html,x", None),
            ("feedstone-image://a/", None),
        ] {
            let info = store::FeedInfo {
                site: Some(url(site)),
                ..feed("https://a.example/feed")
            };
            assert_eq!(FeedInfo::from(info).site.as_deref(), expected, "{site}");
        }
    }

    /// So two that fail and have the same name can be told apart.
    #[test]
    fn a_feed_tells_its_host_unless_it_is_private() {
        let address = "https://user:secret@a.example/secret/feed?token=secret";
        let host = |change: fn(&mut store::FeedInfo)| {
            let mut info = feed(address);
            change(&mut info);
            let info = FeedInfo::from(info);
            assert!(!serde_json::to_string(&info).unwrap().contains("secret"));
            info.host
        };
        assert_eq!(host(|_| {}).as_deref(), Some("a.example"));
        assert_eq!(host(|info| info.private = true), None);
        assert_eq!(host(|info| info.at_home = true), None);
    }

    fn block(kind: BlockKind) -> Block {
        Block { id: 0, kind }
    }

    fn link(address: &str) -> Inline {
        Inline::Link {
            url: url(address),
            text: vec![Inline::Text("x".into())],
        }
    }

    fn paragraph(text: Vec<Inline>) -> Block {
        block(BlockKind::Paragraph { text })
    }

    fn image(src: &str, caption: Vec<Inline>) -> Block {
        block(BlockKind::Image {
            src: url(src),
            alt: String::new(),
            caption,
        })
    }

    #[test]
    fn addresses_are_found_everywhere_once_and_in_reading_order() {
        let blocks = [
            block(BlockKind::Heading {
                level: 2,
                text: vec![Inline::Strong(vec![Inline::Emphasis(vec![link(
                    "https://a.example/1",
                )])])],
            }),
            image("https://i.example/1", vec![link("https://a.example/2")]),
            block(BlockKind::List {
                ordered: false,
                items: vec![
                    vec![paragraph(vec![link("https://a.example/1")])],
                    vec![image("https://i.example/2", vec![])],
                ],
            }),
            block(BlockKind::Quote {
                blocks: vec![paragraph(vec![
                    Inline::Sub(vec![link("mailto:a@a.example")]),
                    Inline::Sup(vec![link("http://a.example/3")]),
                ])],
            }),
            block(BlockKind::Table {
                rows: vec![vec![Cell {
                    header: true,
                    text: vec![link("https://a.example/4")],
                }]],
            }),
            block(BlockKind::Collapsible {
                summary: vec![link("https://a.example/5")],
                blocks: vec![
                    image("https://i.example/1", vec![]),
                    paragraph(vec![link("https://a.example/6")]),
                ],
            }),
        ];
        let addresses = Addresses::in_texts(&[&blocks]);
        let links = [
            "https://a.example/1",
            "https://a.example/2",
            "mailto:a@a.example",
            "http://a.example/3",
            "https://a.example/4",
            "https://a.example/5",
            "https://a.example/6",
        ];
        assert_eq!(addresses.links, links.map(url).each_ref());
        let images = ["https://i.example/1", "https://i.example/2"];
        assert_eq!(addresses.images, images.map(url).each_ref());
    }

    #[test]
    fn other_schemes_and_videos_of_others_are_left_out() {
        let blocks = [
            paragraph(
                [
                    "javascript:alert(1)",
                    "file:///etc/passwd",
                    "data:text/html,x",
                    "ftp://a.example/",
                    "tauri://localhost/",
                    "feedstone-image://localhost/a/0",
                    "x-apple.systempreferences:",
                ]
                .map(link)
                .into(),
            ),
            image("data:image/png;base64,AA", vec![]),
            image("file:///etc/passwd", vec![]),
            image("mailto:a@a.example", vec![]),
            // This opens the original page.
            block(BlockKind::Video {
                src: VideoRef::Link {
                    url: url("https://v.example/"),
                },
            }),
        ];
        let addresses = Addresses::in_texts(&[&blocks]);
        assert!(addresses.links.is_empty() && addresses.images.is_empty());
        assert!(addresses.media.is_empty());
    }

    /// The UI counts the blocks that it shows, so none is left out here, not even a second one or one
    /// that cannot be played.
    #[test]
    fn each_block_with_a_file_has_its_place() {
        let audio = |address: &str| block(BlockKind::Audio { src: url(address) });
        let video = |src| block(BlockKind::Video { src });
        let file = |address: &str| {
            let src = url(address);
            video(VideoRef::File { src })
        };
        let blocks = [
            audio("https://m.example/1.mp3"),
            video(VideoRef::YouTube {
                id: "aaaaaaaaaaa".into(),
            }),
            block(BlockKind::Quote {
                blocks: vec![file("https://m.example/2.mp4")],
            }),
            block(BlockKind::List {
                ordered: false,
                items: vec![vec![audio("https://m.example/1.mp3")]],
            }),
            block(BlockKind::Collapsible {
                summary: vec![],
                blocks: vec![audio("file:///etc/passwd")],
            }),
            file("https://m.example/3.mp4"),
        ];
        let expected = [
            "https://m.example/1.mp3",
            "https://m.example/2.mp4",
            "https://m.example/1.mp3",
            "file:///etc/passwd",
            "https://m.example/3.mp4",
        ];
        assert_eq!(
            Addresses::in_texts(&[&blocks]).media,
            expected.map(url).each_ref()
        );
        let view = ArticleView::new(
            Article {
                blocks: blocks.into(),
                audio: None,
                ..article(Metadata::default())
            },
            0,
            None,
        );
        let hashes = expected.map(|address| format!("{:08x}", hash_of(address)));
        assert_eq!(view.media, hashes);
        assert!(view.episode.is_none());
    }

    fn sourced<T>(value: T) -> Option<Sourced<T>> {
        let origin = Origin::Feed;
        Some(Sourced { value, origin })
    }

    fn article(metadata: Metadata) -> Article {
        Article {
            id: Uuid::nil(),
            feed_id: Uuid::nil(),
            item_key: "secret-key".into(),
            link: Some(url("https://a.example/post")),
            entry_link: Some(url("https://a.example/post")),
            content_source: ContentSource::Page,
            page_outdated: false,
            feed_version: FeedVersion::default(),
            metadata,
            tags: clean_tags(["Rust".to_owned()]),
            blocks: vec![image(
                "https://i.example/1",
                vec![link("https://a.example/1")],
            )],
            is_excerpt: false,
            feed_is_excerpt: false,
            feed_lacks_pictures: false,
            opening: None,
            site: "The feed".into(),
            saved: true,
            done: false,
            sources: vec![store::ArticleSource {
                feed_id: Uuid::nil(),
                title: "The feed".into(),
                discussion: Some(url("https://talk.example/1")),
                points: Some(7),
            }],
            topics: vec!["space"],
            audio: Some(Audio {
                url: url("https://cdn.example/1.mp3?token=secret"),
                seconds: Some(3_723),
            }),
            page_unused: false,
            no_pages: false,
            full_page: false,
            comment: None,
            icon: Some([0x0a; 32]),
            text_source: ContentSource::Page,
            history: History::default(),
        }
    }

    #[test]
    fn an_article_becomes_what_the_reader_shows() {
        let date = |at: &str, exact| {
            let at = at.parse().unwrap();
            sourced(ArticleDate { at, exact })
        };
        let view = ArticleView::new(
            article(Metadata {
                title: sourced("A title".into()),
                authors: sourced(vec!["Ann".into(), "Bo".into()]),
                published: date("2026-12-26T00:00:00Z", false),
                updated: date("2026-12-27T10:30:00Z", true),
                language: sourced("pt".into()),
                word_count: 12,
                ..Metadata::default()
            }),
            754,
            Some(PageError::Error(ErrorCode::Timeout)),
        );
        let shown = serde_json::to_value(view).unwrap();
        let expected = serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000000",
            "title": "A title",
            "opening": "",
            "authors": ["Ann", "Bo"],
            "site": "The feed",
            "url": "https://a.example/post",
            // Only the day is known.
            "published": "2026-12-26",
            "updated": "2026-12-27T10:30:00Z",
            "language": "pt",
            "tags": ["Rust"],
            "topics": ["space"],
            "wordCount": 12,
            "saved": true,
            "done": false,
            "isExcerpt": false,
            "pageError": "timeout",
            "missing": "update",
            "sources": [
                { "title": "The feed", "discussion": "https://talk.example/1", "points": 7 },
            ],
            "blocks": [{ "id": 0, "kind": { "Image": {
                "src": "https://i.example/1",
                "alt": "",
                "caption": [{ "Link": { "url": "https://a.example/1", "text": [{ "Text": "x" }] } }],
            } } }],
            "comment": null,
            "links": ["https://a.example/1"],
            "images": ["https://i.example/1"],
            // Never its address.
            "episode": { "hash": "d68f8312", "seconds": 3723, "position": 754 },
            "media": [],
            "version": null,
            "history": { "count": 0, "updatedAt": null, "compareWith": null, "waiting": null },
            "icon": "0a".repeat(32),
        });
        assert_eq!(shown, expected);
    }

    /// After those of the article, whose numbers stay the same when a comment comes or goes.
    #[test]
    fn a_comment_adds_its_own_addresses() {
        let mut article = article(Metadata::default());
        article.comment = Some(store::Comment {
            feed: "A blog".into(),
            host: Some("blog.example".into()),
            language: Some("es".into()),
            blocks: vec![image(
                "https://i.example/2",
                vec![
                    link("https://blog.example/1"),
                    link("https://a.example/1"),
                    link("javascript:alert(1)"),
                ],
            )],
            icon: Some([0xff; 32]),
        });
        let view = ArticleView::new(article, 0, None);
        assert_eq!(
            view.links,
            ["https://a.example/1", "https://blog.example/1"]
        );
        assert_eq!(view.images, ["https://i.example/1", "https://i.example/2"]);
        let comment = view.comment.unwrap();
        assert_eq!(
            (comment.feed.as_str(), comment.host.as_deref()),
            ("A blog", Some("blog.example"))
        );
        assert_eq!(comment.language.as_deref(), Some("es"));
        assert_eq!(comment.icon, Some("ff".repeat(32)));
        assert_eq!(comment.blocks.len(), 1);
    }

    #[test]
    fn what_is_missing_without_the_page() {
        let failed = Some(PageError::Error(ErrorCode::Server));
        // What is shown, what the feed gave, and whether that lacks pictures.
        for (shown, feed, lacks_pictures, expected) in [
            (true, true, false, Missing::Article),
            (true, true, true, Missing::Article),
            (false, true, false, Missing::Update),
            (false, true, true, Missing::Update),
            (false, false, true, Missing::Pictures),
            (false, false, false, Missing::Page),
        ] {
            let article = |page_unused| Article {
                is_excerpt: shown,
                text_source: match feed && !shown {
                    true => ContentSource::Page,
                    false => ContentSource::Feed,
                },
                feed_is_excerpt: feed,
                feed_lacks_pictures: lacks_pictures,
                page_unused,
                ..article(Metadata::default())
            };
            let of = |article, error| {
                let view = ArticleView::new(article, 0, error);
                (view.page_error, view.missing)
            };
            assert_eq!(of(article(false), None), (None, None));
            assert_eq!(of(article(false), failed), (failed, Some(expected)));
            let unusable = Some(PageError::Instead(Instead::Unusable));
            assert_eq!(of(article(true), None), (unusable, Some(expected)));
            assert_eq!(of(article(true), failed), (failed, Some(expected)));
            // A saved text of the page, whatever its feed gives by now.
            let saved = Article {
                text_source: ContentSource::Page,
                ..article(false)
            };
            let expected = if shown { expected } else { Missing::Update };
            assert_eq!(of(saved, failed), (failed, Some(expected)));
        }
    }

    #[test]
    fn a_discussion_is_always_a_web_page() {
        let mut article = article(Metadata::default());
        article.sources[0].discussion = Some(url("file:///etc/passwd"));
        assert_eq!(
            ArticleView::new(article, 0, None).sources[0].discussion,
            None
        );
    }

    #[test]
    fn a_feed_never_shows_its_address() {
        let now = Timestamp::now();
        let info = |paused_until| store::FeedInfo {
            own_title: "a.example".into(),
            site: Some(url("https://a.example/")),
            private: true,
            at_home: true,
            full_page: true,
            no_pages: true,
            interval: Some(Interval::H3),
            checked_every: Duration::from_hours(3),
            paused_until: Some(paused_until),
            last_error: None,
            stopped: Some(store::Stopped {
                at: now,
                since: now - SignedDuration::from_hours(24 * 40),
            }),
            icon: Some([0x1b; 32]),
            topics: vec!["rust"],
            topic_choice: store::FeedTopic::Chosen("rust"),
            lost_topics: true,
            ..feed("https://u:secret@a.example/secret?token=secret")
        };
        let later = now + SignedDuration::from_hours(1);
        let shown = serde_json::to_value(FeedInfo::from(info(later))).unwrap();
        let expected = serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000000",
            "title": "Mine",
            "ownTitle": "a.example",
            "named": true,
            "site": "https://a.example/",
            "important": false,
            "private": true,
            "atHome": true,
            "host": null,
            "fullPage": true,
            "canLoadPages": false,
            "interval": "h3",
            "checkedEvery": 180,
            "pausedUntil": later.to_string(),
            "lastError": null,
            "stopped": {
                "since": (now - SignedDuration::from_hours(24 * 40)).to_string(),
                "canLook": true,
                "replacement": null,
            },
            "icon": "1b".repeat(32),
            "topics": ["rust"],
            "topicChoice": { "type": "topic", "id": "rust" },
            "lostTopics": true,
        });
        assert_eq!(shown, expected);
        // A pause that is over is none.
        assert_eq!(FeedInfo::from(info(now)).paused_until, None);
        // Nor is one that was set while the clock was wrong: core does not wait for it.
        let wrong = now + SignedDuration::from_hours(24 * 365);
        assert_eq!(FeedInfo::from(info(wrong)).paused_until, None);
    }

    #[test]
    fn an_article_without_metadata_still_has_a_view() {
        let view = ArticleView::new(article(Metadata::default()), 0, None);
        assert_eq!((view.title.as_str(), view.site.as_str()), ("", "The feed"));
        assert_eq!((view.published, view.language), (None, None));
    }

    #[test]
    fn the_original_page_is_always_a_web_page() {
        let mut article = article(Metadata::default());
        assert_eq!(original(&article), Some(&url("https://a.example/post")));

        article.link = Some(url("mailto:a@a.example"));
        assert_eq!(original(&article), None);
        article.metadata.canonical = sourced(url("https://a.example/canonical"));
        assert_eq!(
            original(&article),
            Some(&url("https://a.example/canonical"))
        );
        article.metadata.canonical = sourced(url("file:///etc/passwd"));
        assert_eq!(ArticleView::new(article, 0, None).url, None);
    }
}
