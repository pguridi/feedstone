//! Storage, tested through real SQLite files.

mod common;

use std::fs;
use std::time::Duration;

use common::{
    BACK_TO_VERSION_4, BACK_TO_VERSION_10, BACK_TO_VERSION_11, TestStore, days_ago, episode,
    is_not_found, item, paragraph, sourced, url,
};
use feedstone_core::blocks::{Block, plain_text};
use feedstone_core::extract::convert::convert_html;
use feedstone_core::extract::metadata::{ArticleDate, Metadata, Origin};
use feedstone_core::extract::tags::{PublisherTag, clean_tags};
use feedstone_core::store::{
    Article, ContentSource, Failing, Feed, FeedError, FeedVersion, FetchState, NewItem, NewPage,
    Saved, Skipped, Store, StoreError, normalize_link,
};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

impl TestStore {
    fn article(&self, id: Uuid) -> Article {
        self.store.article(id).unwrap().unwrap()
    }

    /// How much new content is counted, in bytes.
    fn counted(&self) -> i64 {
        let sql = "SELECT coalesce(sum(bytes), 0) FROM recent_content";
        self.sql().query_row(sql, [], |row| row.get(0)).unwrap()
    }

    /// Saves the page of an article, as when it is opened.
    fn save_page(&self, id: Uuid) {
        let version = self.article(id).feed_version;
        self.save_page_as(id, version, full_metadata(), &["page tag"], page_blocks());
    }

    fn save_page_as(
        &self,
        id: Uuid,
        version: FeedVersion,
        metadata: Metadata,
        page_tags: &[&str],
        blocks: Vec<Block>,
    ) {
        let text = plain_text(&blocks);
        self.store
            .save_page(
                id,
                NewPage {
                    metadata,
                    tags: tags(page_tags),
                    blocks,
                    text,
                    // On the site of the feed.
                    final_url: url("https://a.example/page"),
                    ..common::page(version)
                },
            )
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

fn time(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn tags(names: &[&str]) -> Vec<PublisherTag> {
    clean_tags(names.iter().map(|name| name.to_string()))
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
    first.is_excerpt = true;
    let id = t.created(first);
    let version = t.article(id).feed_version;
    // The page itself says neither a title nor a date.
    let page = Metadata {
        description: sourced("From the page".into(), Origin::Meta),
        ..Metadata::default()
    };
    t.save_page_as(id, version, page, &["page tag"], page_blocks());

    // Not the title and the date at once, because that could be another story.
    let edited_at = |date| {
        let mut edited = published(item(feed, "Tpyo title"), date);
        edited.metadata.title = sourced("Correct title".into(), Origin::Feed);
        edited.metadata.authors = sourced(vec!["Eva".into()], Origin::Feed);
        edited.tags = tags(&["second"]);
        edited.is_excerpt = true;
        edited
    };
    let edited = || edited_at("2024-01-01T00:00:00Z");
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
    assert_eq!(summary.tags, tags(&["second", "page tag"]));

    let later = edited_at("2025-01-01T00:00:00Z");
    assert_eq!(t.store.save_item(later).unwrap(), Saved::Updated(id));
    let summary = t.store.latest(1).unwrap().remove(0);
    assert_eq!(summary.sort_date, time("2025-01-01T00:00:00Z"));
    // Now nothing but the link is as it was when the page was loaded.
    assert_eq!(t.article(id).blocks, item(feed, "Tpyo title").blocks);
    assert!(t.article(id).page_outdated);

    t.save_page(id);
    assert!(!t.article(id).page_outdated);
}

#[test]
fn a_page_loaded_before_an_edit_is_kept_but_outdated() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(NewItem {
        is_excerpt: true,
        ..item(feed, "a")
    });
    let version = t.article(id).feed_version;
    let edited = NewItem {
        tags: tags(&["edited"]),
        is_excerpt: true,
        ..item(feed, "a")
    };
    t.store.save_item(edited).unwrap();
    assert_ne!(t.article(id).feed_version, version);

    t.save_page_as(id, version, full_metadata(), &[], page_blocks());
    let article = t.article(id);
    assert_eq!(article.blocks, page_blocks());
    assert_eq!(article.tags, tags(&["edited"]));
    assert!(article.page_outdated);
    t.save_page(id);
    assert!(!t.article(id).page_outdated);
}

#[test]
fn the_more_complete_text_is_shown() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let long = |words| long(feed, words);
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
    t.save_page_as(id, article.feed_version, full_metadata(), &[], full.clone());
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
            .save_page(
                id,
                NewPage {
                    final_url: url("https://a.example/page"),
                    metadata,
                    tags: page_tags,
                    ..common::page(version)
                },
            )
            .unwrap();
    }
    assert_eq!(t.tags(id), ["own", "Page only"]);
    assert_eq!(t.tags(other), ["Page only"]);
    assert_eq!(t.tags(untouched), [""; 0]);
}

#[test]
fn a_tag_of_a_page_does_not_count_as_one_of_the_feed() {
    let t = TestStore::new();
    // One more item with the tag would hide it.
    save_tagged(&t, 10, 5);
    let latest = t.store.latest(100).unwrap();
    let untagged = latest.iter().find(|one| one.tags.is_empty()).unwrap().id;
    let version = t.article(untagged).feed_version;
    t.save_page_as(untagged, version, Metadata::default(), &["Site"], vec![]);
    assert_eq!(t.tags(untagged), ["Site"]);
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

/// They can make a text read as something else, such as the name of a file. Everything that a reader
/// sees is meant, also what is copied from a page.
#[test]
fn signs_that_force_a_direction_are_not_stored() {
    let html = "<h2>a&#x202e;b</h2><p>\u{202d}c<b><a href=/x>d\u{202e}</a></b><code>e\u{202e}f</code></p>\
        <ul><li>g\u{202e}h</li></ul><blockquote>i\u{202e}j</blockquote><pre>k\u{202e}l</pre>\
        <figure><img src=/i.png alt='m\u{202e}n'><figcaption>o\u{202e}p</figcaption></figure>\
        <table><tr><td>q\u{202e}r<td>s</table>\
        <details><summary>t\u{202e}u</summary>v\u{202e}w</details>\
        <p>\u{200f}\u{202b}שלום\u{202c}\u{2067}مرحبا\u{2069}\u{61c}\u{200e}</p>";
    let is_forced = |c| matches!(c, '\u{202d}' | '\u{202e}');
    let blocks = convert_html(html, &url("https://news.example/a"));
    let whole = plain_text(&blocks);
    assert!(whole.contains(is_forced));
    let clean = whole
        .replace('\u{202d}', "\u{202a}")
        .replace('\u{202e}', "");

    let t = TestStore::new();
    let id = t.created(NewItem {
        text: whole.clone(),
        blocks: blocks.clone(),
        is_excerpt: true,
        ..item(t.feed("a"), "a")
    });
    let check = |source| {
        let article = t.article(id);
        assert_eq!(article.content_source, source);
        assert_eq!(plain_text(&article.blocks), clean);
        let json = serde_json::to_string(&article.blocks).unwrap();
        assert!(!json.contains(is_forced), "{json}");
        // Arabic and Hebrew need the others.
        assert!(json.contains("\u{200f}\u{202b}שלום\u{202c}\u{2067}مرحبا\u{2069}\u{61c}\u{200e}"));
        let sql = "SELECT group_concat(text) FROM article_content";
        let text: String = t.sql().query_row(sql, [], |row| row.get(0)).unwrap();
        assert!(!text.contains(is_forced), "{text}");
    };
    check(ContentSource::Feed);
    let page = NewPage {
        blocks,
        text: whole,
        ..common::page(t.article(id).feed_version)
    };
    t.store.save_page(id, page).unwrap();
    check(ContentSource::Page);
}

/// Hebrew and Arabic texts put a phone number between such signs, or its parts would change places. A
/// false name of a file turns round with the other sign, and with U+202B still when it is a number.
#[test]
fn a_number_keeps_its_order_and_a_false_name_does_not_turn_round() {
    let t = TestStore::new();
    let feed = t.feed("a");
    for (n, (written, stored)) in [
        (
            "טלפון \u{202d}+972 3-123-4567\u{202c} היום",
            "טלפון \u{202a}+972 3-123-4567\u{202c} היום",
        ),
        (
            "هاتف \u{202d}+966 11 123 4567\u{202c} اليوم",
            "هاتف \u{202a}+966 11 123 4567\u{202c} اليوم",
        ),
        ("photo_\u{202e}gpj.exe", "photo_gpj.exe"),
        (
            "scan \u{202e}123.exe\u{202c} here",
            "scan 123.exe\u{202c} here",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let blocks = paragraph(written.into());
        let id = t.created(NewItem {
            text: plain_text(&blocks),
            blocks,
            ..item(feed, &n.to_string())
        });
        assert_eq!(plain_text(&t.article(id).blocks), stored);
    }
}

/// Such as the older versions of the app stored. The feed changed nothing, so nothing of it is news.
#[test]
fn a_stored_entry_loses_the_signs_that_force_a_direction_without_being_edited() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let entry = || {
        let blocks = paragraph("Pay to ^\u{202e}exe.txt".into());
        NewItem {
            text: plain_text(&blocks),
            blocks,
            ..item(feed, "a")
        }
    };
    let id = t.created(entry());
    let page = NewPage {
        blocks: paragraph("The page".into()),
        text: "The page".into(),
        ..common::page(t.article(id).feed_version)
    };
    t.store.save_page(id, page).unwrap();
    t.store.set_done(id, true).unwrap();
    for column in ["blocks", "text"] {
        t.change(&format!(
            "UPDATE article_content SET {column} = replace({column}, '^', '^\u{202e}')
             WHERE source = 'feed'"
        ));
    }
    let stored = || -> String {
        let sql = "SELECT blocks || text FROM article_content WHERE source = 'feed'";
        t.sql().query_row(sql, [], |row| row.get(0)).unwrap()
    };
    assert_eq!(stored().matches('\u{202e}').count(), 2);
    for _ in 0..2 {
        assert_eq!(t.store.save_item(entry()).unwrap(), Saved::Unchanged(id));
        assert!(!stored().contains('\u{202e}') && stored().contains("^exe.txt"));
        let article = t.article(id);
        assert!(article.done && !article.page_outdated);
    }
    let today = Timestamp::now().to_zoned_datetime(TimeZone::UTC).date();
    let home = t.store.home(Timestamp::now(), today, None).unwrap();
    assert!(home.priority.is_empty() && home.rest.items.is_empty());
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
fn an_edited_item_is_found_by_its_new_link_and_title() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(item(feed, "a"));
    // The feed edits the link, then the title, and later changes the ID.
    let moved = NewItem {
        link: item(feed, "edited").link,
        ..item(feed, "a")
    };
    assert_eq!(t.store.save_item(moved).unwrap(), Saved::Updated(id));
    let edited = |key: &str| NewItem {
        item_key: key.into(),
        ..item(feed, "edited")
    };
    assert_eq!(t.store.save_item(edited("a")).unwrap(), Saved::Updated(id));
    assert_eq!(t.article(id).link, edited("a").link);
    let renamed = t.store.save_item(edited("b")).unwrap();
    assert_eq!(renamed, Saved::Unchanged(id));
    // Nothing is left of the old link and title.
    t.created(NewItem {
        item_key: "c".into(),
        ..item(feed, "a")
    });
}

#[test]
fn a_change_in_only_the_fragment_updates_the_link() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let linked = |fragment: &str| {
        let mut linked = item(feed, "a");
        linked.link.as_mut().unwrap().set_fragment(Some(fragment));
        linked
    };
    let id = t.created(linked("v1"));
    let saved = t.store.save_item(linked("release-1")).unwrap();
    assert_eq!(saved, Saved::Unchanged(id));
    assert_eq!(t.article(id).link, linked("release-1").link);
}

#[test]
fn a_podcast_that_repeats_its_title_keeps_its_episodes() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let bulletin = |key: &str| NewItem {
        item_key: key.into(),
        ..item(feed, "News Bulletin")
    };
    let (monday, tuesday) = ("2026-12-21T08:00:00Z", "2026-12-22T08:00:00Z");
    let first = t.created(published(bulletin("1"), monday));
    t.store.mark_read(first).unwrap();
    let second = t.created(published(bulletin("2"), tuesday));
    assert!(t.is_read(first) && !t.is_read(second));

    // The one with the same date is found, also when it is not the newest.
    let renamed = t.store.save_item(published(bulletin("3"), monday));
    assert_eq!(renamed.unwrap(), Saved::Unchanged(first));
    let renamed = t.store.save_item(published(bulletin("4"), tuesday));
    assert_eq!(renamed.unwrap(), Saved::Unchanged(second));
}

#[test]
fn an_edited_item_is_found_by_its_new_date() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let entry = |key: &str, at: &str| NewItem {
        item_key: key.into(),
        ..published(item(feed, "a"), at)
    };
    let (monday, tuesday) = ("2026-12-21T08:00:00Z", "2026-12-22T08:00:00Z");
    let id = t.created(entry("1", monday));
    let edited = t.store.save_item(entry("1", tuesday)).unwrap();
    assert_eq!(edited, Saved::Updated(id));
    let renamed = t.store.save_item(entry("2", tuesday)).unwrap();
    assert_eq!(renamed, Saved::Unchanged(id));
}

#[test]
fn a_missing_date_does_not_make_a_new_article() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let entry = |key: &str| NewItem {
        item_key: key.into(),
        ..item(feed, "a")
    };
    let id = t.created(published(entry("1"), "2026-12-21T08:00:00Z"));
    assert_eq!(t.store.save_item(entry("2")).unwrap(), Saved::Updated(id));

    let id = t.created(item(feed, "b"));
    let mut dated = published(item(feed, "b"), "2026-12-21T08:00:00Z");
    dated.item_key = "3".into();
    assert_eq!(t.store.save_item(dated).unwrap(), Saved::Updated(id));
}

#[test]
fn an_item_id_that_comes_back_for_another_story_is_a_new_article() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let story = |name: &str, at: &str| NewItem {
        item_key: "1".into(),
        ..published(item(feed, name), at)
    };
    let (monday, tuesday) = ("2026-12-21T08:00:00Z", "2026-12-22T08:00:00Z");
    let old = t.created(story("old", monday));
    t.save_page(old);
    t.store.mark_read(old).unwrap();
    let before = t.article(old);

    let new = t.created(story("new", tuesday));
    assert_eq!(t.article(old), before);
    assert!(t.is_read(old) && !t.is_read(new));
    let article = t.article(new);
    assert_eq!(
        (article.link, article.item_key),
        (story("new", tuesday).link, "1".into())
    );
    assert_eq!(article.content_source, ContentSource::Feed);
    let again = t.store.save_item(story("new", tuesday)).unwrap();
    assert_eq!(again, Saved::Unchanged(new));

    // One thing that stays the same is enough to be an edit, and so is one that is missing.
    let mut same_title = story("newer", "2026-12-23T08:00:00Z");
    same_title.metadata.title = story("new", tuesday).metadata.title;
    let edits = [
        same_title,
        NewItem {
            link: story("newest", tuesday).link,
            ..story("new", "2026-12-24T08:00:00Z")
        },
    ];
    for (n, edit) in edits.into_iter().enumerate() {
        assert_eq!(t.store.save_item(edit).unwrap(), Saved::Updated(new), "{n}");
    }
    // Another title at another page is another story, also when the date is missing.
    t.created(NewItem {
        item_key: "1".into(),
        ..item(feed, "undated")
    });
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
fn stories_that_share_an_item_id_stay_apart() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let stories = || {
        let story = |n| NewItem {
            item_key: "same".into(),
            ..published(
                item(feed, &format!("Story {n}")),
                &format!("2026-12-2{n}T08:00:00Z"),
            )
        };
        (0..5).map(story).collect()
    };
    save_twice(&t, stories);
    assert_eq!(t.titles().len(), 5);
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
        .add_feed(&url("https://a.example/'--"), hostile, None)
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
    assert_eq!(latest[0].site, "News");
}

/// An item whose text has this many words.
fn long(feed: Uuid, words: usize) -> NewItem {
    let blocks = paragraph("word ".repeat(words));
    let mut long = item(feed, "a");
    long.metadata.word_count = u32::try_from(words).unwrap();
    long.text = plain_text(&blocks);
    long.blocks = blocks;
    long
}

#[test]
fn a_feed_that_switches_to_excerpts_keeps_the_full_text() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let monday = "2026-12-21T08:00:00Z";
    let id = t.created(published(long(feed, 100), monday));
    let first = t.article(id);
    let excerpt = |words| {
        let mut excerpt = published(long(feed, words), monday);
        excerpt.metadata.title = sourced(format!("Edited to {words}"), Origin::Feed);
        excerpt.tags = tags(&["new"]);
        excerpt
    };
    // The second is compared with the text that is shown, not with the first.
    for words in [49, 25, 0] {
        assert_eq!(
            t.store.save_item(excerpt(words)).unwrap(),
            Saved::Updated(id)
        );
        assert_eq!(
            t.store.save_item(excerpt(words)).unwrap(),
            Saved::Unchanged(id)
        );
        let article = t.article(id);
        assert_eq!(article.blocks, long(feed, 100).blocks);
        assert_eq!(article.metadata.word_count, 100);
        // Each text stays with its own title: the short one waits.
        assert_eq!(article.metadata.title, first.metadata.title);
        assert_eq!(article.tags, first.tags);
        let waiting = t.store.version(id, article.history.waiting.unwrap().id);
        let waiting = waiting.unwrap();
        assert_eq!(waiting.metadata.title, excerpt(words).metadata.title);
        assert_eq!(waiting.tags, tags(&["new"]));
    }
    // Half of the words is an edit.
    t.store.save_item(excerpt(50)).unwrap();
    assert_eq!(t.article(id).blocks, long(feed, 50).blocks);
}

const MONDAY: Option<&str> = Some("2026-12-21T08:00:00Z");
const TUESDAY: Option<&str> = Some("2026-12-22T08:00:00Z");

/// An excerpt with the same ID as every other one of these.
fn story(feed: Uuid, title: &str, link: &str, date: Option<&str>) -> NewItem {
    let mut story = item(feed, title);
    story.item_key = "same".into();
    story.link = Some(url(link));
    story.is_excerpt = true;
    match date {
        Some(date) => published(story, date),
        None => story,
    }
}

/// Saves the entry, and a page with a title of its own and more text.
fn with_page(t: &TestStore, entry: NewItem) -> Uuid {
    let id = t.created(entry);
    save_long_page(t, id, t.article(id).feed_version);
    t.store.mark_read(id).unwrap();
    id
}

fn save_long_page(t: &TestStore, id: Uuid, loaded_for: FeedVersion) {
    let page = Metadata {
        title: sourced("Title of the page".into(), Origin::Meta),
        word_count: 600,
        ..Metadata::default()
    };
    t.save_page_as(id, loaded_for, page, &["page tag"], long_page());
}

fn long_page() -> Vec<Block> {
    paragraph("From the page. ".repeat(200))
}

#[test]
fn another_story_with_the_same_id_is_a_new_article() {
    let (a, b) = ("https://n.example/a", "https://n.example/b");
    for (case, first, second) in [
        ("both undated", None, None),
        ("same date", MONDAY, MONDAY),
        ("second undated", MONDAY, None),
        ("other date", MONDAY, TUESDAY),
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        let old = with_page(&t, story(feed, "Story A", a, first));
        t.store.set_saved(old, true).unwrap();
        let before = t.article(old);

        let new = t.created(story(feed, "Story B", b, second));
        assert_eq!(t.article(old), before, "{case}");
        assert!(t.is_read(old) && !t.is_read(new), "{case}");
        assert!(t.titles().contains(&"Story B".into()), "{case}");
        assert_eq!(t.article(new).blocks, item(feed, "Story B").blocks);

        // The feed may give both in turn: each is known again.
        for _ in 0..5 {
            for (id, title, link, date) in [(old, "Story A", a, first), (new, "Story B", b, second)]
            {
                let saved = t.store.save_item(story(feed, title, link, date));
                assert_eq!(saved.unwrap(), Saved::Unchanged(id), "{case}");
            }
        }
        assert_eq!(t.store.latest(100).unwrap().len(), 2, "{case}");

        // An edit reaches the story at its page, and not the newest one.
        let edited = story(feed, "Story A, edited", a, first);
        assert_eq!(t.store.save_item(edited).unwrap(), Saved::Updated(old));
    }
}

#[test]
fn an_untitled_entry_is_another_story_when_its_page_and_date_differ() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let note = |link, date| {
        let mut note = story(feed, "", link, date);
        note.metadata.title = None;
        note
    };
    let old = with_page(&t, note("https://n.example/a", MONDAY));
    t.created(note("https://n.example/b", TUESDAY));
    assert_eq!(t.article(old).blocks, long_page());
}

#[test]
fn a_new_spelling_of_a_link_keeps_the_page() {
    let first = "http://n.example/post";
    for date in [MONDAY, None] {
        for link in [
            "https://n.example/post",
            "http://www.n.example/post/",
            "http://n.example/post?s=81",
        ] {
            let t = TestStore::new();
            let feed = t.feed("a");
            let id = with_page(&t, story(feed, "Story", first, date));
            t.store.set_saved(id, true).unwrap();
            let saved = t.store.save_item(story(feed, "Story", link, date));
            assert_eq!(saved.unwrap(), Saved::Updated(id), "{link}");
            let article = t.article(id);
            assert_eq!(article.blocks, long_page(), "{link}");
            assert_eq!(article.link, Some(url(link)));
            assert!(article.saved, "{link}");
            assert_eq!(article.tags, tags(&["page tag"]));
            // The page may have changed with the entry, so it is loaded once more. It says the same. Another
            // query may be that of another post, whose page is no newer text of this one.
            assert_eq!(article.page_outdated, !link.contains('?'), "{link}");
            save_long_page(&t, id, article.feed_version);
            let article = t.article(id);
            assert_eq!(article.blocks, long_page(), "{link}");
            assert!(!article.page_outdated && article.history == Default::default());
        }
    }
}

/// Such as a token. Neither a page is lost nor an article added at each refresh.
#[test]
fn a_link_that_always_changes_keeps_one_article() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let at = |n| format!("https://n.example/post?token={n}");
    let id = with_page(&t, story(feed, "Story", &at(0), None));
    for n in 1..20 {
        let saved = t.store.save_item(story(feed, "Story", &at(n), None));
        assert_eq!(saved.unwrap(), Saved::Updated(id));
    }
    assert_eq!(t.article(id).blocks, long_page());
}

/// A post that is updated all day, or the newest of many stories at one address: nobody can tell.
#[test]
fn a_new_title_and_date_at_the_same_page_never_replace_a_saved_article() {
    let link = "http://n.example/live";
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = with_page(&t, story(feed, "Live: 1", link, MONDAY));
    let update = |n: u32| {
        let date = format!("2026-12-22T{n:02}:00:00Z");
        let link = "https://n.example/live";
        t.store
            .save_item(story(feed, &format!("Live: {n}"), link, Some(&date)))
            .unwrap()
    };
    assert_eq!(update(2), Saved::Updated(id));
    let article = t.article(id);
    assert_eq!(article.blocks, item(feed, "Live: 2").blocks);
    assert!(article.page_outdated);
    assert_eq!(article.metadata.title.unwrap().value, "Live: 2");
    assert_eq!(t.titles(), ["Live: 2"]);

    t.store.set_saved(id, true).unwrap();
    let before = t.article(id);
    let Saved::Created(new) = update(3) else {
        panic!("the saved article was replaced");
    };
    // One more, not one more each time.
    for n in 4..20 {
        assert_eq!(update(n), Saved::Updated(new));
    }
    assert_eq!(t.article(id), before);
    assert_eq!(t.titles().len(), 2);
}

/// The old page stays, but is not shown until it is loaded again.
#[test]
fn a_page_is_never_shown_under_another_story() {
    let (a, b) = ("https://n.example/a", "https://n.example/b");
    let (one, two) = ("https://n.example/?p=1", "https://n.example/?p=2");
    for (case, first, second) in [
        ("untitled and undated", ("", a, None), ("", b, None)),
        ("no title", ("A", a, MONDAY), ("", b, MONDAY)),
        ("same title", ("A", a, MONDAY), ("A", b, TUESDAY)),
        ("undated", ("A", a, None), ("A", b, None)),
        ("date lost", ("A", a, MONDAY), ("A", b, None)),
        ("same date", ("A", a, MONDAY), ("B", b, MONDAY)),
        ("same link", ("A", a, MONDAY), ("B", a, TUESDAY)),
        ("other query and title", ("A", one, None), ("B", two, None)),
        (
            "other query and date",
            ("A", one, MONDAY),
            ("A", two, TUESDAY),
        ),
    ] {
        for is_late in [false, true] {
            let t = TestStore::new();
            let feed = t.feed("a");
            let entry = |(title, link, date): (&str, &str, Option<&str>), text: &str| {
                let mut entry = story(feed, title, link, date);
                if title.is_empty() {
                    entry.metadata.title = None;
                }
                entry.blocks = paragraph(text.into());
                entry.text = plain_text(&entry.blocks);
                entry
            };
            let id = t.created(entry(first, "From A."));
            let version = t.article(id).feed_version;
            let load = || save_long_page(&t, id, version.clone());
            if !is_late {
                load();
            }
            let saved = t.store.save_item(entry(second, "From B."));
            assert_eq!(saved.unwrap(), Saved::Updated(id), "{case}");
            if is_late {
                load();
            }

            let article = t.article(id);
            assert_eq!(article.blocks, paragraph("From B.".into()), "{case}");
            assert_eq!(article.metadata, {
                let mut metadata = entry(second, "").metadata;
                metadata.word_count = article.metadata.word_count;
                metadata
            });
            assert!(article.page_outdated && article.tags.is_empty(), "{case}");
            let summary = t.store.latest(1).unwrap().remove(0);
            let title = Some(second.0).filter(|title| !title.is_empty());
            assert_eq!(summary.title.as_deref(), title, "{case}");
            assert!(summary.tags.is_empty(), "{case}");

            // It is the page of the first story, and comes back with it.
            t.store.save_item(entry(first, "From A.")).unwrap();
            let article = t.article(id);
            assert_eq!(article.blocks, long_page(), "{case}");
            assert!(!article.page_outdated, "{case}");
            assert_eq!(t.titles(), ["Title of the page"], "{case}");
        }
    }
}

/// The new address may not work, and then the old page is all there is.
#[test]
fn a_story_that_moved_keeps_showing_its_page() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = with_page(&t, story(feed, "Story", "https://n.example/a", MONDAY));
    for link in ["https://n.example/b", "https://new.example/story?s=1"] {
        let saved = t.store.save_item(story(feed, "Story", link, MONDAY));
        assert_eq!(saved.unwrap(), Saved::Updated(id));
        let article = t.article(id);
        assert_eq!(article.blocks, long_page(), "{link}");
        assert_eq!(article.link, Some(url(link)));
        assert!(article.page_outdated, "{link}");
        assert_eq!(t.titles(), ["Title of the page"], "{link}");
        let summary = t.store.latest(1).unwrap().remove(0);
        assert_eq!(summary.tags, tags(&["page tag"]), "{link}");
    }
}

#[test]
fn a_corrected_title_is_shown_over_that_of_the_old_page() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let link = "https://n.example/a";
    let id = with_page(&t, story(feed, "Tpyo", link, MONDAY));
    assert_eq!(t.titles(), ["Title of the page"]);
    t.store
        .save_item(story(feed, "Typo", link, MONDAY))
        .unwrap();
    assert_eq!(t.article(id).metadata.title.unwrap().value, "Typo");
    assert_eq!(t.titles(), ["Typo"]);
    assert_eq!(t.article(id).blocks, long_page());
}

/// Then its tags are still there, and the lists must not fail.
#[test]
fn a_list_leaves_out_what_is_left_of_a_damaged_page() {
    for damage in [
        "DELETE FROM article_content WHERE source = 'page'",
        "UPDATE article_content SET entry = 'x', feed_version = 1 WHERE source = 'page'",
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        let link = "https://n.example/a";
        let id = with_page(&t, story(feed, "Story", link, MONDAY));
        t.sql().execute(damage, []).unwrap();
        let latest = t.store.latest(10).unwrap();
        assert_eq!(latest.len(), 1, "{damage}");
        assert!(latest[0].tags.is_empty(), "{damage}");
        assert_eq!(t.article(id).content_source, ContentSource::Feed);
    }
}

#[test]
fn a_page_from_an_older_version_of_the_app_is_kept() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let link = "https://n.example/a";
    let id = with_page(&t, story(feed, "Story", link, MONDAY));
    t.sql().execute_batch(BACK_TO_VERSION_4).unwrap();
    let store = t.reopened();
    let mut edited = story(feed, "Story", link, MONDAY);
    edited.tags = tags(&["edited"]);
    assert_eq!(store.save_item(edited).unwrap(), Saved::Updated(id));
    let article = store.article(id).unwrap().unwrap();
    assert!(article.page_outdated);
    assert_eq!(article.blocks, long_page());

    let other = story(feed, "Other", link, TUESDAY);
    assert_eq!(store.save_item(other).unwrap(), Saved::Updated(id));
    let article = store.article(id).unwrap().unwrap();
    assert_eq!(article.blocks, item(feed, "Other").blocks);
}

/// Without a time, two posts of one day look the same but for the number in their link.
#[test]
fn posts_of_one_day_whose_links_differ_in_the_query_stay_apart() {
    let t = TestStore::new();
    let feed = t.feed("a");
    for n in 1..4 {
        let link = format!("https://n.example/?p={n}");
        let mut post = story(feed, "Photo", &link, MONDAY);
        post.item_key = link;
        post.metadata.published.as_mut().unwrap().value.exact = false;
        t.created(post);
    }
}

/// Everything that a feed can make long, and hardly any text.
#[test]
fn the_limit_of_a_feed_counts_all_that_is_stored() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let size = || fs::metadata(t.folder.join("test.db")).unwrap().len();
    let checkpoint = || {
        let sql = "PRAGMA wal_checkpoint(TRUNCATE)";
        t.sql().query_row(sql, [], |_| Ok(())).unwrap();
    };
    let long = |n: usize, length: usize| format!("{n} {}", "x".repeat(length));
    let entry = |n: usize| {
        let mut entry = item(feed, "a");
        entry.item_key = long(n, 480);
        entry.link = Some(url(&format!("https://n.example/{n}/{}", "x".repeat(1_900))));
        entry.metadata.title = sourced(long(n, 480), Origin::Feed);
        entry.metadata.description = sourced(long(n, 1_900), Origin::Feed);
        entry.metadata.authors = sourced((0..20).map(|a| long(a, 190)).collect(), Origin::Feed);
        entry.tags = clean_tags((0..10).map(|n| long(n, 38)));
        assert_eq!(entry.tags.len(), 10);
        entry
    };
    checkpoint();
    let before = size();
    for n in 0..200 {
        t.created(entry(n));
    }
    checkpoint();
    let grown = size() - before;
    let first = t.counted();
    assert!(first as u64 > grown * 2 / 3, "{first} of {grown}");

    // An ID that changes at each refresh stores one more key and link each time.
    for n in 0..5 {
        let renamed = NewItem {
            item_key: long(1_000 + n, 480),
            ..entry(0)
        };
        assert!(matches!(
            t.store.save_item(renamed),
            Ok(Saved::Unchanged(_))
        ));
    }
    assert!(t.counted() > first + 5 * 2_000);
}

/// Without them nothing shows that it is the same story, except that nothing changed.
#[test]
fn an_unchanged_entry_without_title_and_date_keeps_its_page() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let entry = || {
        let mut entry = item(feed, "a");
        entry.metadata.title = None;
        entry
    };
    let id = t.created(entry());
    t.save_page(id);
    assert_eq!(t.store.save_item(entry()).unwrap(), Saved::Unchanged(id));
    t.assert_holds_page(id);
}

#[test]
fn an_excerpt_is_noticed_in_a_language_without_spaces() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let entry = |text: String| {
        let mut entry = item(feed, "a");
        entry.blocks = paragraph(text);
        entry.text = plain_text(&entry.blocks);
        entry
    };
    let full = "日本語の長い記事。".repeat(300);
    let id = t.created(entry(full.clone()));
    t.store.save_item(entry("日本語の抜粋".into())).unwrap();
    assert_eq!(t.article(id).blocks, paragraph(full));
}

/// Damage to one article, whose title is "bad".
const DAMAGE: [&str; 6] = [
    "UPDATE article SET sort_date = 'zzz' WHERE title = 'bad'",
    "UPDATE article SET first_seen = '', sort_date = '' WHERE title = 'bad'",
    "UPDATE article SET site_name = CAST(x'ff' AS TEXT) WHERE title = 'bad'",
    "UPDATE article SET title = CAST(x'ff' AS TEXT) WHERE title = 'bad'",
    "UPDATE article_author SET name = CAST(x'ff' AS TEXT)
     WHERE article_id = (SELECT id FROM article WHERE title = 'bad')",
    "UPDATE article_tag SET display = CAST(x'ff' AS TEXT), key = CAST(x'ff' AS TEXT)
     WHERE article_id = (SELECT id FROM article WHERE title = 'bad')",
];

fn tagged(feed: Uuid, key: &str) -> NewItem {
    let mut tagged = item(feed, key);
    tagged.metadata.authors = sourced(vec!["Eva".into()], Origin::Feed);
    tagged.tags = tags(&[key]);
    tagged
}

#[test]
fn a_damaged_article_is_left_out_of_the_list_and_counted() {
    for damage in DAMAGE {
        let t = TestStore::new();
        let feed = t.feed("a");
        // Enough items for the rule of site-wide tags to look at them.
        for n in 0..10 {
            t.created(tagged(feed, &format!("good {n}")));
        }
        let bad = t.created(tagged(feed, "bad"));
        assert_eq!(t.titles().len(), 11);
        assert_eq!(t.store.skipped(), Skipped::default());
        t.change(damage);
        assert_eq!(t.titles().len(), 10, "{damage}");
        let skipped = Skipped {
            articles: 1,
            feeds: 0,
        };
        assert_eq!(t.store.skipped(), skipped, "{damage}");

        // The feed sends the entry again.
        let saved = t.store.save_item(tagged(feed, "bad")).unwrap();
        assert_eq!(saved, Saved::Unchanged(bad));
        assert_eq!(t.titles().len(), 11, "{damage}");
        assert_eq!(t.store.skipped(), Skipped::default());
        assert_eq!(t.tags(bad), ["bad"]);
        t.reopened().latest(100).unwrap();
    }
}

#[test]
fn an_unchanged_entry_repairs_a_damaged_article() {
    for damage in [
        "UPDATE article_content SET blocks = '[{'",
        "UPDATE article_content SET metadata = CAST(x'ff' AS TEXT)",
        "UPDATE article_content SET text = CAST(x'ff' AS TEXT)",
        "DELETE FROM article_content",
        "UPDATE item SET link = 'nowhere'",
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        let id = t.created(tagged(feed, "a"));
        let before = t.article(id);
        t.change(damage);
        assert_ne!(t.store.article(id).ok().flatten().as_ref(), Some(&before));
        let saved = t.store.save_item(tagged(feed, "a")).unwrap();
        assert_eq!(saved, Saved::Unchanged(id));
        assert_eq!(t.article(id), before, "{damage}");
    }
}

/// They only help to match entries, so without them everything else still works.
#[test]
fn damage_to_what_matches_entries_blocks_nothing() {
    for damage in [
        "UPDATE item SET published = 'zzz'",
        "UPDATE item SET title_key = CAST(x'ff' AS TEXT)",
        "UPDATE item SET normalized_link = CAST(x'ff' AS TEXT)",
        "UPDATE article_content SET entry = 'x'",
        "UPDATE article_content SET entry = CAST(x'ff' AS TEXT) WHERE source = 'page'",
        "UPDATE article_content SET entry = '{\"published\":\"zzz\"}' WHERE source = 'feed'",
        // As the migration copies a damaged date.
        &format!("UPDATE item SET published = 'zzz'; {BACK_TO_VERSION_4}"),
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        let entry = || story(feed, "Story", "https://a.example/a", MONDAY);
        let id = with_page(&t, entry());
        let shown = |article: Article| (article.blocks, article.metadata, article.tags);
        let before = shown(t.article(id));
        t.sql().execute_batch(damage).unwrap();
        let store = t.reopened();
        let article = || store.article(id).unwrap().unwrap();
        assert_eq!(shown(article()), before, "{damage}");
        assert_eq!(store.latest(10).unwrap().len(), 1, "{damage}");

        assert_eq!(store.save_item(entry()).unwrap(), Saved::Unchanged(id));
        assert_eq!(shown(article()), before, "{damage}");
        let mut edited = entry();
        edited.tags = tags(&["edited"]);
        assert_eq!(store.save_item(edited).unwrap(), Saved::Updated(id));
        assert_eq!(article().tags[0], tags(&["edited"])[0], "{damage}");
    }
}

#[test]
fn a_damaged_page_is_loaded_again() {
    for damage in [
        "UPDATE article_content SET blocks = '[{' WHERE source = 'page'",
        "UPDATE article_content SET metadata = '' WHERE source = 'page'",
        "UPDATE article_tag SET key = CAST(x'ff' AS TEXT) WHERE source = 'page'",
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        let id = t.created(item(feed, "a"));
        let before = t.article(id);
        t.save_page(id);
        let with_page = t.article(id);
        t.change(damage);
        // As if it had never been loaded.
        let article = t.article(id);
        assert_eq!(article.content_source, ContentSource::Feed, "{damage}");
        assert_eq!(article.metadata, before.metadata);
        assert_eq!(article.blocks, before.blocks);
        assert_eq!(article.tags, before.tags);
        assert_eq!(t.titles().len(), 1, "{damage}");

        let edited = NewItem {
            tags: tags(&["edited"]),
            ..item(feed, "a")
        };
        assert_eq!(t.store.save_item(edited).unwrap(), Saved::Updated(id));
        t.store.save_item(item(feed, "a")).unwrap();
        t.save_page(id);
        assert_eq!(t.article(id), with_page, "{damage}");
    }
}

#[test]
fn a_damaged_feed_is_left_out_and_counted() {
    let t = TestStore::new();
    let (first, _, third) = (t.feed("a"), t.feed("b"), t.feed("c"));
    t.change("UPDATE feed SET url = 'nowhere' WHERE title = 'b'");
    let feeds = t.store.feeds().unwrap();
    let ids: Vec<_> = feeds.iter().map(|feed| feed.id).collect();
    assert_eq!(ids, [first, third]);
    let skipped = Skipped {
        articles: 0,
        feeds: 1,
    };
    assert_eq!(t.store.skipped(), skipped);
}

#[test]
fn a_broken_database_is_an_error_and_not_an_empty_list() {
    let t = TestStore::new();
    t.created(item(t.feed("a"), "a"));
    t.sql()
        .execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE item_state; DROP TABLE feed;")
        .unwrap();
    assert!(matches!(t.store.latest(1), Err(StoreError::Database(_))));
    assert!(matches!(t.store.feeds(), Err(StoreError::Database(_))));
}

#[test]
fn a_deleted_row_comes_back() {
    let t = TestStore::new();
    let id = t.created(item(t.feed("a"), "a"));
    t.store.mark_read(id).unwrap();
    t.change("UPDATE item_state SET deleted_at = updated_at");
    assert!(!t.is_read(id));
    t.store.mark_read(id).unwrap();
    assert!(t.is_read(id));

    t.change("UPDATE subscription SET deleted_at = updated_at");
    t.feed("a");
    // Finds the row only when it is no longer deleted.
    t.change("UPDATE subscription SET updated_at = '' WHERE deleted_at IS NULL");
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_the_database() {
    use std::os::unix::fs::PermissionsExt;

    let t = TestStore::new();
    t.feed("a");
    let modes = || {
        let files = fs::read_dir(&t.folder).unwrap();
        let mode = |file: fs::DirEntry| file.metadata().unwrap().permissions().mode() & 0o777;
        files.map(|file| mode(file.unwrap())).collect::<Vec<_>>()
    };
    // The database and the two files that SQLite keeps beside it.
    assert_eq!(modes(), [0o600; 3]);

    let path = t.folder.join("test.db");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    t.reopened();
    assert_eq!(modes(), [0o600; 3]);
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
        id: t.store.add_feed(&link, "Año", None).unwrap(),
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
        paused_until: Some(Timestamp::now() + SignedDuration::from_mins(20)),
        failures: 3,
        moved_to: Some(url("https://new.example/")),
        last_error: Some(FeedError::Timeout),
        interval: Some(Duration::from_secs(1234)),
        failing: Failing {
            since: Some(days_ago(31)),
            days: 12,
            gone_days: 2,
            counted_at: Some(Timestamp::now() - SignedDuration::from_hours(5)),
        },
        stopped_at: Some(Timestamp::now()),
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
        t.store.save_page(id, common::page(version)).map(drop),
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

/// As when the app starts twice. SQLite does not wait by itself when it creates the files.
#[test]
fn a_new_database_can_be_opened_by_many_at_once() {
    const MANY: usize = 8;
    let t = TestStore::new();
    for round in 0..10 {
        let path = t.folder.join(format!("{round}.db"));
        let start = std::sync::Barrier::new(MANY);
        let open = || {
            start.wait();
            Store::open(&path).map(|store| store.feeds().unwrap().len())
        };
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..MANY).map(|_| scope.spawn(open)).collect();
            for thread in threads {
                assert_eq!(thread.join().unwrap().unwrap(), 0, "round {round}");
            }
        });
    }
}

#[test]
fn nothing_is_written_while_the_store_is_held() {
    use std::{sync::Arc, sync::mpsc, thread, time::Duration};

    let t = TestStore::new();
    let store = Arc::new(Store::open(&t.folder.join("test.db")).unwrap());
    let held = store.hold();
    let (send, saved) = mpsc::channel();
    let writer = store.clone();
    thread::spawn(move || send.send(writer.save_settings(&Default::default()).is_ok()));
    assert!(saved.recv_timeout(Duration::from_millis(200)).is_err());
    drop(held);
    assert_eq!(saved.recv_timeout(Duration::from_secs(10)), Ok(true));
}

// Episodes

const EPISODE: &str = "https://cdn.example/1.mp3?token=a";

#[test]
fn audio_reaches_an_entry_that_did_not_change() {
    let t = TestStore::new();
    let feed = t.feed("show");
    let with = |audio| NewItem {
        audio,
        ..item(feed, "one")
    };
    let id = t.created(with(None));
    let audio = || t.article(id).audio;
    assert_eq!(audio(), None);
    t.store.mark_read(id).unwrap();
    t.store.set_done(id, true).unwrap();
    let before = t.store.latest(10).unwrap();
    for (link, seconds) in [
        (EPISODE, 60),
        ("https://cdn.example/1.mp3?token=b", 60),
        ("https://cdn.example/1.mp3?token=b", 61),
    ] {
        let new = episode(link, seconds);
        let saved = t.store.save_item(with(new.clone())).unwrap();
        assert_eq!(saved, Saved::Unchanged(id));
        assert_eq!(audio(), new);
        assert_eq!(t.store.latest(10).unwrap(), before, "it is no news");
    }
    assert_eq!(t.reopened().article(id).unwrap().unwrap().audio, audio());
}

/// Some feeds give each episode a new token whenever they are asked. One write to the disk for each entry
/// would take seconds.
#[test]
fn new_addresses_of_episodes_are_written_together() {
    let t = TestStore::new();
    let feed = t.feed("show");
    let document = |token: &str| {
        let items = ["one", "two", "three"].map(|key| NewItem {
            audio: episode(&format!("https://cdn.example/{key}.mp3?token={token}"), 60),
            ..item(feed, key)
        });
        t.store.save_items(items.into(), None)
    };
    let saved = document("a").unwrap();
    let addresses = || {
        let found = saved.iter().map(|saved| match saved {
            Saved::Created(id) => t.article(*id).audio.unwrap().url.to_string(),
            other => panic!("{other:?}"),
        });
        found.collect::<Vec<_>>()
    };
    let before = addresses();
    let stop = "CREATE TRIGGER stop BEFORE UPDATE ON item WHEN NEW.item_key = 'three'
        BEGIN SELECT RAISE(ABORT, 'stop'); END;";
    t.sql().execute_batch(stop).unwrap();
    assert!(document("b").is_err());
    assert_eq!(addresses(), before, "none is written without the others");
    t.sql().execute_batch("DROP TRIGGER stop").unwrap();
    document("b").unwrap();
    assert!(addresses().iter().all(|link| link.ends_with("token=b")));
}

#[test]
fn an_entry_that_loses_its_enclosure_loses_its_audio() {
    let t = TestStore::new();
    let feed = t.feed("show");
    let with = |audio| NewItem {
        audio,
        ..item(feed, "one")
    };
    let id = t.created(with(episode(EPISODE, 60)));
    let audio = || t.article(id).audio;
    assert!(audio().is_some());
    t.store.save_item(with(None)).unwrap();
    assert_eq!(audio(), None);
}

/// A source gives them, and a later one may be less careful than that of feeds.
#[test]
fn a_false_episode_is_not_stored() {
    let t = TestStore::new();
    let feed = t.feed("show");
    let start = "https://cdn.example/";
    let long = |length: usize| format!("{start}{}", "a".repeat(length - start.len()));
    let stored = |audio| {
        let id = t.created(NewItem {
            audio,
            ..item(feed, &Uuid::now_v7().to_string())
        });
        t.article(id).audio
    };
    let longest = episode(&long(8_192), 60);
    assert_eq!(stored(longest.clone()), longest);
    for link in [
        &long(8_193),
        "file:///etc/a.mp3",
        "data:audio/mpeg,x",
        "https://show.example/feed",
    ] {
        assert_eq!(stored(episode(link, 60)), None, "{link:.40}");
    }
    let login = episode("https://ana:secret@cdn.example/1.mp3", 60);
    assert_eq!(stored(login), episode("https://cdn.example/1.mp3", 60));
}

#[test]
fn a_damaged_episode_does_not_hide_its_article() {
    let t = TestStore::new();
    let id = t.created(NewItem {
        audio: episode(EPISODE, 60),
        ..item(t.feed("show"), "one")
    });
    let audio = || t.article(id).audio;
    t.change("UPDATE item SET audio_seconds = -1");
    assert_eq!(audio().unwrap().seconds, None);
    t.change("UPDATE item SET audio = 'nonsense'");
    assert_eq!(audio(), None);
}

/// It could otherwise fill the disk with addresses that are new each time.
#[test]
fn the_address_of_an_episode_counts_as_content() {
    let t = TestStore::new();
    let feed = t.feed("show");
    t.created(item(feed, "one"));
    let alone = t.counted();
    t.created(NewItem {
        audio: episode(&format!("https://cdn.example/{}", "a".repeat(5_000)), 60),
        ..item(feed, "two")
    });
    let both = t.counted();
    assert!(both > 2 * alone + 5_000 - 100, "{alone} {both}");
}

#[test]
fn a_position_is_kept() {
    let t = TestStore::new();
    let id = t.created(item(t.feed("show"), "one"));
    assert_eq!(t.store.position(id).unwrap(), 0);
    let before = t.store.latest(10).unwrap();
    for seconds in [754, 12, 0, u32::MAX] {
        t.store.set_position(id, seconds).unwrap();
        assert_eq!(t.store.position(id).unwrap(), seconds);
    }
    assert_eq!(t.reopened().position(id).unwrap(), u32::MAX);
    assert_eq!(t.store.latest(10).unwrap(), before);
    is_not_found(t.store.position(Uuid::now_v7()));
    is_not_found(t.store.set_position(Uuid::now_v7(), 5));
    t.change("UPDATE listening SET seconds = -1");
    assert_eq!(t.store.position(id).unwrap(), 0, "damaged");
}

/// The files of episodes are in the feeds that were read before, and an unchanged feed is not sent
/// again.
#[test]
fn after_011_every_feed_is_read_in_full() {
    let t = TestStore::new();
    let feeds = ["one", "two"].map(|name| t.feed(name));
    let state = FetchState {
        etag: Some("e".into()),
        last_modified: Some("yesterday".into()),
        next_at: Some(Timestamp::now()),
        failures: 2,
        ..FetchState::default()
    };
    for feed in feeds {
        t.store.set_fetch_state(feed, &state).unwrap();
    }
    let state = t.store.fetch_state(feeds[0]).unwrap();
    let id = t.created(item(feeds[0], "one"));
    t.sql().execute_batch(BACK_TO_VERSION_10).unwrap();
    let store = t.reopened();
    let expected = FetchState {
        etag: None,
        last_modified: None,
        ..state
    };
    for feed in feeds {
        assert_eq!(store.fetch_state(feed).unwrap(), expected);
    }
    assert_eq!(store.article(id).unwrap().unwrap().audio, None);
    store.set_position(id, 5).unwrap();
    assert_eq!(store.position(id).unwrap(), 5);
}

/// As one that a later migration adds, for a part of the app that this one does not know.
#[test]
fn saving_the_state_of_a_fetch_keeps_a_column_that_it_does_not_name() {
    let t = TestStore::new();
    let feed = t.feed("one");
    let mut state = FetchState::default();
    t.store.set_fetch_state(feed, &state).unwrap();
    let later =
        "ALTER TABLE fetch_state ADD COLUMN later TEXT; UPDATE fetch_state SET later = 'kept'";
    t.sql().execute_batch(later).unwrap();
    state.failures = 3;
    t.store.set_fetch_state(feed, &state).unwrap();
    let sql = "SELECT later FROM fetch_state";
    let kept: Option<String> = t.sql().query_row(sql, [], |row| row.get(0)).unwrap();
    assert_eq!(kept.as_deref(), Some("kept"));
    assert_eq!(t.store.fetch_state(feed).unwrap(), state);
}

/// An old library may have many feeds, and some that failed for long: nobody knows on how many days.
#[test]
fn after_012_a_failing_feed_starts_to_count_from_now() {
    let t = TestStore::new();
    let feed = t.feed("dead");
    let state = FetchState {
        etag: Some("e".into()),
        next_at: Some(Timestamp::now()),
        failures: 40,
        last_error: Some(FeedError::NotFound),
        interval: Some(Duration::from_secs(1234)),
        ..FetchState::default()
    };
    t.store.set_fetch_state(feed, &state).unwrap();
    let many = "
        WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
        INSERT INTO feed (id, url, title) SELECT randomblob(16), 'https://' || i || '.example/', i FROM n;
        INSERT INTO subscription (id, feed_id, updated_at, device_id)
            SELECT randomblob(16), feed.id, '2026-01-01T00:00:00Z', device.id FROM feed, device
            WHERE true ON CONFLICT DO NOTHING;
        INSERT INTO fetch_state (feed_id, etag, next_at, failures, last_error, interval_s)
            SELECT feed.id, etag, next_at, failures, last_error, interval_s FROM feed, fetch_state
            WHERE true ON CONFLICT DO NOTHING;";
    t.sql().execute_batch(many).unwrap();
    t.sql().execute_batch(BACK_TO_VERSION_11).unwrap();
    let store = t.reopened();
    // Since 014, so that each names its picture.
    let state = FetchState {
        etag: None,
        ..state
    };
    let infos = store.feed_infos().unwrap();
    assert_eq!(infos.len(), 5001);
    for info in infos {
        assert_eq!(info.stopped, None);
        assert_eq!(info.last_error, Some(FeedError::NotFound));
    }
    for feed in store.feeds().unwrap().iter().step_by(500) {
        // Also `failing`, which is all zero.
        assert_eq!(store.fetch_state(feed.id).unwrap(), state);
    }
}
