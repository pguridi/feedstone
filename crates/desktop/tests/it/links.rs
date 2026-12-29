//! Opening links, through the commands. Nothing reaches the real browser.

use std::io;

use crate::common::{self, Folder};
use feedstone_core::{
    blocks::{Block, BlockKind, Inline},
    extract::metadata::Metadata,
    store::{NewItem, Saved, Store},
};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const LINKS: [&str; 4] = [
    "https://a.example/one?a=b&c=$(id);'",
    "http://a.example/two",
    "mailto:someone@a.example",
    "javascript:alert(1)",
];

struct Setup {
    app: common::Setup,
    store: Store,
    feed: Uuid,
}

impl Setup {
    fn new() -> Self {
        Self::with_browser(|| Ok(()))
    }

    fn with_browser(start: fn() -> io::Result<()>) -> Self {
        let app = common::Setup::open(Folder::new(), start);
        let store = app.store();
        let feed = "https://a.example/feed".parse().unwrap();
        let feed = store.add_feed(&feed, "A", None).unwrap();
        Setup { app, store, feed }
    }

    /// Saves the one article of these tests, or replaces its content.
    fn save(&self, link: Option<&str>, links: &[&str]) -> String {
        let text = links.iter().map(|url| Inline::Link {
            url: url.parse().unwrap(),
            text: vec![Inline::Text("x".into())],
        });
        let item = NewItem {
            is_excerpt: false,
            lacks_pictures: false,
            discussion: None,
            points: None,
            audio: None,
            origin: None,
            feed_id: self.feed,
            item_key: "a".into(),
            link: link.map(|link| link.parse().unwrap()),
            metadata: Metadata::default(),
            tags: vec![],
            blocks: vec![Block {
                id: 0,
                kind: BlockKind::Paragraph {
                    text: text.collect(),
                },
            }],
            text: String::new(),
        };
        let saved = self.store.save_item(item).unwrap();
        let (Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id)) = saved else {
            panic!("one item is within the limits");
        };
        id.to_string()
    }

    fn open_link(&self, article: &str, link: Value, url: &str) -> Result<Value, Value> {
        let args = json!({ "articleId": article, "link": link, "url": url });
        self.app.call("open_link", args)
    }

    fn open_original(&self, article: &str) -> Result<Value, Value> {
        self.app.call("open_original", json!({ "id": article }))
    }

    fn opened(&self) -> Vec<String> {
        self.app.opened.lock().unwrap().clone()
    }
}

#[test]
fn a_link_opens_when_its_number_and_address_match() {
    let setup = Setup::new();
    let article = setup.save(None, &LINKS);
    // As the UI has them: reading an address can change how it is written.
    let links = LINKS.map(|link| link.parse::<Url>().unwrap().to_string());
    for (number, url) in links[..3].iter().enumerate() {
        let result = setup.open_link(&article, json!(number), url);
        assert_eq!(result, Ok(json!(null)), "{url}");
    }
    assert_eq!(setup.opened(), links[..3]);
}

#[test]
fn anything_else_opens_nothing_and_repeats_no_address() {
    let setup = Setup::new();
    let article = setup.save(None, &LINKS);
    let unknown = Uuid::now_v7().to_string();
    for (article, link, url) in [
        (article.as_str(), json!(0), LINKS[1]),
        (&article, json!(1), "http://a.example/two/"),
        (&article, json!(1), "HTTP://a.example/two"),
        (&article, json!(1), " http://a.example/two"),
        (&article, json!(1), ""),
        (&article, json!(0), "https://evil.example/"),
        (&article, json!(3), LINKS[3]),
        (&article, json!(4), LINKS[1]),
        (&article, json!(u32::MAX), LINKS[1]),
        (&unknown, json!(1), LINKS[1]),
        ("../../etc/passwd", json!(1), LINKS[1]),
        ("", json!(1), LINKS[1]),
    ] {
        let result = setup.open_link(article, link.clone(), url);
        assert_eq!(result, Err(json!("not_found")), "{article} {link} {url}");
    }
    for link in [json!(-1), json!(1.5), json!("1"), json!(null)] {
        assert!(setup.open_link(&article, link, LINKS[1]).is_err());
    }
    assert!(setup.opened().is_empty());
}

#[test]
fn an_update_cannot_swap_the_target() {
    let setup = Setup::new();
    let (good, evil) = ("https://good.example/", "https://evil.example/");
    let article = setup.save(None, &[good]);
    assert_eq!(setup.save(None, &[evil, good]), article);
    let result = setup.open_link(&article, json!(0), good);
    assert_eq!(result, Err(json!("not_found")));
    assert!(setup.opened().is_empty());
    assert!(setup.open_link(&article, json!(1), good).is_ok());
}

#[test]
fn the_original_page_opens_by_article() {
    let setup = Setup::new();
    let page = "https://a.example/post";
    let article = setup.save(Some(page), &[]);
    assert!(setup.open_original(&article).is_ok());
    assert_eq!(setup.opened(), [page]);

    for link in [None, Some("mailto:a@a.example"), Some("file:///etc/passwd")] {
        assert_eq!(setup.save(link, &[]), article);
        let result = setup.open_original(&article);
        assert_eq!(result, Err(json!("not_found")), "{link:?}");
    }
    let unknown = Uuid::now_v7().to_string();
    assert_eq!(setup.open_original(&unknown), Err(json!("not_found")));
    assert_eq!(setup.opened().len(), 1);
}

#[test]
fn a_browser_that_does_not_start_is_reported() {
    let setup = Setup::with_browser(|| Err(io::Error::other("https://a.example/secret")));
    let article = setup.save(Some(LINKS[1]), &LINKS);
    let result = setup.open_link(&article, json!(1), LINKS[1]);
    assert_eq!(result, Err(json!("unknown")));
    assert_eq!(setup.open_original(&article), Err(json!("unknown")));
}
