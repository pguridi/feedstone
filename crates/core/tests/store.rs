//! Storage, tested through real SQLite files.

use std::fs;
use std::path::PathBuf;

use feedstone_core::blocks::{Block, BlockKind, Inline, plain_text};
use feedstone_core::extract::convert::convert_html;
use feedstone_core::extract::metadata::{ArticleDate, Metadata, Origin, Sourced};
use feedstone_core::extract::tags::{PublisherTag, clean_tags};
use feedstone_core::store::{
    Article, ContentSource, Feed, FetchState, NewItem, Saved, Store, StoreError, normalize_link,
};
use jiff::{SignedDuration, Timestamp};
use url::Url;
use uuid::Uuid;

/// A store in its own folder, which is removed afterwards.
struct TestStore {
    folder: PathBuf,
    store: Store,
}

impl TestStore {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        fs::create_dir(&folder).unwrap();
        let store = Store::open(&folder.join("test.db")).unwrap();
        TestStore { folder, store }
    }

    /// Opens the same file again, as after a restart.
    fn reopened(&self) -> Store {
        Store::open(&self.folder.join("test.db")).unwrap()
    }

    fn feed(&self, name: &str) -> Uuid {
        let link = url(&format!("https://{name}.example/feed"));
        self.store.add_feed(&link, name).unwrap()
    }

    fn created(&self, item: NewItem) -> Uuid {
        match self.store.save_item(item).unwrap() {
            Saved::Created(id) => id,
            other => panic!("expected a new article, got {other:?}"),
        }
    }

    fn article(&self, id: Uuid) -> Article {
        self.store.article(id).unwrap().unwrap()
    }

    /// Saves the page of an article, as when it is opened.
    fn save_page(&self, id: Uuid) {
        let blocks = page_blocks();
        let text = plain_text(&blocks);
        let tags = tags(&["page tag"]);
        let version = self.article(id).feed_version;
        self.store
            .save_page(id, version, full_metadata(), tags, blocks, text)
            .unwrap();
    }

    /// Checks that the article holds what `save_page` saved.
    fn assert_holds_page(&self, id: Uuid) {
        let article = self.article(id);
        assert_eq!(article.content_source, ContentSource::Page);
        assert_eq!(article.metadata, full_metadata());
        assert_eq!(article.tags, tags(&["page tag"]));
        assert_eq!(article.blocks, page_blocks());
    }

    fn tags(&self, article: Uuid) -> Vec<String> {
        let article = self.article(article);
        article.tags.into_iter().map(|tag| tag.display).collect()
    }

    fn titles(&self) -> Vec<String> {
        let latest = self.store.latest(100).unwrap();
        latest.into_iter().filter_map(|one| one.title).collect()
    }

    fn is_read(&self, article: Uuid) -> bool {
        let latest = self.store.latest(100).unwrap();
        latest.iter().find(|one| one.id == article).unwrap().read
    }
}

impl Drop for TestStore {
    fn drop(&mut self) {
        // Windows refuses while the database is open; the system cleans up its temporary folder.
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn url(link: &str) -> Url {
    Url::parse(link).unwrap()
}

fn time(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn sourced<T>(value: T, origin: Origin) -> Option<Sourced<T>> {
    Some(Sourced { value, origin })
}

fn tags(names: &[&str]) -> Vec<PublisherTag> {
    clean_tags(names.iter().map(|name| name.to_string()))
}

/// An item with a title and a paragraph, whose link is made from its key.
fn item(feed_id: Uuid, key: &str) -> NewItem {
    let blocks = vec![Block {
        id: 0,
        kind: BlockKind::Paragraph {
            text: vec![Inline::Text(format!("Text of {key}"))],
        },
    }];
    NewItem {
        feed_id,
        item_key: key.into(),
        link: Some(url(&format!("https://news.example/{key}"))),
        metadata: Metadata {
            title: sourced(key.into(), Origin::Feed),
            ..Metadata::default()
        },
        tags: vec![],
        text: plain_text(&blocks),
        blocks,
    }
}

fn published(mut item: NewItem, at: &str) -> NewItem {
    let date = ArticleDate {
        at: time(at),
        exact: true,
    };
    item.metadata.published = sourced(date, Origin::Feed);
    item
}

fn page_blocks() -> Vec<Block> {
    let html = "<h2>Full</h2><p>All of the text.</p>";
    convert_html(html, &url("https://news.example/a"))
}

fn full_metadata() -> Metadata {
    Metadata {
        title: sourced("Año nuevo 🎉".into(), Origin::JsonLd),
        authors: sourced(vec!["Zoe".into(), "Ana".into(), "Zoe".into()], Origin::Meta),
        published: sourced(
            ArticleDate {
                at: time("2026-12-27T10:00:00.123456789Z"),
                exact: true,
            },
            Origin::Feed,
        ),
        updated: sourced(
            ArticleDate {
                at: time("9999-12-30T00:00:00Z"),
                exact: false,
            },
            Origin::Markup,
        ),
        description: sourced("Before\0after".into(), Origin::Meta),
        image: sourced(url("https://news.example/a.jpg?x=1#y"), Origin::JsonLd),
        language: sourced("es".into(), Origin::Detected),
        site_name: sourced("News".into(), Origin::Meta),
        section: sourced("World".into(), Origin::JsonLd),
        kind: sourced("article".into(), Origin::Meta),
        canonical: sourced(url("https://news.example/a"), Origin::Meta),
        // As many as the text of `page_blocks` has.
        word_count: 5,
    }
}

#[test]
fn everything_saved_reads_back_equal() {
    let t = TestStore::new();
    let html = "<h1>T</h1><ul><li>a<ol><li>b</li></ol></li></ul><pre>x\n  y</pre>\
        <table><tr><th>h</th><td>d</td></tr></table><p><b>s</b> <a href='/l'>l</a></p>";
    let blocks = convert_html(html, &url("https://news.example/a"));
    let new = NewItem {
        metadata: full_metadata(),
        tags: tags(&["Zeta", "Año", "beta"]),
        text: plain_text(&blocks),
        blocks: blocks.clone(),
        ..item(t.feed("a"), "a")
    };
    let id = t.created(new);

    for store in [&t.store, &t.reopened()] {
        let article = store.article(id).unwrap().unwrap();
        assert_eq!(article.id, id);
        assert_eq!(article.metadata, full_metadata());
        assert_eq!(article.tags, tags(&["Zeta", "Año", "beta"]));
        assert_eq!(article.blocks, blocks);
    }
}

#[test]
fn missing_values_stay_missing() {
    let t = TestStore::new();
    let empty = NewItem {
        link: None,
        metadata: Metadata::default(),
        blocks: vec![],
        text: String::new(),
        ..item(t.feed("a"), "a")
    };
    let id = t.created(empty);
    let article = t.article(id);
    assert_eq!(article.metadata, Metadata::default());
    assert_eq!((article.tags, article.blocks), (vec![], vec![]));
}

#[test]
fn deeply_nested_blocks_read_back_equal() {
    let t = TestStore::new();
    let html = format!("{}<b><i><a href='/x'>x", "<blockquote><ul><li>".repeat(50));
    let blocks = convert_html(&html, &url("https://news.example/"));
    let id = t.created(NewItem {
        blocks: blocks.clone(),
        ..item(t.feed("a"), "a")
    });
    assert_eq!(t.article(id).blocks, blocks);
}

#[test]
fn an_article_says_where_it_came_from() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let link = Some(url("https://news.example/a?utm_source=rss#part"));
    let id = t.created(NewItem {
        link: link.clone(),
        ..item(feed, "a")
    });
    let article = t.article(id);
    assert_eq!((article.feed_id, article.item_key.as_str()), (feed, "a"));
    assert_eq!(article.link, link);
    assert_eq!(article.content_source, ContentSource::Feed);
    assert!(!article.page_outdated);

    // The feed changed the item's ID, and has no item with the old one any more.
    let renamed = NewItem {
        item_key: "b".into(),
        ..item(feed, "a")
    };
    assert_eq!(t.store.save_item(renamed).unwrap(), Saved::Unchanged(id));
    assert_eq!(t.article(id).item_key, "b");
}

#[test]
fn a_page_replaces_the_feeds_text_and_the_article_stays_read() {
    let t = TestStore::new();
    let id = t.created(item(t.feed("a"), "a"));
    t.store.mark_read(id).unwrap();
    t.save_page(id);
    t.assert_holds_page(id);
    assert!(!t.article(id).page_outdated);
    assert!(t.is_read(id));
}

#[test]
fn an_unchanged_entry_keeps_the_page() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(item(feed, "a"));
    t.save_page(id);
    let again = t.reopened().save_item(item(feed, "a")).unwrap();
    assert_eq!(again, Saved::Unchanged(id));
    t.assert_holds_page(id);
    assert!(!t.article(id).page_outdated);
}

#[test]
fn an_edit_is_seen_at_once_and_makes_the_page_outdated() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let mut first = published(item(feed, "Tpyo title"), "2024-01-01T00:00:00Z");
    first.tags = tags(&["first"]);
    let id = t.created(first);
    let blocks = page_blocks();
    let text = plain_text(&blocks);
    let version = t.article(id).feed_version;
    // The page itself says neither a title nor a date.
    let page = Metadata {
        description: sourced("From the page".into(), Origin::Meta),
        ..Metadata::default()
    };
    t.store
        .save_page(id, version, page, tags(&["page tag"]), blocks, text)
        .unwrap();

    let edited = || {
        let mut edited = published(item(feed, "Tpyo title"), "2025-01-01T00:00:00Z");
        edited.metadata.title = sourced("Correct title".into(), Origin::Feed);
        edited.metadata.authors = sourced(vec!["Eva".into()], Origin::Feed);
        edited.tags = tags(&["second"]);
        edited
    };
    assert_eq!(t.store.save_item(edited()).unwrap(), Saved::Updated(id));
    assert_eq!(t.store.save_item(edited()).unwrap(), Saved::Unchanged(id));

    let article = t.article(id);
    assert_eq!(article.metadata.title, edited().metadata.title);
    assert_eq!(article.metadata.authors, edited().metadata.authors);
    assert_eq!(article.metadata.description.unwrap().value, "From the page");
    assert_eq!(article.tags, tags(&["second", "page tag"]));
    assert_eq!(article.blocks, page_blocks());
    assert!(article.page_outdated);
    let summary = t.store.latest(1).unwrap().remove(0);
    assert_eq!(summary.title.as_deref(), Some("Correct title"));
    assert_eq!(summary.sort_date, time("2025-01-01T00:00:00Z"));
    assert_eq!(summary.tags, tags(&["second", "page tag"]));

    t.save_page(id);
    assert!(!t.article(id).page_outdated);
}

#[test]
fn a_page_loaded_before_an_edit_is_kept_but_outdated() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(item(feed, "a"));
    let version = t.article(id).feed_version;
    let edited = NewItem {
        tags: tags(&["edited"]),
        ..item(feed, "a")
    };
    t.store.save_item(edited).unwrap();
    assert_ne!(t.article(id).feed_version, version);

    let blocks = page_blocks();
    let text = plain_text(&blocks);
    t.store
        .save_page(id, version, full_metadata(), vec![], blocks, text)
        .unwrap();
    let article = t.article(id);
    assert_eq!(article.blocks, page_blocks());
    assert_eq!(article.tags, tags(&["edited"]));
    assert!(article.page_outdated);
    let version = article.feed_version;
    t.store
        .save_page(
            id,
            version,
            full_metadata(),
            vec![],
            page_blocks(),
            String::new(),
        )
        .unwrap();
    assert!(!t.article(id).page_outdated);
}

#[test]
fn the_more_complete_text_is_shown() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let long = |words: usize| {
        let blocks = vec![Block {
            id: 0,
            kind: BlockKind::Paragraph {
                text: vec![Inline::Text("word ".repeat(words))],
            },
        }];
        let mut new = item(feed, "a");
        new.metadata.word_count = u32::try_from(words).unwrap();
        new.text = plain_text(&blocks);
        new.blocks = blocks;
        new
    };
    let id = t.created(long(100));
    // A page that shows only its start, as behind a paywall.
    t.save_page(id);
    let article = t.article(id);
    assert_eq!(article.blocks, long(100).blocks);
    assert_eq!(article.metadata.word_count, 100);
    assert_eq!(article.metadata.title, full_metadata().title);
    // It was loaded, so there is no reason to load it again.
    assert_eq!(article.content_source, ContentSource::Page);
    assert!(!article.page_outdated);

    // Either side may change which one is more complete.
    let mut full = page_blocks();
    full.extend(long(200).blocks);
    let text = plain_text(&full);
    let version = article.feed_version;
    t.store
        .save_page(id, version, full_metadata(), vec![], full.clone(), text)
        .unwrap();
    assert_eq!(t.article(id).blocks, full);
    t.store.save_item(long(300)).unwrap();
    assert_eq!(t.article(id).blocks, long(300).blocks);
}

#[test]
fn saving_pages_never_changes_which_tags_are_site_wide() {
    let t = TestStore::new();
    let id = save_tagged(&t, 10, 6);
    let latest = t.store.latest(100).unwrap();
    let (other, untouched) = (latest[5].id, latest[6].id);
    // The second page has the hidden tag itself.
    for (id, page_tags) in [
        (id, ["Page only"].as_slice()),
        (other, &["Page only", "Site"]),
    ] {
        let shown = t.article(id);
        let page_tags = [shown.tags, tags(page_tags)].concat();
        let (version, metadata) = (shown.feed_version, Metadata::default());
        t.store
            .save_page(id, version, metadata, page_tags, vec![], String::new())
            .unwrap();
    }
    assert_eq!(t.tags(id), ["own", "Page only"]);
    assert_eq!(t.tags(other), ["Page only"]);
    assert_eq!(t.tags(untouched), [""; 0]);
}

#[test]
fn a_new_item_id_finds_an_article_whose_page_has_another_title() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(item(feed, "a"));
    t.save_page(id);
    let renamed = NewItem {
        item_key: "b".into(),
        ..item(feed, "a")
    };
    assert_eq!(t.store.save_item(renamed).unwrap(), Saved::Unchanged(id));
    t.assert_holds_page(id);
}

#[test]
fn an_unknown_article_is_none() {
    let t = TestStore::new();
    assert_eq!(t.store.article(Uuid::now_v7()).unwrap(), None);
}

#[test]
fn the_same_item_twice_is_unchanged() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let new = || NewItem {
        metadata: full_metadata(),
        tags: tags(&["one", "two"]),
        ..item(feed, "a")
    };
    let id = t.created(new());
    assert_eq!(t.store.save_item(new()).unwrap(), Saved::Unchanged(id));
    assert_eq!(t.titles().len(), 1);
}

#[test]
fn an_edited_item_is_updated_and_stays_read() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(NewItem {
        metadata: full_metadata(),
        tags: tags(&["one", "two"]),
        ..item(feed, "a")
    });
    assert!(!t.is_read(id));
    t.store.mark_read(id).unwrap();
    assert!(t.is_read(id));

    let mut edited = item(feed, "a");
    edited.metadata.title = sourced("Edited".into(), Origin::Feed);
    edited.metadata.authors = sourced(vec!["Eva".into()], Origin::Feed);
    edited.tags = tags(&["three"]);
    let (metadata, blocks) = (edited.metadata.clone(), edited.blocks.clone());
    assert_eq!(t.store.save_item(edited).unwrap(), Saved::Updated(id));

    let article = t.article(id);
    assert_eq!(article.metadata, metadata);
    assert_eq!(article.blocks, blocks);
    assert_eq!(article.tags, tags(&["three"]));
    assert!(t.is_read(id));
}

#[test]
fn each_kind_of_edit_is_noticed() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(item(feed, "a"));
    let edits: [fn(&mut NewItem); 4] = [
        |item| item.metadata.word_count += 1,
        |item| item.tags = tags(&["new"]),
        |item| item.blocks.clear(),
        |item| item.link = Some(url("https://news.example/moved")),
    ];
    for (n, edit) in edits.iter().enumerate() {
        let mut edited = item(feed, "a");
        edit(&mut edited);
        assert_eq!(
            t.store.save_item(edited).unwrap(),
            Saved::Updated(id),
            "{n}"
        );
        let restored = t.store.save_item(item(feed, "a")).unwrap();
        assert_eq!(restored, Saved::Updated(id), "{n}");
    }
}

#[test]
fn a_new_item_id_with_the_same_link_and_title_is_the_same_article() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(item(feed, "a"));
    t.store.mark_read(id).unwrap();

    let renamed = |key: &str| NewItem {
        item_key: key.into(),
        link: Some(url("https://news.example/a?utm_source=rss#top")),
        ..item(feed, "a")
    };
    assert_eq!(
        t.store.save_item(renamed("b")).unwrap(),
        Saved::Unchanged(id)
    );
    let mut edited = renamed("c");
    edited.metadata.word_count = 7;
    assert_eq!(t.store.save_item(edited).unwrap(), Saved::Updated(id));
    assert_eq!(t.titles(), ["a"]);
    assert!(t.is_read(id));
}

#[test]
fn an_item_keeps_its_article_when_its_link_becomes_another_items() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let first = t.created(item(feed, "a"));
    let second = t.created(item(feed, "b"));
    let moved = NewItem {
        link: item(feed, "a").link,
        ..item(feed, "b")
    };
    assert_eq!(t.store.save_item(moved).unwrap(), Saved::Updated(second));
    let again = t.store.save_item(item(feed, "a")).unwrap();
    assert_eq!(again, Saved::Unchanged(first));
}

/// Saves items twice, as two refreshes do, and checks that the second changes nothing.
fn save_twice(t: &TestStore, items: impl Fn() -> Vec<NewItem>) -> Vec<Uuid> {
    let ids: Vec<_> = items().into_iter().map(|item| t.created(item)).collect();
    for (item, id) in items().into_iter().zip(&ids) {
        assert_eq!(t.store.save_item(item).unwrap(), Saved::Unchanged(*id));
    }
    ids
}

#[test]
fn podcast_entries_that_link_to_one_page_stay_apart() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let episodes = || {
        let episode = |n| NewItem {
            link: Some(url("https://podcast.example/")),
            ..item(feed, &format!("Episode {n}"))
        };
        (0..10).map(episode).collect()
    };
    save_twice(&t, episodes);
    assert_eq!(t.titles().len(), 10);
}

#[test]
fn changelog_entries_that_differ_in_the_fragment_stay_apart() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let versions = || {
        let version = |n| NewItem {
            link: Some(url(&format!("https://app.example/changelog#v{n}"))),
            ..item(feed, &format!("Version {n}"))
        };
        (0..3).map(version).collect()
    };
    save_twice(&t, versions);
    assert_eq!(t.titles().len(), 3);
}

#[test]
fn a_feed_that_changes_all_its_ids_gives_no_new_articles() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let titles = ["One  Two", "Three", "Four"];
    let entry = |n: usize, prefix: &str, title: &str| {
        let mut new = item(feed, &format!("{n}"));
        new.item_key = format!("{prefix}{n}");
        new.metadata.title = sourced(title.into(), Origin::Feed);
        new
    };
    let first: Vec<_> = (0..3)
        .map(|n| t.created(entry(n, "old-", titles[n])))
        .collect();
    for prefix in ["new-", "newer-"] {
        for (n, id) in first.iter().enumerate() {
            let saved = t.store.save_item(entry(n, prefix, titles[n])).unwrap();
            assert_eq!(saved, Saved::Unchanged(*id));
        }
    }
    // Only case and spaces differ, so it is an edit of the same article. Later IDs see that edit.
    let edited = |prefix| t.store.save_item(entry(0, prefix, " one TWO ")).unwrap();
    assert_eq!(edited("newest-"), Saved::Updated(first[0]));
    assert_eq!(edited("latest-"), Saved::Unchanged(first[0]));
    assert_eq!(t.titles().len(), 3);
}

#[test]
fn a_new_item_id_without_a_title_is_a_new_article() {
    let t = TestStore::new();
    let feed = t.feed("a");
    for key in ["a", "b"] {
        t.created(NewItem {
            metadata: Metadata::default(),
            link: Some(url("https://podcast.example/")),
            ..item(feed, key)
        });
    }
}

#[test]
fn items_without_a_link_are_told_apart_by_id() {
    let t = TestStore::new();
    let feed = t.feed("a");
    for key in ["a", "b"] {
        t.created(NewItem {
            link: None,
            ..item(feed, key)
        });
    }
    assert_eq!(t.titles().len(), 2);
}

#[test]
fn another_feed_cannot_replace_an_article() {
    let t = TestStore::new();
    let id = t.created(item(t.feed("good"), "a"));
    let mut claim = item(t.feed("evil"), "a");
    claim.metadata.title = sourced("Hijacked".into(), Origin::JsonLd);
    let other = t.created(claim);
    assert_ne!(other, id);
    let title = t.article(id).metadata.title;
    assert_eq!(title, sourced("a".into(), Origin::Feed));
}

#[test]
fn links_are_normalized() {
    let cases = [
        (
            "https://a.example/p?utm_source=x&utm_medium=y",
            "https://a.example/p",
        ),
        ("https://a.example/p?fbclid=abc", "https://a.example/p"),
        ("https://a.example/p#part", "https://a.example/p"),
        ("https://a.example/p?id=5", "https://a.example/p?id=5"),
        (
            "https://a.example/p?utm_source=x&id=5#part",
            "https://a.example/p?id=5",
        ),
    ];
    for (link, expected) in cases {
        assert_eq!(normalize_link(&url(link)), expected);
    }
}

#[test]
fn sql_in_values_is_only_text() {
    let t = TestStore::new();
    let hostile = "'); DROP TABLE article;--";
    let feed = t
        .store
        .add_feed(&url("https://a.example/'--"), hostile)
        .unwrap();
    let mut new = item(feed, hostile);
    new.metadata.title = sourced(hostile.into(), Origin::Feed);
    new.metadata.authors = sourced(vec![hostile.into()], Origin::Feed);
    new.tags = tags(&[hostile]);
    let id = t.created(new);
    let article = t.reopened().article(id).unwrap().unwrap();
    assert_eq!(
        article.metadata.title,
        sourced(hostile.into(), Origin::Feed)
    );
    assert_eq!(article.metadata.authors.unwrap().value, [hostile]);
    assert_eq!(article.tags, tags(&[hostile]));
}

/// Saves `total` items, the first `tagged` of them with the tag `Site`, and returns the first.
fn save_tagged(t: &TestStore, total: usize, tagged: usize) -> Uuid {
    let feed = t.feed("a");
    let ids: Vec<_> = (0..total)
        .map(|n| {
            // Spelled differently, because tags are compared by key.
            let names: &[&str] = match n {
                0 => &["Site", "own"],
                _ if n >= tagged => &[],
                _ if n % 2 == 0 => &["Site"],
                _ => &["síte"],
            };
            t.created(NewItem {
                tags: tags(names),
                ..item(feed, &format!("item-{n}"))
            })
        })
        .collect();
    ids[0]
}

#[test]
fn site_wide_tags_are_hidden() {
    for (total, tagged, expected) in [
        (10, 6, vec!["own"]),
        (10, 5, vec!["Site", "own"]),
        (9, 9, vec!["Site", "own"]),
    ] {
        let t = TestStore::new();
        let id = save_tagged(&t, total, tagged);
        assert_eq!(t.tags(id), expected, "{tagged} of {total}");
        let latest = t.store.latest(100).unwrap();
        let summary = latest.into_iter().find(|one| one.id == id).unwrap();
        let shown: Vec<_> = summary.tags.into_iter().map(|tag| tag.display).collect();
        assert_eq!(shown, expected, "{tagged} of {total}");
    }
}

#[test]
fn a_hidden_tag_does_not_make_an_item_look_edited() {
    let t = TestStore::new();
    let id = save_tagged(&t, 10, 10);
    let same = NewItem {
        tags: tags(&["Site", "own"]),
        ..item(t.feed("a"), "item-0")
    };
    assert_eq!(t.store.save_item(same).unwrap(), Saved::Unchanged(id));
}

#[test]
fn only_the_latest_50_items_and_the_same_feed_count() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let old = |n: usize| {
        let new = NewItem {
            tags: tags(&["Past"]),
            ..item(feed, &format!("old-{n}"))
        };
        published(new, "2020-01-01T00:00:00Z")
    };
    let ids: Vec<_> = (0..30).map(|n| t.created(old(n))).collect();
    assert_eq!(t.tags(ids[0]), [""; 0]);
    for n in 0..30 {
        t.created(item(feed, &format!("new-{n}")));
    }
    // Now 31 of all 61 items have the tag, but only 20 of the latest 50.
    t.created(old(30));
    assert_eq!(t.tags(ids[0]), ["Past"]);

    let other = t.created(NewItem {
        tags: tags(&["Past"]),
        ..item(t.feed("b"), "b")
    });
    assert_eq!(t.tags(other), ["Past"]);
}

#[test]
fn latest_is_ordered_by_sort_date() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let before = Timestamp::now();
    for (key, date) in [
        ("middle", "2024-01-01T00:00:00.5Z"),
        ("oldest", "2024-01-01T00:00:00Z"),
        ("newer", "2025-01-01T00:00:00Z"),
        ("future", "2099-01-01T00:00:00Z"),
    ] {
        t.created(published(item(feed, key), date));
    }
    t.created(item(feed, "undated"));
    let expected = ["undated", "future", "newer", "middle", "oldest"];
    assert_eq!(t.titles(), expected);

    let latest = t.store.latest(3).unwrap();
    assert_eq!(latest.len(), 3);
    assert_eq!(latest[2].sort_date, time("2025-01-01T00:00:00Z"));
    assert!(latest[1].sort_date >= before && latest[1].sort_date <= Timestamp::now());
}

#[test]
fn an_edit_does_not_move_an_undated_article_to_the_top() {
    let t = TestStore::new();
    let feed = t.feed("a");
    t.created(item(feed, "first"));
    t.created(item(feed, "second"));
    let mut edited = item(feed, "first");
    edited.metadata.word_count = 7;
    assert!(matches!(
        t.store.save_item(edited).unwrap(),
        Saved::Updated(_)
    ));
    assert_eq!(t.titles(), ["second", "first"]);
}

#[test]
fn a_summary_has_the_site_name() {
    let t = TestStore::new();
    t.created(NewItem {
        metadata: full_metadata(),
        ..item(t.feed("a"), "a")
    });
    let latest = t.store.latest(1).unwrap();
    assert_eq!(latest[0].title.as_deref(), Some("Año nuevo 🎉"));
    assert_eq!(latest[0].site_name.as_deref(), Some("News"));
}

#[test]
fn adding_a_feed_twice_gives_the_same_feed() {
    let t = TestStore::new();
    assert_eq!(t.feed("a"), t.feed("a"));
    assert_ne!(t.feed("a"), t.feed("b"));
}

#[test]
fn feeds_read_back_equal() {
    let t = TestStore::new();
    let link = url("https://z.example/feed?token=secret");
    let first = Feed {
        id: t.store.add_feed(&link, "Año").unwrap(),
        url: link,
        title: "Año".into(),
    };
    let second = t.feed("a");
    assert_eq!(t.store.feed(first.id).unwrap().as_ref(), Some(&first));
    let feeds = t.store.feeds().unwrap();
    assert_eq!(feeds.len(), 2);
    assert_eq!((&feeds[0], feeds[1].id), (&first, second));
    assert_eq!(t.store.feed(Uuid::now_v7()).unwrap(), None);
}

#[test]
fn a_feeds_address_stays_out_of_logs() {
    let feed = Feed {
        id: Uuid::now_v7(),
        url: url("https://a.example/feed?token=secret"),
        title: "Paid podcast".into(),
    };
    let logged = format!("{feed:?}");
    assert!(logged.contains("Paid podcast"));
    assert!(
        !logged.contains("secret") && !logged.contains("a.example"),
        "{logged}"
    );
}

#[test]
fn fetch_state_reads_back_equal() {
    let t = TestStore::new();
    let (feed, other) = (t.feed("a"), t.feed("b"));
    assert_eq!(t.store.fetch_state(feed).unwrap(), FetchState::default());
    let full = FetchState {
        etag: Some("W/\"'x\"".into()),
        last_modified: Some("Sun, 27 Dec 2026 10:00:00 GMT".into()),
        next_at: Some(Timestamp::now() + SignedDuration::from_mins(30)),
        failures: 3,
    };
    for state in [full, FetchState::default()] {
        t.store.set_fetch_state(feed, &state).unwrap();
        assert_eq!(t.reopened().fetch_state(feed).unwrap(), state);
        assert_eq!(t.store.fetch_state(other).unwrap(), FetchState::default());
    }
}

#[test]
fn unknown_ids_are_not_found() {
    let t = TestStore::new();
    let known = t.created(item(t.feed("a"), "known"));
    let version = t.article(known).feed_version;
    let id = Uuid::now_v7();
    let state = FetchState::default();
    for result in [
        t.store.mark_read(id),
        t.store.save_page(
            id,
            version,
            Metadata::default(),
            vec![],
            vec![],
            String::new(),
        ),
        t.store.save_item(item(id, "a")).map(|_| ()),
        t.store.fetch_state(id).map(|_| ()),
        t.store.set_fetch_state(id, &state),
    ] {
        assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
    }
    // The failed save left nothing behind.
    assert_eq!(t.titles(), ["known"]);
}

#[test]
fn a_store_can_be_shared_between_threads() {
    fn shared<T: Send + Sync>(_: &T) {}
    shared(&TestStore::new().store);
}

#[test]
fn a_file_that_is_not_a_database_is_refused_and_kept() {
    let t = TestStore::new();
    let path = t.folder.join("notes.txt");
    let text = "not a database, but somebody's notes. ".repeat(100);
    fs::write(&path, &text).unwrap();
    assert!(matches!(Store::open(&path), Err(StoreError::Database(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
}
