//! Earlier texts of an article, and newer ones that did not take its place.

mod common;

use common::{BACK_TO_VERSION_12, TestStore, days_ago, episode, item, paragraph, sourced, url};
use feedstone_core::blocks::{Block, BlockKind, Inline, plain_text};
use feedstone_core::extract::metadata::{ArticleDate, Origin};
use feedstone_core::extract::tags::clean_tags;
use feedstone_core::pipeline::needs_page;
use feedstone_core::store::{ContentSource, KeptVersion, NewItem, NewPage, Saved};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

const STORY: &str = "https://news.example/story";

impl TestStore {
    fn kept(&self, id: Uuid) -> Vec<KeptVersion> {
        self.store.kept_versions(id).unwrap()
    }

    fn kept_texts(&self, id: Uuid) -> Vec<String> {
        let kept = self.kept(id);
        kept.iter().map(|one| plain_text(&one.blocks)).collect()
    }

    fn only_kept(&self, id: Uuid) -> KeptVersion {
        let mut kept = self.kept(id);
        assert_eq!(kept.len(), 1, "{kept:?}");
        kept.remove(0)
    }

    fn with_text(&self, id: Uuid, text: &str) -> KeptVersion {
        let mut kept = self.kept(id).into_iter();
        let found = kept.find(|one| plain_text(&one.blocks) == text);
        found.unwrap_or_else(|| panic!("no version {text:?}"))
    }

    fn text(&self, id: Uuid) -> String {
        plain_text(&self.store.article(id).unwrap().unwrap().blocks)
    }

    fn save(&self, item: NewItem) -> Uuid {
        match self.store.save_item(item).unwrap() {
            Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => id,
            Saved::LeftOut => panic!("left out"),
        }
    }

    /// Saves the page that a load of this article would bring from `at`.
    fn load(&self, id: Uuid, at: &str, text: &str) {
        let page = page(self, id, at, text);
        self.store.save_page(id, page).unwrap();
    }

    /// Makes what is shown as old as if it had been seen then.
    fn seen(&self, id: Uuid, at: Timestamp) {
        let sql = "UPDATE article_content SET seen_at = ?2 WHERE article_id = ?1";
        let changed = self.sql().execute(sql, (id.as_bytes(), format!("{at:.9}")));
        assert!(changed.unwrap() > 0);
    }

    fn count(&self, table: &str) -> u32 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.sql().query_row(&sql, [], |row| row.get(0)).unwrap()
    }

    /// Changes the text of the entry, once for each of `numbers`, a day after the one before.
    fn change_daily(&self, feed: Uuid, numbers: std::ops::Range<i64>) {
        for n in numbers {
            let id = self.save(entry(feed, &numbered(n)));
            self.seen(id, days_ago(1_000 - n));
        }
    }
}

fn numbered(n: i64) -> String {
    format!("The council counted {n} lamps in the harbour.")
}

fn page(t: &TestStore, id: Uuid, at: &str, text: &str) -> NewPage {
    let version = t.store.article(id).unwrap().unwrap().feed_version;
    NewPage {
        final_url: url(at),
        blocks: paragraph(text.into()),
        text: text.into(),
        ..common::page(version)
    }
}

/// The one entry of a feed that answers from the site of the story.
fn entry(feed: Uuid, text: &str) -> NewItem {
    NewItem {
        link: Some(url(STORY)),
        origin: Some(url("https://news.example/")),
        blocks: paragraph(text.into()),
        text: text.into(),
        ..item(feed, "story")
    }
}

fn excerpt(feed: Uuid, text: &str) -> NewItem {
    NewItem {
        is_excerpt: true,
        ..entry(feed, text)
    }
}

fn long(end: &str) -> String {
    format!(
        "{} {end}",
        ["What happened, from first to last."; 9].join(" ")
    )
}

#[test]
fn a_replaced_text_is_kept_whole() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let first = |text: &str| {
        let mut item = entry(feed, text);
        item.metadata.authors = sourced(vec!["Ana".into()], Origin::Feed);
        item.tags = clean_tags(["Harbour".into()]);
        item.discussion = Some(url("https://talk.example/1"));
        item
    };
    let before = Timestamp::now();
    let old = first("The council voted for the lamp.");
    let id = t.created(old);
    let after = Timestamp::now();
    let mut new = entry(feed, "The council voted against the lamp.");
    new.metadata.title = sourced("A new title".into(), Origin::Feed);
    assert_eq!(t.save(new), id);

    let kept = t.only_kept(id);
    let old = first("The council voted for the lamp.");
    assert_eq!(kept.source, ContentSource::Feed);
    assert_eq!(kept.metadata, old.metadata);
    assert_eq!((kept.tags, kept.blocks), (old.tags, old.blocks));
    assert_eq!(kept.origin, old.origin);
    assert!((before..=after).contains(&kept.seen_at));
    assert!(kept.is_first && !kept.is_read && !kept.is_saved && !kept.is_excerpt);

    // The page is a source of its own.
    let id = t.created(NewItem {
        link: Some(url("https://news.example/other")),
        ..excerpt(t.feed("other"), "What happened.")
    });
    let at = "https://news.example/story?page";
    t.load(id, at, "The keeper was asked.");
    assert_eq!(t.kept(id), []);
    t.load(id, STORY, "The keeper was not asked.");
    let kept = t.only_kept(id);
    assert_eq!(kept.source, ContentSource::Page);
    assert_eq!(kept.origin, Some(url(at)));
    assert_eq!(plain_text(&kept.blocks), "The keeper was asked.");
    assert_eq!(kept.metadata.word_count, 500);
    assert!(kept.is_first);
}

#[test]
fn an_unchanged_entry_writes_nothing() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "The council voted."));
    t.store.mark_read(id).unwrap();
    let marks = t.count("article_content_state");
    let entry = entry(feed, "The council voted.");
    assert_eq!(t.store.save_item(entry).unwrap(), Saved::Unchanged(id));
    assert_eq!(t.kept(id), []);
    assert_eq!(t.count("article_content_state"), marks);
}

#[test]
fn a_changed_counter_keeps_nothing() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let points = |n: u32| {
        let mut item = entry(feed, "The council voted.");
        item.blocks.extend(paragraph(format!("{n} points")));
        item.text = plain_text(&item.blocks);
        item
    };
    let id = t.created(points(1));
    t.store.mark_read(id).unwrap();
    for n in 2..5 {
        t.save(points(n));
    }
    assert_eq!(t.kept(id), []);
    // It is still the text that was read.
    t.save(entry(feed, "The council did not vote."));
    let kept = t.only_kept(id);
    assert_eq!(plain_text(&kept.blocks), "The council voted.\n4 points");
    assert!(kept.is_read);
}

/// Today's rules replace a saved text also when only its counter changed. A counter that never rests
/// still makes only one version.
#[test]
fn a_saved_text_is_kept_also_when_only_a_counter_changed() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let points = |n: u32| {
        let mut item = entry(feed, "The council voted.");
        item.blocks.extend(paragraph(format!("{n} points")));
        item.text = plain_text(&item.blocks);
        item
    };
    let id = t.created(points(1));
    t.store.set_saved(id, true).unwrap();
    for n in 2..9 {
        t.save(points(n));
    }
    let kept = t.only_kept(id);
    assert_eq!(plain_text(&kept.blocks), "The council voted.\n1 points");
    assert!(kept.is_saved);
}

/// The one that a saved article does not take, such as a login page. Also when it is of another site.
#[test]
fn a_refused_page_is_kept() {
    for at in [STORY, "https://login.example/"] {
        let t = TestStore::new();
        let id = t.created(excerpt(t.feed("news"), "What happened."));
        t.load(id, STORY, &long("The end."));
        t.store.set_saved(id, true).unwrap();
        for _ in 0..2 {
            t.load(id, at, "Please log in.");
            assert_eq!(t.text(id), long("The end."));
            let kept = t.only_kept(id);
            assert_eq!(plain_text(&kept.blocks), "Please log in.");
            assert_eq!(kept.origin, Some(url(at)));
            assert!(!kept.is_first && !kept.is_saved);
        }
        assert!(!needs_page(&t.store.article(id).unwrap().unwrap()));
        // The same text as the shown one is no version.
        t.load(id, STORY, &long("The end."));
        assert_eq!(t.kept_texts(id), ["Please log in."]);
    }
}

#[test]
fn a_cut_text_is_kept() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let titled = |title: &str, text: &str| {
        let mut item = entry(feed, text);
        item.metadata.title = sourced(title.into(), Origin::Feed);
        // With another title, only its date tells that it is the same story.
        let at = Timestamp::UNIX_EPOCH;
        item.metadata.published = sourced(ArticleDate { at, exact: true }, Origin::Feed);
        item
    };
    let id = t.created(titled("The vote", &long("The end.")));
    t.store.mark_read(id).unwrap();
    t.save(titled("No vote", "It is over."));
    assert_eq!(t.text(id), long("The end."));

    // Each with its own title.
    let expected = [
        ("The vote", long("The end.")),
        ("No vote", "It is over.".into()),
    ];
    let kept = || {
        let kept = t.kept(id).into_iter();
        kept.map(|one| {
            let title = one.metadata.title.unwrap().value;
            (title, plain_text(&one.blocks))
        })
        .collect::<Vec<_>>()
    };
    let expected = expected.map(|(title, text)| (title.to_owned(), text));
    assert_eq!(kept(), expected);
    let first = t.with_text(id, &long("The end."));
    assert!(first.is_first && first.is_read);

    // What was shown meanwhile is no text of its own, but it was read and saved.
    t.store.set_saved(id, true).unwrap();
    t.save(titled("Another vote", &long("Now it is over.")));
    assert_eq!(t.text(id), long("Now it is over."));
    assert_eq!(kept(), expected);
    let first = t.with_text(id, &long("The end."));
    assert!(first.is_read && first.is_saved);
}

/// A feed that cuts its text more and more.
#[test]
fn a_text_that_is_cut_again_and_again_is_kept_once() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, &long("The end.")));
    for text in ["One.", "Two.", "Three."] {
        t.save(entry(feed, text));
        assert_eq!(t.text(id), long("The end."));
    }
    let texts = [&*long("The end."), "One.", "Two.", "Three."];
    assert_eq!(t.kept_texts(id), texts);
}

#[test]
fn the_same_text_again_is_kept_once() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    let first_seen = Timestamp::now();
    for _ in 0..5 {
        t.save(entry(feed, "Two lamps."));
        t.save(entry(feed, "One lamp."));
    }
    assert_eq!(t.kept_texts(id), ["One lamp.", "Two lamps."]);
    assert!(t.kept(id)[0].seen_at < first_seen);
    // What the user does with it when it is back is not lost either.
    t.store.mark_read(id).unwrap();
    t.save(entry(feed, "Two lamps."));
    assert!(t.with_text(id, "One lamp.").is_read);
}

#[test]
fn a_text_that_was_read_is_marked() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.store.mark_read(id).unwrap();
    t.save(entry(feed, "Two lamps."));
    t.save(entry(feed, "Three lamps."));
    assert!(t.with_text(id, "One lamp.").is_read);
    assert!(!t.with_text(id, "Two lamps.").is_read);
}

/// Or a feed could make as many texts that stay as it likes, while the reader is open.
#[test]
fn a_change_under_an_open_article_is_not_read() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(excerpt(feed, "What happened."));
    t.store.mark_read(id).unwrap();
    // This is what the user waits for.
    t.load(id, STORY, &long("One."));
    for text in ["Two.", "Three.", "Four."] {
        t.save(excerpt(feed, &format!("What happened. {text}")));
        t.load(id, STORY, &long(text));
    }
    let read: Vec<_> = t.kept(id).into_iter().filter(|one| one.is_read).collect();
    let texts: Vec<_> = read.iter().map(|one| plain_text(&one.blocks)).collect();
    assert_eq!(texts, ["What happened.".to_owned(), long("One.")]);
}

/// Opening the article again loads the page of the changed entry.
#[test]
fn a_page_that_is_loaded_for_the_reader_is_read() {
    let t = TestStore::new();
    let feed = t.feed("talk");
    // On another site, so the page is shown alone.
    let version = |text: &str| NewItem {
        origin: Some(url("https://talk.example/")),
        ..excerpt(feed, text)
    };
    let id = t.created(version("Look at this."));
    for text in ["One.", "Two.", "Three."] {
        t.save(version(&format!("Look at this. {text}")));
        t.store.mark_read(id).unwrap();
        t.load(id, STORY, &long(text));
        assert_eq!(t.text(id), long(text));
    }
    for text in ["One.", "Two."] {
        assert!(t.with_text(id, &long(text)).is_read, "{text}");
    }
}

#[test]
fn a_saved_text_is_marked_when_it_is_replaced() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.store.set_saved(id, true).unwrap();
    t.save(entry(feed, "Two lamps."));
    t.save(entry(feed, "Three lamps."));
    assert!(t.with_text(id, "One lamp.").is_saved);
    // The user never saved this one.
    assert!(!t.with_text(id, "Two lamps.").is_saved);
    t.store.set_saved(id, false).unwrap();
    assert!(t.with_text(id, "One lamp.").is_saved);
}

#[test]
fn the_first_the_read_and_the_saved_stay() {
    let t = TestStore::new();
    let feed = t.feed("news");
    t.change_daily(feed, 0..10);
    let id = t.save(entry(feed, &numbered(9)));
    t.store.mark_read(id).unwrap();
    t.change_daily(feed, 10..20);
    t.store.set_saved(id, true).unwrap();
    // Each follows the one before it in no time at all.
    for n in 20..120 {
        t.save(entry(feed, &numbered(n)));
    }
    let texts = t.kept_texts(id);
    assert_eq!(texts.len(), 30 + 4, "and the newest");
    assert!(t.with_text(id, &numbered(0)).is_first);
    assert!(t.with_text(id, &numbered(9)).is_read);
    assert!(t.with_text(id, &numbered(19)).is_saved);
    assert_eq!(texts.last(), Some(&numbered(118)));
}

/// An attacker cannot push out a text that stood for some time.
#[test]
fn the_fastest_changes_go_first() {
    let t = TestStore::new();
    let feed = t.feed("news");
    t.change_daily(feed, 0..20);
    for n in 20..1_000 {
        t.save(entry(feed, &numbered(n)));
    }
    let id = t.save(entry(feed, &numbered(999)));
    let texts = t.kept_texts(id);
    assert_eq!(texts.len(), 30 + 2);
    let slow: Vec<_> = (0..20).map(numbered).collect();
    assert_eq!(texts[..20], slow);
}

/// The site corrected it minutes after the first one, and then left it alone for a week.
#[test]
fn a_text_that_stood_for_a_week_stays() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let minutes = |n: i64| days_ago(8) + SignedDuration::from_mins(n);
    let id = t.created(entry(feed, "One lamp."));
    t.seen(id, minutes(0));
    t.save(entry(feed, "Two lamps."));
    t.seen(id, minutes(10));
    let week = 7 * 24 * 60;
    for n in 0..60 {
        t.save(entry(feed, &numbered(n)));
        t.seen(id, minutes(week + 15 * n));
    }
    let texts = t.kept_texts(id);
    assert_eq!(texts.len(), 30 + 2);
    assert_eq!(texts[..2], ["One lamp.", "Two lamps."]);
}

/// One version is larger than all that may be kept, but nothing else has its text any more.
#[test]
fn a_huge_text_is_kept_until_the_next_one() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let huge = |text: &str| {
        let mut item = entry(feed, text);
        item.metadata.description = sourced("a".repeat(3_100_000), Origin::Feed);
        item
    };
    let id = t.created(entry(feed, "One lamp."));
    t.save(huge("Two lamps."));
    t.save(huge("Three lamps."));
    assert_eq!(t.kept_texts(id), ["One lamp.", "Two lamps."]);
    t.save(huge("Four lamps."));
    assert_eq!(t.kept_texts(id), ["One lamp.", "Three lamps."]);
}

#[test]
fn versions_count_in_the_limit_of_a_feed() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, &long("One.")));
    let bytes = || -> i64 {
        let sql = "SELECT sum(bytes) FROM recent_content";
        t.sql().query_row(sql, [], |row| row.get(0)).unwrap()
    };
    let kept = || -> i64 {
        let sql = "SELECT ifnull(sum(octet_length(content) + octet_length(metadata)
            + octet_length(entry)), 0) FROM article_version";
        t.sql().query_row(sql, [], |row| row.get(0)).unwrap()
    };
    let shown = bytes();
    t.save(entry(feed, &long("Two.")));
    assert!(kept() > 0);
    assert_eq!(bytes(), shown + kept());
    t.save(entry(feed, &long("Six.")));
    assert_eq!(t.kept(id).len(), 2);
    assert_eq!(bytes(), shown + kept());

    // What is over the limit is left out, and changes nothing.
    let near = "UPDATE recent_content SET bytes = 49999000, article_id = ?1";
    let other = t.created(NewItem {
        item_key: "other".into(),
        link: None,
        ..item(feed, "other")
    });
    let remove = "DELETE FROM recent_content WHERE article_id <> ?1";
    t.sql().execute(remove, [other.as_bytes()]).unwrap();
    t.sql().execute(near, [other.as_bytes()]).unwrap();
    let before = t.kept(id);
    let next = entry(feed, &long("Ten."));
    assert_eq!(t.store.save_item(next).unwrap(), Saved::LeftOut);
    assert_eq!(t.kept(id), before);
    assert_eq!(t.text(id), long("Six."));
}

/// A crash ends the transaction as an error does, whichever part of it comes first.
#[test]
fn an_error_keeps_the_old_state() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(excerpt(feed, "One lamp."));
    t.load(id, STORY, &long("One."));
    t.store.mark_read(id).unwrap();
    t.store.set_saved(id, true).unwrap();
    for at in [
        "INSERT ON article_version",
        "INSERT ON article_version_state",
        "UPDATE ON article_content_state",
        "INSERT ON article_content",
        "INSERT ON recent_content",
    ] {
        let stop =
            format!("CREATE TRIGGER stop BEFORE {at} BEGIN SELECT RAISE(ABORT, 'stop'); END;");
        t.sql().execute_batch(&stop).unwrap();
        assert!(
            t.store.save_item(excerpt(feed, "Two lamps.")).is_err(),
            "{at}"
        );
        if !at.ends_with("recent_content") {
            let page = page(&t, id, STORY, &long("Two."));
            assert!(t.store.save_page(id, page).is_err(), "{at}");
        }
        t.sql().execute_batch("DROP TRIGGER stop").unwrap();
        assert_eq!(t.kept(id), [], "{at}");
        assert_eq!(t.text(id), long("One."), "{at}");
    }
    // The marks were not lost either.
    t.save(excerpt(feed, "Two lamps."));
    t.load(id, STORY, &long("Two."));
    let kept = t.kept(id);
    assert_eq!(kept.len(), 2);
    assert!(kept.iter().all(|one| one.is_read && one.is_saved));
}

/// Joining takes "read" back for the story, but the text was read all the same.
#[test]
fn a_mark_stays_with_its_text_when_stories_join_and_part() {
    let t = TestStore::new();
    let (news, talk) = (t.feed("news"), t.feed("talk"));
    let of_talk = |text: &str, link: &str| NewItem {
        link: Some(url(link)),
        origin: Some(url("https://talk.example/")),
        ..entry(talk, text)
    };
    let elsewhere = "https://talk.example/1";
    let read = t.created(of_talk("A text of talk.", elsewhere));
    t.store.mark_read(read).unwrap();
    let lead = t.created(entry(news, "One lamp."));
    t.store.set_saved(lead, true).unwrap();
    for link in [STORY, elsewhere, STORY] {
        t.save(of_talk("A text of talk.", link));
    }
    t.save(of_talk("Another text.", STORY));
    t.save(entry(news, "Two lamps."));
    let of_read = t.only_kept(read);
    assert_eq!(plain_text(&of_read.blocks), "A text of talk.");
    assert!(of_read.is_read && !of_read.is_saved);
    let of_lead = t.only_kept(lead);
    assert_eq!(plain_text(&of_lead.blocks), "One lamp.");
    assert!(of_lead.is_saved && !of_lead.is_read);
    // Each keeps its own when they part.
    t.save(of_talk("Another text.", elsewhere));
    assert_eq!((t.kept(read), t.kept(lead)), (vec![of_read], vec![of_lead]));
}

/// The words of a feed stand beside the page of another site, and both were read.
#[test]
fn a_comment_beside_a_page_is_marked_too() {
    let t = TestStore::new();
    let talk = t.feed("talk");
    let version = |text: &str| NewItem {
        origin: Some(url("https://talk.example/")),
        ..entry(talk, text)
    };
    let comment = "I wrote this comment about the lamp in the harbour, which I love.";
    let id = t.created(version(comment));
    t.load(id, STORY, &long("The end."));
    assert!(t.store.article(id).unwrap().unwrap().comment.is_some());
    t.store.mark_read(id).unwrap();
    t.save(version(
        "I take back all that I wrote about the lamp in the harbour.",
    ));
    assert!(t.with_text(id, comment).is_read);
}

#[test]
fn versions_stay_when_the_feed_is_removed() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.save(entry(feed, "Two lamps."));
    let kept = t.kept(id);
    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.kept(id), kept);
    assert_eq!(t.reopened().kept_versions(id).unwrap(), kept);
}

/// Nothing cleans up articles yet. When something does, no text stays behind without its article.
#[test]
fn versions_go_with_their_article() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.save(entry(feed, "Two lamps."));
    t.save(entry(feed, "Three lamps."));
    t.store.mark_read(id).unwrap();
    t.save(entry(feed, "Four lamps."));
    let sql = t.sql();
    sql.pragma_update(None, "foreign_keys", true).unwrap();
    // Whatever cleans up articles has to see to these itself.
    sql.execute_batch("DELETE FROM item_state; DELETE FROM search_row;")
        .unwrap();
    sql.execute("DELETE FROM article", []).unwrap();
    for table in [
        "article_version",
        "article_version_state",
        "article_content_state",
    ] {
        assert_eq!(t.count(table), 0, "{table}");
    }
}

/// The address of a private feed can stand in its own text.
#[test]
fn a_version_has_no_address_of_the_feed() {
    let t = TestStore::new();
    let secret = url("https://news.example/feed?token=secret");
    let feed = t.store.add_feed(&secret, "news", None).unwrap();
    let version = |text: &str| {
        let link = Inline::Link {
            url: secret.clone(),
            text: vec![Inline::Text(text.into())],
        };
        let kind = BlockKind::Paragraph {
            text: vec![Inline::Text("Read: ".into()), link],
        };
        let blocks = vec![Block { id: 0, kind }];
        NewItem {
            text: plain_text(&blocks),
            blocks,
            origin: None,
            ..entry(feed, "")
        }
    };
    let id = t.created(version(&long("One.")));
    t.save(version("A short one."));
    t.save(version(&long("Two.")));
    let kept = t.kept(id);
    assert_eq!(kept.len(), 2);
    for one in &kept {
        assert!(!format!("{one:?}").contains("secret"), "{one:?}");
        assert_eq!(one.origin, Some(url("https://news.example/")));
    }
}

/// A new address of an episode is no other text.
#[test]
fn a_new_address_of_the_sound_is_no_version() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let version = |token: u32| NewItem {
        audio: episode(&format!("https://cdn.example/{token}.mp3"), 60),
        ..entry(feed, "The notes.")
    };
    let id = t.created(version(1));
    t.store.set_saved(id, true).unwrap();
    t.save(version(2));
    assert_eq!(t.kept(id), []);
}

#[test]
fn a_damaged_version_is_left_out() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.save(entry(feed, "Two lamps."));
    t.save(entry(feed, "Three lamps."));
    for damage in [
        "content = x'00'",
        "content = substr(content, 1, 20)",
        "size = 1",
        "size = 9223372036854775807",
        "size = -1",
        "metadata = 'none'",
        "seen_at = 'long ago'",
        "source = 'elsewhere'",
    ] {
        let t = t.copy();
        t.change(&format!(
            "UPDATE article_version SET {damage} WHERE is_first"
        ));
        assert_eq!(t.kept_texts(id), ["Two lamps."], "{damage}");
        t.save(entry(feed, "Four lamps."));
        assert_eq!(t.kept_texts(id).last().unwrap(), "Three lamps.", "{damage}");
    }
}

/// What was read and saved before is as safe as what comes now.
#[test]
fn an_old_library_keeps_what_was_read_and_saved() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.store.mark_read(id).unwrap();
    t.store.set_saved(id, true).unwrap();
    t.sql().execute_batch(BACK_TO_VERSION_12).unwrap();
    let store = t.reopened();
    store.save_item(entry(feed, "Two lamps.")).unwrap();
    let kept = store.kept_versions(id).unwrap();
    assert_eq!(kept.len(), 1);
    assert!(kept[0].is_first && kept[0].is_read && kept[0].is_saved);
    assert!(Timestamp::now().duration_since(kept[0].seen_at) < SignedDuration::from_mins(10));
}
