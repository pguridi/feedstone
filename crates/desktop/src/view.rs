//! Turns core's articles into what the reader gets.

use std::collections::HashSet;

use feedstone_core::{
    blocks::{Block, BlockKind, Inline},
    extract::metadata::{ArticleDate, Sourced},
    fetch::is_web,
    store::{Article, ArticleSummary, Feed},
};
use jiff::tz::TimeZone;
use url::Url;

use crate::api::{ArticleView, Card, ErrorCode, FeedInfo};

/// The addresses in an article, each once and in reading order. The UI names one by its position,
/// so it never chooses an address itself.
#[derive(Default)]
pub struct Addresses<'a> {
    pub links: Vec<&'a Url>,
    pub images: Vec<&'a Url>,
}

impl<'a> Addresses<'a> {
    pub fn of(blocks: &'a [Block]) -> Self {
        let mut addresses = Self::default();
        addresses.add_blocks(blocks);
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
                // Video and audio open the original page.
                BlockKind::Code { .. }
                | BlockKind::Divider
                | BlockKind::Video { .. }
                | BlockKind::Audio { .. } => {}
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
/// its canonical one.
pub fn original(article: &Article) -> Option<&Url> {
    let canonical = article
        .metadata
        .canonical
        .as_ref()
        .map(|found| &found.value);
    let links = [article.link.as_ref(), canonical];
    links.into_iter().flatten().find(|url| is_web(url))
}

/// What the reader shows besides the article itself.
pub struct State {
    pub feed_title: String,
    pub saved: bool,
    pub done: bool,
    pub is_excerpt: bool,
    /// Why the page of the article could not be loaded.
    pub page_error: Option<ErrorCode>,
}

impl ArticleView {
    /// A missing title stays empty: the UI has the words for it.
    pub fn new(article: Article, state: State) -> Self {
        let texts = |urls: Vec<&Url>| urls.into_iter().map(Url::to_string).collect();
        let addresses = Addresses::of(&article.blocks);
        let (links, images) = (texts(addresses.links), texts(addresses.images));
        let url = original(&article).map(Url::to_string);
        let metadata = article.metadata;
        ArticleView {
            id: article.id.to_string(),
            title: value(metadata.title).unwrap_or_default(),
            authors: value(metadata.authors).unwrap_or_default(),
            site: value(metadata.site_name).unwrap_or(state.feed_title),
            url,
            published: value(metadata.published).map(date),
            updated: value(metadata.updated).map(date),
            language: value(metadata.language),
            tags: article.tags.into_iter().map(|tag| tag.display).collect(),
            word_count: metadata.word_count,
            saved: state.saved,
            done: state.done,
            is_excerpt: state.is_excerpt,
            page_error: state.page_error,
            blocks: article.blocks,
            links,
            images,
        }
    }
}

impl From<ArticleSummary> for Card {
    fn from(article: ArticleSummary) -> Self {
        Card {
            id: article.id.to_string(),
            title: article.title.unwrap_or_default(),
            site: article.site_name.unwrap_or_default(),
            author: None,
            date: article.sort_date.to_string(),
            tags: article.tags.into_iter().map(|tag| tag.display).collect(),
            read: article.read,
            saved: false,
            reason: None,
        }
    }
}

impl From<Feed> for FeedInfo {
    /// Never with its address, which may hold a token.
    fn from(feed: Feed) -> Self {
        FeedInfo {
            id: feed.id.to_string(),
            title: feed.title,
            site: None,
            important: false,
            unread: 0,
            last_error: None,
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
    use feedstone_core::blocks::{Cell, VideoRef};
    use feedstone_core::extract::metadata::{Metadata, Origin};
    use feedstone_core::extract::tags::clean_tags;
    use feedstone_core::store::{NewItem, Saved, Store};
    use uuid::Uuid;

    use super::*;

    fn url(text: &str) -> Url {
        text.parse().unwrap()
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
        let addresses = Addresses::of(&blocks);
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
    fn other_schemes_and_media_are_left_out() {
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
            // These open the original page.
            block(BlockKind::Video {
                src: VideoRef::Link {
                    url: url("https://v.example/"),
                },
            }),
            block(BlockKind::Audio {
                src: url("https://v.example/a.mp3"),
            }),
        ];
        let addresses = Addresses::of(&blocks);
        assert!(addresses.links.is_empty() && addresses.images.is_empty());
    }

    fn sourced<T>(value: T) -> Option<Sourced<T>> {
        let origin = Origin::Feed;
        Some(Sourced { value, origin })
    }

    /// An article as the store gives it.
    fn article(metadata: Metadata) -> Article {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        std::fs::create_dir(&folder).unwrap();
        let store = Store::open(&folder.join("test.db")).unwrap();
        let feed = url("https://a.example/feed");
        let item = NewItem {
            feed_id: store.add_feed(&feed, "The feed").unwrap(),
            item_key: "secret-key".into(),
            link: Some(url("https://a.example/post")),
            metadata,
            tags: clean_tags(["Rust".to_owned()]),
            blocks: vec![image(
                "https://i.example/1",
                vec![link("https://a.example/1")],
            )],
            text: String::new(),
        };
        let Saved::Created(id) = store.save_item(item).unwrap() else {
            panic!("expected a new article");
        };
        let mut article = store.article(id).unwrap().unwrap();
        article.id = Uuid::nil();
        let _ = std::fs::remove_dir_all(folder);
        article
    }

    fn state() -> State {
        State {
            feed_title: "The feed".into(),
            saved: true,
            done: false,
            is_excerpt: false,
            page_error: Some(ErrorCode::Timeout),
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
                site_name: sourced("A site".into()),
                word_count: 12,
                ..Metadata::default()
            }),
            state(),
        );
        let shown = serde_json::to_value(view).unwrap();
        let expected = serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000000",
            "title": "A title",
            "authors": ["Ann", "Bo"],
            "site": "A site",
            "url": "https://a.example/post",
            // Only the day is known.
            "published": "2026-12-26",
            "updated": "2026-12-27T10:30:00Z",
            "language": "pt",
            "tags": ["Rust"],
            "wordCount": 12,
            "saved": true,
            "done": false,
            "isExcerpt": false,
            "pageError": "timeout",
            "blocks": [{ "id": 0, "kind": { "Image": {
                "src": "https://i.example/1",
                "alt": "",
                "caption": [{ "Link": { "url": "https://a.example/1", "text": [{ "Text": "x" }] } }],
            } } }],
            "links": ["https://a.example/1"],
            "images": ["https://i.example/1"],
        });
        assert_eq!(shown, expected);
    }

    #[test]
    fn an_article_without_metadata_still_has_a_view() {
        let view = ArticleView::new(article(Metadata::default()), state());
        assert_eq!((view.title.as_str(), view.site.as_str()), ("", "The feed"));
        assert_eq!((view.published, view.language), (None, None));
    }

    #[test]
    fn the_original_page_is_always_a_web_page() {
        let mut article = article(Metadata::default());
        assert_eq!(original(&article), Some(&url("https://a.example/post")));

        article.link = Some(url("mailto:a@a.example"));
        article.metadata.canonical = None;
        assert_eq!(original(&article), None);
        article.metadata.canonical = sourced(url("https://a.example/canonical"));
        assert_eq!(
            original(&article),
            Some(&url("https://a.example/canonical"))
        );
        article.metadata.canonical = sourced(url("file:///etc/passwd"));
        assert_eq!(ArticleView::new(article, state()).url, None);
    }
}
