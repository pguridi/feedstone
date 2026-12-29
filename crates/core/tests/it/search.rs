//! Search, tested through real SQLite files.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::time::{Duration, Instant};

use crate::common::{self, TestStore, item, page, paragraph, sourced};
use feedstone_core::blocks::plain_text;
use feedstone_core::extract::metadata::{ArticleDate, Metadata, Origin};
use feedstone_core::extract::tags::clean_tags;
use feedstone_core::home::Page;
use feedstone_core::search::{Query, fold};
use feedstone_core::store::{NewFeed, NewItem, NewPage, Outline, Store, StoreError};
use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, ErrorCode, ToSql};
use uuid::Uuid;

/// The state of a library from before search, which 010 leaves to `catch_up`.
const NOT_INDEXED: &str = "DELETE FROM search_index; UPDATE search_row SET outdated = 1;";

fn search(store: &Store, text: &str) -> Page {
    let query = Query::parse(text).unwrap_or_else(|| panic!("nothing to search in {text:?}"));
    store.search(&query, None).unwrap()
}

fn found(store: &Store, text: &str) -> Vec<Uuid> {
    let page = search(store, text);
    page.items.iter().map(|item| item.id).collect()
}

impl TestStore {
    /// What the first page has.
    fn found(&self, text: &str) -> Vec<Uuid> {
        found(&self.store, text)
    }

    fn finds(&self, text: &str) -> bool {
        !self.found(text).is_empty()
    }

    fn count(&self, sql: &str) -> i64 {
        self.sql().query_row(sql, [], |row| row.get(0)).unwrap()
    }

    /// How many articles the index does not have as they are now.
    fn outdated(&self) -> i64 {
        self.count("SELECT count(*) FROM search_row WHERE outdated")
    }

    /// Saves the page at `link` for an article.
    fn load_tagged(&self, id: Uuid, link: &str, text: &str, tag: &str) {
        let article = self.article(id);
        let loaded = NewPage {
            final_url: common::url(link),
            blocks: paragraph(text.to_owned()),
            text: text.to_owned(),
            tags: clean_tags([tag.to_owned()]),
            ..page(article.feed_version)
        };
        self.store.save_page(id, loaded).unwrap();
    }

    /// The same, with those that wait for their group first, and then for whose pictures they show.
    fn all_waiting(&self) -> i64 {
        self.outdated()
            + self.count("SELECT count(*) FROM article WHERE page_key IS NULL")
            + self.count("SELECT count(*) FROM article WHERE pictures_of IS NULL")
    }
}

/// An article with this title and text.
fn story(feed: Uuid, title: &str, text: &str) -> NewItem {
    let mut new = item(feed, title);
    new.link = None;
    new.blocks = paragraph(text.into());
    new.text = plain_text(&new.blocks);
    new
}

fn dated(mut new: NewItem, minutes: i64) -> NewItem {
    let start: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
    let date = ArticleDate {
        at: start + SignedDuration::from_mins(minutes),
        exact: true,
    };
    new.metadata.published = sourced(date, Origin::Feed);
    new
}

/// Whether `query` finds an article with this text. The index must not decide that: it is the same
/// for an article that is compared without it.
fn is_match(query: &str, text: &str) -> bool {
    let t = TestStore::new();
    t.created(story(t.feed("feed"), "title", text));
    let found = t.finds(query);
    t.change("UPDATE search_row SET outdated = 1");
    assert_eq!(
        t.finds(query),
        found,
        "{query} in {text}, without the index"
    );
    found
}

/// One step of at most 10 articles, which may be the last to be put in groups, the last to wait for their
/// pictures and the first to be indexed. How many it gets done depends on the computer. False at the end.
fn catches_up(t: &TestStore, store: &Store) -> bool {
    let before = t.all_waiting();
    let is_left = store.catch_up(10).unwrap();
    let after = t.all_waiting();
    assert_eq!(is_left, after > 0);
    assert!(before == 0 || (after < before && before - after <= 30));
    is_left
}

// What is found.

#[test]
fn accents_and_capitals_do_not_matter() {
    for (query, text) in [
        ("acao", "Ação"),
        ("SÃO", "são"),
        ("ação", "acao"),
        ("sa\u{303}o", "são"),
        ("ESPAÑA", "Espana"),
    ] {
        assert!(is_match(query, text), "{query} in {text}");
    }
    assert_eq!(fold("  Ação\u{a0}de\n\nGRAÇAS\0! "), "acao de gracas !");
    // Marks that make another letter stay, in one form.
    assert_eq!(fold("か\u{3099}"), "が");
}

#[test]
fn the_shape_of_quotes_and_dashes_does_not_matter() {
    for (query, text) in [
        ("don't", "I don’t know"),
        ("don’t", "I don't know"),
        ("\"don't know\"", "I donʼt know"),
        ("O´Brien", "O'Brien"),
        ("well-known", "a well‑known fact"),
        ("2020-2024", "2020–2024"),
        ("\"yes - no\"", "yes — no"),
        ("“exact words”", "some exact words"),
        ("«exact words»", "some exact words"),
        ("x\"y", "x”y"),
    ] {
        assert!(is_match(query, text), "{query} in {text}");
    }
    assert!(!is_match("“words exact”", "some exact words"));
    assert!(!is_match("dont", "don’t"));
}

#[test]
fn characters_that_show_nothing_do_not_matter() {
    for (query, text) in [
        ("donaudampf", "Donau\u{ad}dampf\u{ad}schiff"),
        ("supermodel", "super\u{200b}model"),
        ("super\u{2060}model", "supermodel"),
        ("\"a b\"", "a\u{200b} b"),
        ("AI", "an A\u{feff}I model"),
        // Between a letter and its accent.
        ("acao", "ac\u{2060}\u{327}a\u{200b}\u{303}o"),
        ("が", "か\u{200b}\u{3099}"),
    ] {
        assert!(is_match(query, text), "{query:?} in {text:?}");
    }
    assert_eq!(fold("a \u{200b} b"), "a b");
    assert_eq!(Query::parse("\u{200b} \u{ad}"), None);
}

#[test]
fn letters_that_many_keyboards_lack_are_found_without_them() {
    for (query, text) in [
        ("lodz", "Łódź"),
        ("oresund", "Øresund"),
        ("dakovo", "Đakovo"),
        ("strasse", "Straße"),
        ("STRASSE", "STRAẞE"),
        ("aether", "Æther"),
        ("oeuvre", "Œuvre"),
        ("thor", "Þór"),
        ("gudrun", "Guðrún"),
        ("isparta", "ısparta"),
        ("ISTANBUL", "İstanbul"),
        ("ΚΩΣ", "Κώστας"),
        ("ΣΟΦΟΣ", "σοφοσα"),
        ("Łódź", "lodz"),
        ("Straße", "strasse"),
    ] {
        assert!(is_match(query, text), "{query} in {text}");
    }
}

#[test]
fn languages_without_spaces_are_found_inside_a_text() {
    for query in ["日本語", "日本", "語", "本語の記"] {
        assert!(is_match(query, "これは日本語の記事"), "{query}");
    }
    assert!(!is_match("本日", "日本語の記事"));
    // Korean writes particles onto its words.
    assert!(is_match("서울", "서울은 크다"));
}

#[test]
fn a_short_term_is_a_whole_word() {
    for text in [
        "An AI model",
        "AI",
        "(AI)",
        "the AI-model",
        "日本のAIの記事",
    ] {
        assert!(is_match("AI", text), "{text}");
    }
    for text in ["he said", "aid", "AI2", "main", "naïf"] {
        assert!(!is_match("AI", text), "{text}");
    }
    assert!(is_match("C#", "Learn C# now"));
    assert!(!is_match("C#", "Learn C now"));
    assert!(!is_match("C#", "ABC# now"));
    // The first place may be inside a word, and a later one not.
    assert!(is_match("ai", "said ai"));
}

#[test]
fn a_longer_term_is_found_inside_words() {
    assert!(is_match("model", "Supermodels"));
    assert!(!is_match("model", "mode mod ode del"));
}

#[test]
fn every_term_must_match_in_any_order() {
    let text = "the quick brown fox";
    for query in ["fox quick", "quick fox", "  quick   brown  ", "QUICK the"] {
        assert!(is_match(query, text), "{query}");
    }
    assert!(!is_match("quick dog", text));
    assert!(!is_match("quick ox", text));
}

#[test]
fn words_in_quotes_stay_together() {
    let text = "some exact\n words here";
    assert!(is_match("\"exact words\"", text));
    assert!(is_match("here \"exact words\"", text));
    assert!(is_match("\"exact  WORDS\"", text));
    // While it is still being written.
    assert!(is_match("\"exact wor", text));
    assert!(!is_match("\"words exact\"", text));
}

#[test]
fn each_field_is_searched_by_itself() {
    let t = TestStore::new();
    let mut new = story(t.feed("gazette"), "Morning news", "Rain again");
    new.metadata.authors = sourced(vec!["Ana Gómez".into(), "Li".into()], Origin::Feed);
    new.tags = clean_tags(["Weather".to_owned()]);
    let id = t.created(new);
    for query in ["morning", "rain", "gomez", "li", "weather", "gazette"] {
        assert_eq!(t.found(query), [id], "{query}");
    }
    // Terms may be in different fields, but not one term.
    assert_eq!(t.found("morning rain"), [id]);
    for query in ["\"news rain\"", "\"news ana\"", "newsrain", "\"gomez li\""] {
        assert!(!t.finds(query), "{query}");
    }
}

#[test]
fn site_wide_tags_are_not_found() {
    let t = TestStore::new();
    let feed = t.feed("a");
    for n in 0..12 {
        let mut new = story(feed, &format!("Story {n}"), "text");
        let mut tags = vec!["Everywhere".to_owned()];
        if n == 0 {
            tags.push("Volcano".to_owned());
        }
        new.tags = clean_tags(tags);
        t.created(new);
    }
    assert_eq!(t.found("volcano").len(), 1);
    assert!(!t.finds("everywhere"));
}

#[test]
fn a_done_article_is_found_and_one_of_a_removed_feed_only_when_saved() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let done = t.created(story(feed, "one", "apple"));
    let saved = t.created(story(feed, "two", "banana"));
    t.store.set_done(done, true).unwrap();
    t.store.set_saved(saved, true).unwrap();
    assert_eq!(t.found("apple"), [done]);
    t.store.remove_feed(feed).unwrap();
    assert!(!t.finds("apple"));
    let page = search(&t.store, "banana");
    assert_eq!(page.items[0].id, saved);
    assert!(page.items[0].saved);
    t.store.restore_feed(feed).unwrap();
    assert_eq!(t.found("apple"), [done]);
}

// What changes.

#[test]
fn an_edited_article_is_found_by_its_new_text_only() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let id = t.created(story(feed, "Title", "the first words"));
    assert_eq!(t.found("first"), [id]);
    t.store
        .save_item(story(feed, "Title", "the second words"))
        .unwrap();
    assert_eq!(t.found("second"), [id]);
    assert!(!t.finds("first"));
    // Nor does the index keep it, which would only make searches slower.
    let count = "SELECT count(*) FROM search_index WHERE search_index MATCH '\"fir\"'";
    assert_eq!(t.count(count), 0);
}

#[test]
fn an_article_is_found_by_the_text_of_its_page() {
    let t = TestStore::new();
    let mut new = story(t.feed("a"), "Title", "short");
    new.is_excerpt = true;
    let id = t.created(new);
    let version = t.store.article(id).unwrap().unwrap().feed_version;
    let mut loaded = page(version);
    loaded.blocks = paragraph("the whole article with a zebra".into());
    loaded.text = plain_text(&loaded.blocks);
    loaded.tags = clean_tags(["Savanna".to_owned()]);
    assert!(!t.finds("zebra"));
    t.store.save_page(id, loaded).unwrap();
    assert_eq!(t.found("zebra"), [id]);
    assert_eq!(t.found("savanna"), [id]);
    // Nobody sees the text of the feed any more.
    assert!(!t.finds("short"));
}

#[test]
fn the_metadata_of_a_page_is_searched() {
    let t = TestStore::new();
    let id = t.created(story(t.feed("a"), "Title", "text"));
    let version = t.store.article(id).unwrap().unwrap().feed_version;
    let mut loaded = page(version);
    loaded.final_url = common::url("https://a.example/page");
    loaded.metadata = Metadata {
        authors: sourced(vec!["Zoe".into()], Origin::JsonLd),
        ..Metadata::default()
    };
    t.store.save_page(id, loaded).unwrap();
    assert_eq!(t.found("zoe"), [id]);
}

#[test]
fn older_articles_are_found_by_the_new_name_of_their_feed() {
    let t = TestStore::new();
    let feed = t.feed("Original");
    let id = t.created(story(feed, "Title", "text"));
    t.created(story(t.feed("b"), "Title", "text"));
    let only = |name: &str, others: &[&str]| {
        assert_eq!(t.found(name), [id], "{name}");
        for other in others {
            assert!(!t.finds(other), "{other}");
        }
    };
    only("original", &[]);
    t.store.set_feed_name(feed, Some("Renamed")).unwrap();
    only("renamed", &["original"]);
    t.store.set_feed_name(feed, None).unwrap();
    only("original", &["renamed"]);
    let link = t.store.feed(feed).unwrap().unwrap().url;
    // Or it is still compared without the index, because of the names before.
    while catches_up(&t, &t.store) {}
    t.store.add_feed(&link, "Another", None).unwrap();
    only("another", &["original"]);

    let late = common::url("https://late.example/feed");
    let late = t.store.add_feed(&late, "", None).unwrap();
    let id = t.created(story(late, "Title", "text"));
    assert_eq!(t.found("late.example"), [id]);
    t.store.fill_feed(late, "Finally", None).unwrap();
    assert_eq!(t.found("finally"), [id]);
    assert!(!t.finds("late.example"));
}

/// Indexing them all takes seconds for a large feed, and the reader would wait.
#[test]
fn a_rename_leaves_the_index_to_small_steps_and_everything_is_found_meanwhile() {
    let t = TestStore::new();
    let feed = t.feed("original");
    for n in 0..25 {
        t.created(dated(story(feed, &format!("Story {n}"), "common"), n));
    }
    assert_eq!(t.outdated(), 0);
    let all_are_found = || {
        assert_eq!(t.found("common").len(), 25);
        assert_eq!(t.found("renamed common").len(), 25);
        assert!(!t.finds("original"));
    };
    t.store.set_feed_name(feed, Some("Renamed")).unwrap();
    assert_eq!(t.outdated(), 25);
    all_are_found();
    while catches_up(&t, &t.store) {
        all_are_found();
    }
    all_are_found();
    // An edit indexes the article at once.
    t.store.set_feed_name(feed, None).unwrap();
    let edited = dated(story(feed, "Story 3", "other words"), 3);
    t.store.save_item(edited).unwrap();
    assert_eq!(t.outdated(), 24);
}

/// It would make searches slower for nothing.
#[test]
fn a_feed_that_keeps_its_name_is_not_indexed_again() {
    let t = TestStore::new();
    let feed = t.feed("a");
    t.created(story(feed, "Title", "text"));
    // Shows whether anything writes to the index.
    t.sql().execute_batch("DELETE FROM search_index").unwrap();
    t.feed("a");
    t.store.set_feed_name(feed, None).unwrap();
    t.store.set_feed_name(feed, Some("a")).unwrap();
    assert!(!t.finds("text"));
    t.store.set_feed_name(feed, Some("b")).unwrap();
    assert!(t.finds("text"));
}

// Pages.

/// Articles with the word "common", each newer than the one before.
fn many(t: &TestStore, feed: Uuid, count: usize) -> Vec<Uuid> {
    let first = t.created(dated(story(feed, "Story-0", "common"), 0));
    let all = t.repeat(first, "Story", 0..count);
    while t.store.catch_up(1_000).unwrap() {}
    all
}

#[test]
fn pages_give_each_article_once_while_new_ones_arrive() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let save = |n: i64| t.created(dated(story(feed, &format!("Story {n}"), "common"), n));
    let mut all = many(&t, feed, 250);
    all.reverse();
    let query = Query::parse("common").unwrap();
    let mut found = vec![];
    let mut cursor = None;
    for n in 0..3 {
        let page = t.store.search(&query, cursor).unwrap();
        assert_eq!(page.items.len(), [100, 100, 50][n]);
        found.extend(page.items.iter().map(|item| item.id));
        cursor = page.next;
        save(1000 + n as i64);
    }
    assert_eq!(cursor, None);
    assert_eq!(found, all);
}

#[test]
fn exactly_one_page_has_no_next_one() {
    let t = TestStore::new();
    let feed = t.feed("a");
    many(&t, feed, 100);
    t.created(dated(story(feed, "Another", "rare"), -1));
    let page = search(&t.store, "common");
    assert_eq!((page.items.len(), page.next), (100, None));
}

// Hostile input.

#[test]
fn any_query_is_plain_text() {
    for query in [
        "a\" OR \"b",
        "text:x",
        "NEAR(a b)",
        "*",
        "-x",
        "'; DROP TABLE item; --",
        "x\" AND \"y\"\"",
        "{text}: ^a + b",
        "a\\b%_",
    ] {
        let t = TestStore::new();
        let feed = t.feed("feed");
        let id = t.created(story(feed, "title", &format!("before {query} after")));
        t.created(story(feed, "other", "nothing of it"));
        assert_eq!(t.found(query), [id], "{query}");
    }
}

#[test]
fn a_query_without_words_is_none() {
    for text in ["", "  \n", "\"", "\"\"", "\" \"", "\0", "\u{301}"] {
        assert_eq!(Query::parse(text), None, "{text:?}");
    }
    assert!(is_match("mo\0del", "mo del"));
}

#[test]
fn a_query_is_cut() {
    let long = "a".repeat(1_000_000);
    assert_eq!(Query::parse(&long), Query::parse(&long[..200]));
    assert_ne!(Query::parse(&long), Query::parse(&long[..199]));
    let terms = |count: usize| {
        let terms: Vec<_> = (0..count).map(|n| format!("t{n}")).collect();
        terms.join(" ")
    };
    assert_eq!(Query::parse(&terms(10_000)), Query::parse(&terms(10)));
    assert_ne!(Query::parse(&terms(10)), Query::parse(&terms(9)));

    // As many different trigrams as there can be.
    let mixed: String = ('一'..).take(200).collect();
    assert!(is_match(&mixed, &mixed));
    assert!(is_match(&long[..250], &long[..200]));
    assert!(!is_match(&mixed, &mixed[3..]));
}

#[test]
#[cfg_attr(debug_assertions, ignore = "measures a release build")]
fn a_huge_article_is_indexed_fast() {
    for piece in ["a", "é", "\u{301}", "\u{3099}", "a é", "“"] {
        let t = TestStore::new();
        let text = piece.repeat(5_000_000 / piece.len());
        t.created(story(t.feed("a"), "title", &text));
        t.sql().execute_batch(NOT_INDEXED).unwrap();
        let start = Instant::now();
        assert!(!t.store.catch_up(1).unwrap());
        println!("{piece}: {:?}", start.elapsed());
        // Usually less than one. What it must never do is grow with the square, which is minutes.
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    }
}

// Groups.

const STORY: &str = "https://news.example/story";

/// What the feed of `site` says about the page at `link`.
fn entry(feed: Uuid, site: &str, link: &str, title: &str, text: &str) -> NewItem {
    let mut new = story(feed, title, text);
    new.link = Some(common::url(link));
    new.origin = Some(common::url(&format!("https://{site}/")));
    new
}

/// A newspaper, and somebody who links to its story, in the order of `is_talk_first`.
struct Group {
    t: TestStore,
    news: Uuid,
    talk: Uuid,
    /// Their articles.
    genuine: Uuid,
    linking: Uuid,
    lead: Uuid,
}

fn group(is_talk_first: bool) -> Group {
    let t = TestStore::new();
    let (news, talk) = (t.feed("news"), t.feed("talk"));
    let mut genuine = entry(news, "news.example", STORY, "Morning", "a giraffe walks");
    genuine.tags = clean_tags(["Savanna".to_owned()]);
    let linking = entry(talk, "talk.example", STORY, "Seen today", "a zebra speaks");
    let [genuine, linking] = if is_talk_first {
        let linking = t.created(linking);
        [t.created(genuine), linking]
    } else {
        [t.created(genuine), t.created(linking)]
    };
    Group {
        t,
        news,
        talk,
        genuine,
        linking,
        lead: if is_talk_first { linking } else { genuine },
    }
}

/// What is found with the index, which must be the same without it. Each article that lists show has
/// one place in it, and no other article has one.
fn found_both_ways(t: &TestStore, text: &str) -> Vec<Uuid> {
    let with = t.found(text);
    let sql = t.sql();
    sql.execute_batch(
        "CREATE TEMP TABLE before AS SELECT id FROM search_row WHERE outdated;
         UPDATE search_row SET outdated = 1;",
    )
    .unwrap();
    let without = t.found(text);
    sql.execute_batch(
        "UPDATE search_row SET outdated = id IN (SELECT id FROM temp.before);
         DROP TABLE temp.before;",
    )
    .unwrap();
    assert_eq!(with, without, "{text}");
    let strays = "SELECT count(*) FROM article LEFT JOIN search_row ON article_id = article.id
        WHERE (lead_id IS NULL) <> (search_row.id IS NOT NULL)";
    assert_eq!(t.count(strays), 0);
    with
}

#[test]
fn a_story_is_found_once_by_the_words_of_each_of_its_feeds() {
    for is_talk_first in [false, true] {
        let Group {
            t,
            lead,
            linking,
            genuine,
            ..
        } = group(is_talk_first);
        for text in [
            "giraffe",
            "zebra",
            "giraffe zebra",
            "morning",
            "seen",
            "news",
            "talk",
            "savanna",
            "morning talk",
            "a",
        ] {
            assert_eq!(found_both_ways(&t, text), [lead], "{text} {is_talk_first}");
        }
        assert!(!t.finds("\"walks a zebra\""));

        // The card is that of the story, with what the user did to any of them.
        t.store.mark_read(linking).unwrap();
        t.store.set_saved(genuine, true).unwrap();
        t.store.set_done(linking, true).unwrap();
        let card = search(&t.store, "zebra").items.remove(0);
        assert_eq!(card.title.as_deref(), Some("Morning"));
        assert_eq!(card.feeds.len(), 2);
        assert!(card.read && card.saved && card.done);
    }
}

#[test]
fn a_story_is_found_by_the_page_of_any_of_its_feeds() {
    for is_talk_first in [false, true] {
        let t = TestStore::new();
        let news = ("news", "news.example", "a giraffe walks");
        let talk = ("talk", "talk.example", "a zebra speaks");
        let [first, second] = if is_talk_first {
            [talk, news]
        } else {
            [news, talk]
        };
        let new = |(feed, site, text)| entry(t.feed(feed), site, STORY, feed, text);
        let lead = t.created(new(first));
        t.load_tagged(lead, STORY, "the page has an elephant", "Page");
        t.created(new(second));
        let (hidden, other) = if is_talk_first {
            ("zebra", "giraffe")
        } else {
            ("giraffe", "zebra")
        };
        for text in ["elephant", other] {
            assert_eq!(found_both_ways(&t, text), [lead], "{text} {is_talk_first}");
        }
        // Its page is there in place of it, also when it stands alone.
        assert!(found_both_ways(&t, hidden).is_empty(), "{is_talk_first}");
    }
}

/// Alone and in a story, the page of another site hides what the feed says, however long that is. The
/// newspaper's own text is found beside the page, though the story does not show it.
#[test]
fn a_story_is_found_by_a_page_that_only_the_story_shows() {
    let t = TestStore::new();
    let long = "a zebra talks. ".repeat(50);
    let mut talk = entry(t.feed("talk"), "talk.example", STORY, "Seen", &long);
    talk.metadata.authors = sourced(vec!["Pelican".into()], Origin::Feed);
    talk.tags = clean_tags(["Walrus".to_owned()]);
    let lead = t.created(talk);
    let of_talk = ["zebra", "pelican", "walrus", "seen"];
    for text in of_talk {
        assert_eq!(found_both_ways(&t, text), [lead], "{text}");
    }
    t.load_tagged(lead, STORY, "the page has an elephant", "Page");
    let check = |found: &[&str]| {
        for text in found {
            assert_eq!(found_both_ways(&t, text), [lead], "{text}");
        }
        for text in of_talk {
            assert!(found_both_ways(&t, text).is_empty(), "{text}");
        }
    };
    check(&["elephant", "page"]);
    let mut news = entry(
        t.feed("news"),
        "news.example",
        STORY,
        "Morning",
        "a giraffe",
    );
    news.is_excerpt = true;
    t.created(news);
    let shown = t.store.article(lead).unwrap().unwrap();
    assert!(format!("{:?}", shown.blocks).contains("elephant"));
    check(&["elephant", "page", "giraffe", "morning"]);
}

#[test]
fn an_edit_of_any_feed_is_found_by_its_new_words_only() {
    for is_talk_first in [false, true] {
        let Group {
            t,
            lead,
            news,
            talk,
            ..
        } = group(is_talk_first);
        for (feed, site, title, old) in [
            (news, "news.example", "Morning", "giraffe"),
            (talk, "talk.example", "Seen today", "zebra"),
        ] {
            let edited = entry(feed, site, STORY, title, &format!("a badger, says {title}"));
            t.store.save_item(edited).unwrap();
            assert_eq!(
                found_both_ways(&t, &format!("\"badger, says {title}\"")),
                [lead]
            );
            assert!(found_both_ways(&t, old).is_empty(), "{old}");
        }
    }
}

#[test]
fn an_article_that_leaves_a_story_is_found_by_itself() {
    for is_talk_first in [false, true] {
        for news_leaves in [false, true] {
            let Group {
                t,
                news,
                talk,
                genuine,
                linking,
                ..
            } = group(is_talk_first);
            let other = "https://other.example/story";
            let left = if news_leaves {
                entry(news, "news.example", other, "Morning", "a giraffe walks")
            } else {
                entry(talk, "talk.example", other, "Seen today", "a zebra speaks")
            };
            t.store.save_item(left).unwrap();
            for (text, id) in [
                ("giraffe", genuine),
                ("morning", genuine),
                ("news", genuine),
                ("zebra", linking),
                ("seen", linking),
                ("talk", linking),
            ] {
                assert_eq!(found_both_ways(&t, text), [id], "{text}");
            }
            assert!(found_both_ways(&t, "giraffe zebra").is_empty());
        }
    }
}

#[test]
fn a_new_name_of_any_feed_finds_the_story() {
    for is_talk_first in [false, true] {
        let Group {
            t,
            lead,
            talk,
            news,
            ..
        } = group(is_talk_first);
        t.store.set_feed_name(talk, Some("Gossip")).unwrap();
        t.store.set_feed_name(news, Some("Gazette")).unwrap();
        for _ in 0..2 {
            assert_eq!(t.found("gossip gazette"), [lead]);
            while catches_up(&t, &t.store) {}
        }
        assert!(found_both_ways(&t, "\"talk\"").is_empty());
    }
}

/// The feed that comes back is not the one that stands for the story.
#[test]
fn an_import_finds_a_story_by_the_new_name_and_moves_change_nothing() {
    for is_talk_first in [true, false] {
        let Group {
            t,
            news,
            talk,
            lead,
            ..
        } = group(is_talk_first);
        while catches_up(&t, &t.store) {}
        let link = t.store.feed(talk).unwrap().unwrap().url;
        let outline = |name: &str| {
            [Outline::Feed(NewFeed {
                name: Some(name.to_owned()),
                url: link.clone(),
                site: None,
            })]
        };
        // It is followed, so it keeps its name.
        t.store.add_outlines(&outline("lighthouse")).unwrap();
        assert_eq!(t.outdated(), 0);
        t.store.remove_feed(talk).unwrap();
        t.store.add_outlines(&outline("lighthouse")).unwrap();
        assert_eq!(t.outdated(), 1);
        for _ in 0..2 {
            assert_eq!(found_both_ways(&t, "lighthouse giraffe"), [lead]);
            assert!(!t.finds("talk giraffe"));
            while catches_up(&t, &t.store) {}
        }

        // Nothing is found by the name of a folder, so none of this is work for the index.
        let folder = t.store.create_folder(None, "windmill").unwrap();
        for feed in [news, talk] {
            t.store.move_node(feed, Some(folder), None).unwrap();
        }
        t.store.rename_folder(folder, "waterwheel").unwrap();
        let removed = t.store.remove_folder(folder).unwrap();
        t.store.restore_folder(&removed).unwrap();
        assert_eq!(t.outdated(), 0);
        assert_eq!(found_both_ways(&t, "lighthouse giraffe"), [lead]);
        assert!(!t.finds("windmill") && !t.finds("waterwheel"));
    }
}

#[test]
fn a_story_is_found_while_one_of_its_feeds_is_followed_or_it_is_saved() {
    for is_talk_first in [false, true] {
        let Group {
            t,
            lead,
            talk,
            news,
            linking,
            ..
        } = group(is_talk_first);
        for (first, second) in [(news, talk), (talk, news)] {
            t.store.remove_feed(first).unwrap();
            for text in ["giraffe", "zebra"] {
                assert_eq!(found_both_ways(&t, text), [lead], "{text}");
            }
            t.store.remove_feed(second).unwrap();
            assert!(found_both_ways(&t, "zebra").is_empty());
            t.store.set_saved(linking, true).unwrap();
            assert_eq!(found_both_ways(&t, "giraffe"), [lead]);
            t.store.set_saved(linking, false).unwrap();
            t.store.restore_feed(first).unwrap();
            t.store.restore_feed(second).unwrap();
        }
    }
}

#[test]
fn after_a_merge_of_two_addresses_each_story_is_found_once() {
    let t = TestStore::new();
    let [old, new] = ["http", "https"].map(|scheme| {
        let link = common::url(&format!("{scheme}://news.example/feed"));
        t.store.add_feed(&link, scheme, None).unwrap()
    });
    let talk = t.feed("talk");
    let link = |name: &str| format!("https://news.example/{name}");
    let own = |feed, name: &str, text: &str| entry(feed, "news.example", &link(name), name, text);
    // In both, and with a third feed; only in the one that goes, and joining that of a third.
    let both = t.created(own(old, "both", "an apple"));
    t.created(own(new, "both", "an apple"));
    t.created(entry(
        talk,
        "talk.example",
        &link("both"),
        "One",
        "a cherry",
    ));
    let moved = t.created(own(old, "moved", "a banana"));
    t.created(entry(talk, "talk.example", &link("moved"), "Two", "a plum"));
    t.store.set_saved(moved, true).unwrap();
    let settled = t
        .store
        .settle_address(old, &common::url("https://news.example/feed"));
    assert_eq!(settled.unwrap(), new);
    for _ in 0..2 {
        for (text, id) in [
            ("apple", both),
            ("cherry", both),
            ("banana", moved),
            ("plum", moved),
        ] {
            assert_eq!(found_both_ways(&t, text), [id], "{text}");
        }
        assert_eq!(found_both_ways(&t, "https").len(), 2);
        assert!(search(&t.store, "plum").items[0].saved);
        while catches_up(&t, &t.store) {}
    }
}

/// The address that goes has two entries for one page, so neither is in its story until one moves.
#[test]
fn a_story_that_begins_with_a_merge_of_addresses_is_found_once() {
    let t = TestStore::new();
    let [old, new] = ["http", "https"].map(|scheme| {
        let link = common::url(&format!("{scheme}://news.example/feed"));
        t.store.add_feed(&link, scheme, None).unwrap()
    });
    t.created(entry(old, "news.example", STORY, "one", "an apple"));
    let moved = t.created(entry(old, "news.example", STORY, "two", "a banana"));
    let talk = t.created(entry(
        t.feed("talk"),
        "talk.example",
        STORY,
        "Seen",
        "a plum",
    ));
    let other = "https://news.example/one";
    t.created(entry(new, "news.example", other, "one", "an apple"));
    assert_eq!(found_both_ways(&t, "plum"), [talk]);
    let answered = common::url("https://news.example/feed");
    t.store.settle_address(old, &answered).unwrap();
    for _ in 0..2 {
        assert_eq!(found_both_ways(&t, "plum banana"), [moved]);
        while catches_up(&t, &t.store) {}
    }
}

/// The app was closed after an edit was saved, and before the entry came into its group.
#[test]
fn a_story_that_is_put_together_after_a_crash_is_found_once() {
    let t = TestStore::new();
    let genuine = t.created(entry(
        t.feed("news"),
        "news.example",
        STORY,
        "Morning",
        "a giraffe",
    ));
    let other = "https://other.example/story";
    let linking = t.created(entry(
        t.feed("talk"),
        "talk.example",
        other,
        "Seen",
        "a zebra",
    ));
    let edit = "UPDATE item SET link = ?2 WHERE article_id = ?1";
    let sql = t.sql();
    sql.execute(edit, (linking.as_bytes(), STORY)).unwrap();
    let wait = "UPDATE article SET page_key = NULL WHERE id = ?1";
    sql.execute(wait, [linking.as_bytes()]).unwrap();
    while catches_up(&t, &t.store) {}
    assert_eq!(found_both_ways(&t, "giraffe zebra"), [genuine]);
}

/// The app waits for the store meanwhile, and a second feed of a site can bring hundreds of them.
#[test]
fn saving_leaves_the_stories_that_come_together_to_small_steps() {
    let t = TestStore::new();
    let (news, talk) = (t.feed("news"), t.feed("talk"));
    let all = |feed, site: &str, word: &str| {
        let new = |n| {
            let link = format!("https://news.example/{n}");
            entry(feed, site, &link, &format!("{word} {n}"), word)
        };
        (0..30).map(new).collect::<Vec<_>>()
    };
    t.store
        .save_items(all(news, "news.example", "giraffe"), None)
        .unwrap();
    t.store
        .save_items(all(talk, "talk.example", "zebra"), None)
        .unwrap();
    assert_eq!(t.outdated(), 30);
    assert_eq!(found_both_ways(&t, "giraffe zebra").len(), 30);
    while catches_up(&t, &t.store) {}
    assert_eq!(t.outdated(), 0);
    assert_eq!(found_both_ways(&t, "giraffe zebra").len(), 30);
}

/// Its article would not show that page by itself either.
#[test]
fn a_story_is_not_found_by_a_page_that_an_edit_replaced() {
    for is_talk_first in [false, true] {
        for in_group in [false, true] {
            for title in ["Morning", "Another story"] {
                let t = TestStore::new();
                let (news, talk) = (t.feed("news"), t.feed("talk"));
                let linking = || entry(talk, "talk.example", STORY, "Seen", "a zebra");
                if in_group && is_talk_first {
                    t.created(linking());
                }
                let new = |title, text| entry(news, "news.example", STORY, title, text);
                let id = t.created(new("Morning", "a giraffe"));
                t.load_tagged(id, STORY, "the page has an elephant", "Page");
                if in_group && !is_talk_first {
                    t.created(linking());
                }
                assert_eq!(found_both_ways(&t, "elephant").len(), 1);
                let mut edited = new(title, "a badger");
                edited.item_key = "Morning".into();
                t.store.save_item(edited).unwrap();
                let case = format!("{is_talk_first} {in_group} {title}");
                assert_eq!(found_both_ways(&t, "badger").len(), 1, "{case}");
                assert!(found_both_ways(&t, "elephant").is_empty(), "{case}");
            }
        }
    }
}

/// The newspaper's article shows its longer page alone. Another feed of the story wants full pages, for
/// which the full text of a feed counts more, so the story shows that.
#[test]
fn a_story_for_a_feed_that_wants_full_pages_is_found_by_both_texts() {
    let t = TestStore::new();
    let news = entry(
        t.feed("news"),
        "news.example",
        STORY,
        "Morning",
        "a giraffe",
    );
    let lead = t.created(news);
    t.load_tagged(
        lead,
        STORY,
        "the page is longer and has an elephant",
        "Page",
    );
    let talk = t.feed("talk");
    t.created(entry(talk, "talk.example", STORY, "Seen", "a zebra"));
    assert!(found_both_ways(&t, "giraffe").is_empty());
    t.store.set_feed_full_page(talk, true).unwrap();
    let shown = t.store.article(lead).unwrap().unwrap();
    assert!(format!("{:?}", shown.blocks).contains("giraffe"));
    // By that, and still by what the article would show alone.
    for text in ["giraffe", "elephant"] {
        assert_eq!(found_both_ways(&t, text), [lead], "{text}");
    }
}

/// No page may come for what Medium wrote, so the story shows that, and not who saw it first.
#[test]
fn a_story_is_found_by_what_a_service_wrote_for_it() {
    let t = TestStore::new();
    let (talk, blog) = (t.feed("talk"), t.feed("blog"));
    t.store.set_no_pages(blog, true).unwrap();
    let tagged = |feed, site, title, text, tag: &str| {
        let mut new = entry(feed, site, "https://blog.example/one", title, text);
        new.tags = clean_tags([tag.to_owned()]);
        new
    };
    let lead = t.created(tagged(talk, "talk.example", "Seen", "a zebra", "Gossip"));
    t.created(tagged(
        blog,
        "medium.com",
        "Morning",
        "a giraffe",
        "Savanna",
    ));
    let shown = t.store.article(lead).unwrap().unwrap();
    assert_eq!(plain_text(&shown.blocks), "a giraffe");
    for text in ["giraffe", "morning", "savanna", "zebra", "seen"] {
        assert_eq!(found_both_ways(&t, text), [lead], "{text}");
    }
    assert!(found_both_ways(&t, "gossip").is_empty());
}

/// The count of words of an entry in Japanese changed with an update of the app, which then takes the
/// entry for whole. Its page stays, and so does what finds it.
#[test]
fn a_new_count_of_words_changes_nothing_that_is_found() {
    for in_group in [false, true] {
        let t = TestStore::new();
        let news = t.feed("news");
        let new = |words, is_excerpt| {
            let mut new = entry(news, "news.example", STORY, "朝刊", "灯台の光");
            new.metadata.word_count = words;
            new.is_excerpt = is_excerpt;
            new
        };
        let id = t.created(new(1, true));
        t.load_tagged(id, STORY, "灯台の光が港に戻る", "漁師");
        if in_group {
            let talk = t.feed("talk");
            t.created(entry(talk, "talk.example", STORY, "Seen", "a zebra"));
        }
        for is_changed in [false, true] {
            if is_changed {
                t.store.save_item(new(2, false)).unwrap();
            }
            for text in ["灯台", "港に戻る", "漁師", "朝刊"] {
                let case = format!("{text} {in_group} {is_changed}");
                assert_eq!(found_both_ways(&t, text), [id], "{case}");
            }
        }
    }
}

/// Damage to the row of one feed or article, or to what names it.
#[test]
fn a_damaged_id_stops_neither_the_search_nor_the_index_nor_a_rename() {
    for damage in [
        "UPDATE feed SET id = x'00' WHERE id = ?1",
        "UPDATE item SET feed_id = x'00' WHERE feed_id = ?1",
        "UPDATE item SET article_id = zeroblob(16) WHERE feed_id = ?1",
        "UPDATE item SET article_id = x'00' WHERE feed_id = ?1",
        "UPDATE article SET shown_id = x'00' WHERE lead_id IS NULL AND title <> 'Whole' AND ?1 <> ''",
        "UPDATE article SET lead_id = x'00' WHERE lead_id IS NOT NULL AND ?1 <> ''",
        "UPDATE article SET lead_id = zeroblob(16) WHERE lead_id IS NOT NULL AND ?1 <> ''",
        "UPDATE article SET lead_id = x'00' WHERE lead_id IS NULL AND title <> 'Whole' AND ?1 <> ''",
        "UPDATE article SET lead_id = zeroblob(16) WHERE lead_id IS NULL AND title <> 'Whole' AND ?1 <> ''",
    ] {
        let Group { t, news, talk, .. } = group(false);
        let whole = t.created(entry(
            news,
            "news.example",
            "https://news.example/2",
            "Whole",
            "a giraffe",
        ));
        while catches_up(&t, &t.store) {}
        let sql = t.sql();
        sql.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        assert!(
            sql.execute(damage, [talk.as_bytes()]).unwrap() > 0,
            "{damage}"
        );
        let is_whole = || {
            let page = t.store.search(&Query::parse("giraffe").unwrap(), None);
            let page = page.unwrap_or_else(|error| panic!("{damage}: {error:?}"));
            assert!(page.items.iter().any(|item| item.id == whole), "{damage}");
        };
        is_whole();
        for feed in [talk, news] {
            let renamed = t.store.set_feed_name(feed, Some("Renamed"));
            let is_gone = damage.starts_with("UPDATE feed") && feed == talk;
            assert_eq!(renamed.is_ok(), !is_gone, "{damage}: {renamed:?}");
        }
        t.sql().execute_batch(NOT_INDEXED).unwrap();
        is_whole();
        for calls in 0.. {
            assert!(calls < 20, "{damage}: it ends");
            let is_left = t.store.catch_up(10);
            if !is_left.unwrap_or_else(|error| panic!("{damage}: {error:?}")) {
                break;
            }
        }
        assert_eq!(t.outdated(), 0, "{damage}");
        is_whole();
        let edited = entry(
            news,
            "news.example",
            "https://news.example/2",
            "Whole",
            "a badger",
        );
        t.store.save_item(edited).unwrap();
        assert_eq!(t.found("badger"), [whole], "{damage}");
    }
}

/// From before groups and from before search.
#[test]
fn the_stories_of_an_old_library_are_found_all_the_time() {
    let Group {
        t,
        lead,
        linking,
        genuine,
        ..
    } = group(false);
    t.sql().execute_batch(common::BACK_TO_VERSION_8).unwrap();
    let store = t.reopened();
    assert_eq!(found(&store, "giraffe"), [genuine]);
    assert_eq!(found(&store, "zebra"), [linking]);
    while catches_up(&t, &store) {}
    drop(store);
    assert_eq!(found_both_ways(&t, "giraffe zebra"), [lead]);

    // With groups already, and without search.
    t.sql().execute_batch(common::BACK_TO_VERSION_10).unwrap();
    t.sql()
        .execute_batch("DROP TABLE search_index; DROP TABLE search_row; PRAGMA user_version = 9;")
        .unwrap();
    drop(t.reopened());
    assert_eq!(t.outdated(), 1);
    assert_eq!(found_both_ways(&t, "giraffe zebra"), [lead]);
}

#[test]
fn the_index_follows_whatever_changes_with_groups() {
    const WORDS: [&str; 8] = ["ape", "bee", "cat", "dog", "elk", "fox", "gnu", "hen"];
    let sites = ["news", "talk", "blog", "wire", "medium"];
    for seed in 1..=3 {
        let mut numbers = Random(seed * 7919);
        let mut random = |count: u64| (numbers.next() % count) as usize;
        let t = TestStore::new();
        let feeds = sites.map(|name| t.feed(name));
        for step in 0..60 {
            let of = random(5);
            let feed = feeds[of];
            let site = match sites[of] {
                "medium" => "medium.com".to_owned(),
                name => format!("{name}.example"),
            };
            let link = format!("https://{}.example/{}", sites[random(2)], random(3));
            let word = WORDS[random(8)];
            match random(12) {
                0..=5 => {
                    let title = format!("Entry {}", random(4));
                    let mut new = entry(feed, &site, &link, &title, &format!("one {word}"));
                    new.is_excerpt = random(2) == 0;
                    new.metadata.word_count = random(2) as u32 + 2;
                    new.tags = clean_tags([format!("tag {}", WORDS[random(8)])]);
                    t.store.save_item(new).unwrap();
                }
                6 => {
                    // Not when it was removed.
                    let _ = t.store.set_feed_name(feed, Some(&format!("name {word}")));
                }
                7 if random(2) == 0 => drop(t.store.remove_feed(feed)),
                7 => drop(t.store.restore_feed(feed)),
                8 => drop(t.store.set_feed_full_page(feed, random(2) == 0)),
                9 => t.store.set_no_pages(feed, random(2) == 0).unwrap(),
                _ => {
                    let cards = t.store.latest(100).unwrap();
                    if cards.is_empty() {
                        continue;
                    }
                    let id = cards[random(cards.len() as u64)].id;
                    t.load_tagged(id, &link, &format!("page {word}"), WORDS[random(8)]);
                }
            }
            if step % 4 == 3 {
                t.store.catch_up(3).unwrap();
            }
            let followed = t.store.feeds().unwrap();
            let is_followed = |id: &Uuid| followed.iter().any(|feed| feed.id == *id);
            let cards = t.store.latest(100).unwrap();
            for word in WORDS {
                let found = found_both_ways(&t, word);
                // Whatever a story shows finds it.
                for card in &cards {
                    let shown = t.store.article(card.id).unwrap().unwrap();
                    if plain_text(&shown.blocks).contains(word)
                        && card.feeds.iter().any(is_followed)
                    {
                        assert!(found.contains(&card.id), "{word} {seed} {step}");
                    }
                }
            }
        }
    }
}

// Libraries from before.

#[test]
fn an_old_library_is_searched_at_once_and_indexed_in_steps() {
    let t = TestStore::new();
    let feed = t.feed("a");
    // Not saved in the order of their dates.
    let mut ids: Vec<_> = (0..25)
        .map(|n| {
            let minutes = n * 7 % 25;
            let new = dated(story(feed, &format!("Story {n}"), "common"), minutes);
            (minutes, t.created(new))
        })
        .collect();
    ids.sort();
    let newest: Vec<_> = ids.iter().rev().map(|(_, id)| *id).collect();
    t.sql().execute_batch(common::BACK_TO_VERSION_4).unwrap();

    let store = t.reopened();
    assert_eq!(t.outdated(), 25);
    assert_eq!(found(&store, "common"), newest);
    while t.outdated() == 25 {
        assert!(catches_up(&t, &store));
    }
    assert_eq!(found(&store, "common"), newest);
    // The newest come first.
    let dates = |state: &str| -> (String, String) {
        let sql = format!(
            "SELECT min(sort_date), max(sort_date)
             FROM article JOIN search_row ON article_id = article.id WHERE {state}"
        );
        let row = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?));
        t.sql().query_row(&sql, [], row).unwrap()
    };
    assert!(dates("NOT outdated").0 > dates("outdated").1);

    store.set_feed_name(feed, Some("Renamed")).unwrap();
    drop(store);
    // As after quitting halfway.
    let store = t.reopened();
    assert_eq!(found(&store, "renamed"), newest);
    while catches_up(&t, &store) {}
    assert_eq!(found(&store, "common"), newest);
    assert_eq!(found(&store, "renamed"), newest);
    assert!(!catches_up(&t, &store));
}

#[test]
fn a_damaged_article_stops_neither_the_search_nor_the_index() {
    for damage in [
        "UPDATE article_content SET blocks = 'x' WHERE article_id = ?1",
        "UPDATE article_content SET metadata = 'x' WHERE article_id = ?1",
        "UPDATE article_content SET text = CAST(x'ff' AS TEXT) WHERE article_id = ?1",
        "UPDATE article SET title = CAST(x'ff' AS TEXT) WHERE id = ?1",
        "UPDATE article SET sort_date = 'x' WHERE id = ?1",
        "UPDATE item SET link = 'x' WHERE article_id = ?1",
        "DELETE FROM article_content WHERE article_id = ?1",
        "UPDATE search_row SET article_id = x'00' WHERE article_id = ?1",
        "INSERT INTO article_tag (article_id, source, position, display, key)
         VALUES (?1, 'feed', 9, CAST(x'ff' AS TEXT), 'x')",
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        let broken = t.created(story(feed, "one", "common"));
        let whole = t.created(story(feed, "two", "common"));
        let sql = t.sql();
        sql.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        sql.execute(damage, [broken.as_bytes()]).unwrap();
        assert!(t.found("common").contains(&whole), "{damage}");
        t.sql().execute_batch(NOT_INDEXED).unwrap();
        while t.store.catch_up(10).unwrap() {}
        assert_eq!(t.outdated(), 0, "{damage}");
        assert!(t.found("common").contains(&whole), "{damage}");
        if ["link", "search_row", "article_tag"]
            .iter()
            .any(|name| damage.contains(name))
        {
            continue; // the entry is unchanged, so only an edit indexes it again
        }
        // The feed says it again, and the article is whole again.
        t.store.save_item(story(feed, "one", "common")).unwrap();
        assert_eq!(t.found("common").len(), 2, "{damage}");
    }
}

// A damaged index.

const DAMAGE: [&str; 6] = [
    "UPDATE search_index_data SET block = x'00' WHERE id > 10",
    "UPDATE search_index_data SET block = zeroblob(length(block)) WHERE id > 10",
    "UPDATE search_index_data SET block = x'ffffffffffffffff' WHERE id = 10",
    "DELETE FROM search_index_data WHERE id > 10",
    "DELETE FROM search_index_data",
    "DELETE FROM search_index_docsize",
];

/// 30 articles of one feed.
fn thirty() -> (TestStore, Uuid) {
    let t = TestStore::new();
    let feed = t.feed("a");
    let entry = |n| {
        let text = format!("common word{n}");
        dated(story(feed, &format!("Story {n}"), &text), n)
    };
    t.store
        .save_items((0..30).map(entry).collect(), None)
        .unwrap();
    (t, feed)
}

/// A copy of a library, and a store that was opened after the damage.
fn damaged(whole: &TestStore, damage: &str) -> (TestStore, Store) {
    let t = whole.copy();
    t.change(damage);
    let store = t.reopened();
    (t, store)
}

#[test]
fn a_damaged_index_stops_no_saving_and_is_made_again() {
    let (whole, feed) = thirty();
    for damage in DAMAGE {
        let (t, store) = damaged(&whole, damage);
        let edited = dated(story(feed, "Story 3", "common giraffe"), 3);
        store
            .save_item(edited)
            .unwrap_or_else(|error| panic!("{damage}: {error:?}"));
        let id = search(&store, "giraffe").items[0].id;
        store
            .save_item(dated(story(feed, "New", "common zebra"), 99))
            .unwrap_or_else(|error| panic!("{damage}: {error:?}"));
        let version = store.article(id).unwrap().unwrap().feed_version;
        let mut empty = page(version);
        empty.metadata.word_count = 0;
        store.save_page(id, empty).unwrap();
        // All are found while the index is made again, and it is emptied only once.
        assert_eq!(search(&store, "common").items.len(), 31, "{damage}");
        let left = t.outdated();
        assert!(left <= 29, "{damage}: {left}");
        while catches_up(&t, &store) {}
        assert_eq!(t.outdated(), 0);
        for (text, count) in [("common", 31), ("giraffe", 1), ("word7", 1), ("word3", 0)] {
            assert_eq!(search(&store, text).items.len(), count, "{damage}: {text}");
        }
        t.sql()
            .execute_batch("INSERT INTO search_index (search_index) VALUES ('integrity-check')")
            .unwrap();
    }
}

#[test]
fn a_damaged_index_stops_neither_a_search_nor_the_backlog() {
    let (whole, feed) = thirty();
    for damage in DAMAGE {
        let (_t, store) = damaged(&whole, damage);
        let found = search(&store, "common").items.len();
        // Without its lists of rows the index looks whole, only empty. Nothing can tell.
        assert!(found == 30 || found == 0, "{damage}: {found}");

        let (t, store) = damaged(&whole, damage);
        store.set_feed_name(feed, Some("Renamed")).unwrap();
        while store.catch_up(10).unwrap() {}
        assert_eq!(t.outdated(), 0);
        assert_eq!(search(&store, "renamed common").items.len(), 30, "{damage}");
    }
}

/// Writes nonsense over the first page of a table.
fn destroy(t: &TestStore, table: &str) {
    let sql = t.sql();
    let number = |query: &str| -> i64 { sql.query_row(query, [], |row| row.get(0)).unwrap() };
    number("PRAGMA wal_checkpoint(TRUNCATE)");
    let size = number("PRAGMA page_size");
    let page = number(&format!(
        "SELECT rootpage FROM sqlite_schema WHERE name = '{table}'"
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .open(t.folder.join("test.db"))
        .unwrap();
    let start = (page - 1) * size;
    file.seek(SeekFrom::Start(start as u64)).unwrap();
    file.write_all(&vec![0x77; size as usize]).unwrap();
}

#[test]
fn damage_elsewhere_in_the_database_is_not_hidden() {
    let t = TestStore::new();
    let feed = t.feed("a");
    t.created(story(feed, "Title", "words"));
    destroy(&t, "article_author");
    let store = t.reopened();
    let query = Query::parse("words").unwrap();
    let is_damage = |error: StoreError| match error {
        StoreError::Database(error) => {
            error.sqlite_error_code() == Some(ErrorCode::DatabaseCorrupt)
        }
        _ => false,
    };
    assert!(is_damage(store.search(&query, None).unwrap_err()));
    let edited = store.save_item(story(feed, "Title", "other words"));
    assert!(is_damage(edited.unwrap_err()));
    // The index is whole, so it stays.
    assert_eq!(t.outdated(), 0);
    t.change("UPDATE search_row SET outdated = 1");
    assert!(is_damage(store.catch_up(10).unwrap_err()));
}

/// SQLite gives the number of a deleted row to the next one, which would get its entries too.
#[test]
fn an_article_cannot_be_deleted_without_its_place_in_the_index() {
    let t = TestStore::new();
    let id = t.created(story(t.feed("a"), "Title", "words"));
    let sql = t.sql();
    sql.execute_batch("PRAGMA foreign_keys = ON; DELETE FROM recent_content; DELETE FROM item;")
        .unwrap();
    let delete = || sql.execute("DELETE FROM article WHERE id = ?1", [id.as_bytes()]);
    let error = delete().unwrap_err();
    assert_eq!(
        error.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );
    sql.execute_batch("DELETE FROM search_row").unwrap();
    assert_eq!(delete().unwrap(), 1);
}

#[test]
fn closing_leaves_one_file() {
    let t = TestStore::new();
    let folder = t.folder.join("closed");
    fs::create_dir(&folder).unwrap();
    let store = Store::open(&folder.join("test.db")).unwrap();
    let link = common::url("https://a.example/feed");
    let feed = store.add_feed(&link, "a", None).unwrap();
    store.save_item(story(feed, "Title", "words")).unwrap();
    assert_eq!(search(&store, "words").items.len(), 1);
    store.unread().unwrap();
    drop(store);
    let files = fs::read_dir(&folder).unwrap();
    let files: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
    assert_eq!(files, ["test.db"]);
}

// Speed.

/// Words of a language that does not exist, the first ones much more common, as in real ones.
struct Words {
    words: Vec<String>,
    random: Random,
}

/// Numbers that are the same in each run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 >> 8
    }
}

impl Words {
    fn new() -> Words {
        let syllables = [
            "ta", "ri", "on", "es", "que", "mo", "de", "la", "ción", "ing", "er", "sta", "pro",
            "ver", "an", "tu",
        ];
        let mut words = Words {
            words: vec![],
            random: Random(7),
        };
        let mut known = HashSet::new();
        while known.len() < 30_000 {
            let count = 1 + words.random.next() % 4;
            let word: String = (0..count)
                .map(|_| syllables[(words.random.next() % 16) as usize])
                .collect();
            if known.insert(word.clone()) {
                words.words.push(word);
            }
        }
        words
    }

    fn text(&mut self, count: usize) -> String {
        let words: Vec<_> = (0..count)
            .map(|_| {
                let part = (self.random.next() % 1_000_000) as f64 / 1_000_000.0;
                let place = (self.words.len() as f64).powf(part) as usize - 1;
                self.words[place].clone()
            })
            .collect();
        words.join(" ")
    }
}

/// Adds an article without the store, which would take minutes for all of them.
fn add_directly(conn: &Connection, feed: Uuid, n: usize, text: &str) {
    let new = dated(story(feed, &format!("Story {n}"), text), n as i64);
    let id = Uuid::now_v7();
    let date = format!("{:.9}", new.metadata.published.as_ref().unwrap().value.at);
    let run = |sql: &str, params: &[&dyn ToSql]| {
        conn.prepare_cached(sql).unwrap().execute(params).unwrap();
    };
    let id = id.as_bytes();
    run(
        "INSERT INTO article (id, first_seen, sort_date, title) VALUES (?1, ?2, ?2, ?3)",
        &[id, &date, &new.item_key],
    );
    run(
        "INSERT INTO item (feed_id, item_key, article_id, fingerprint) VALUES (?1, ?2, ?3, 0)",
        &[feed.as_bytes(), &new.item_key, id],
    );
    let metadata = serde_json::to_string(&new.metadata).unwrap();
    let blocks = serde_json::to_string(&new.blocks).unwrap();
    run(
        "INSERT INTO article_content
             (article_id, source, feed_version, metadata, block_format, blocks, text)
         VALUES (?1, 'feed', 0, ?2, 1, ?3, ?4)",
        &[id, &metadata, &blocks, &new.text],
    );
    let tags = clean_tags((0..5).map(|tag| format!("Tag {}", (n + tag * 7) % 500)));
    for (place, tag) in (0_u32..).zip(tags) {
        run(
            "INSERT INTO article_tag (article_id, source, position, display, key)
             VALUES (?1, 'feed', ?2, ?3, ?4)",
            &[id, &place, &tag.display, &tag.key],
        );
    }
}

fn time_catching_up(store: &Store, step: u32) {
    let all = Instant::now();
    let mut slowest = Duration::ZERO;
    let mut is_left = true;
    while is_left {
        let start = Instant::now();
        is_left = store.catch_up(step).unwrap();
        slowest = slowest.max(start.elapsed());
    }
    println!(
        "catching up in steps of {step}: {:?}, slowest {slowest:?}",
        all.elapsed()
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "measures a release build")]
fn a_search_is_fast_with_100_000_articles() {
    const ARTICLES: usize = 100_000;
    let t = TestStore::new();
    let feeds: Vec<_> = (0..1000).map(|n| t.feed(&format!("feed-{n}"))).collect();
    let mut words = Words::new();
    let mut conn = t.sql();
    let tx = conn.transaction().unwrap();
    for n in 0..ARTICLES {
        // The first feed has 5,000.
        let feed = if n % 20 == 0 { 0 } else { n % 1000 };
        let mut text = words.text(400);
        if n % 100 == 50 {
            text += " medium";
        }
        if n == 1234 {
            text += " unique qq";
        }
        add_directly(&tx, feeds[feed], n, &text);
    }
    // Every tenth joins the one before, which is from another feed.
    tx.execute_batch(
        "UPDATE article SET page_key = '';
         UPDATE article SET lead_id = (
             SELECT id FROM article AS lead WHERE lead.rowid = article.rowid - 1
         ) WHERE rowid % 10 = 0;",
    )
    .unwrap();
    tx.commit().unwrap();

    conn.execute_batch("DROP TABLE search_index; DROP TABLE search_row")
        .unwrap();
    let start = Instant::now();
    let migration = include_str!("../../src/store/sql/010_search.sql");
    conn.execute_batch(migration).unwrap();
    println!("010: {:?}", start.elapsed());
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    for text in ["story", "medium", "unique", "xylophone"] {
        let query = Query::parse(text).unwrap();
        let (start, mut cursor, mut pages) = (Instant::now(), None, 0);
        let found = loop {
            let page = t.store.search(&query, cursor).unwrap();
            pages += 1;
            cursor = page.next;
            if !page.items.is_empty() || cursor.is_none() {
                break page.items.len();
            }
        };
        println!(
            "{text} before the index: {found} after {:?} and {pages} pages",
            start.elapsed()
        );
    }
    time_catching_up(&t.store, 200);
    let bytes = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap() };
    println!(
        "index: {} MB for {} MB of text",
        bytes("SELECT sum(length(block)) FROM search_index_data") / 1_000_000,
        bytes("SELECT sum(octet_length(text)) FROM article_content") / 1_000_000
    );
    let common = words.words[0].clone();
    let false_friend = format!("{}{}", words.words[1], words.words[2]);
    // The limits hold on a busy computer too. What is printed tells how fast it is: 300 ms is the
    // aim, and a search that goes through everything stops after 2 seconds.
    for (what, text, limit) in [
        ("most common", common.as_str(), 1200),
        ("in every article", "story", 1200),
        ("medium", "medium", 1200),
        ("rare", "unique", 1200),
        ("a tag", "\"tag 80\"", 1200),
        ("a large feed", "feed-0", 1200),
        ("without results", "xylophone", 1200),
        ("common trigrams", &false_friend, 6000),
        ("two letters", "qq", 1200),
        ("two Japanese letters", "日本", 6000),
        ("two letters that are common", "on", 1200),
    ] {
        let times: Vec<_> = (0..3)
            .map(|_| {
                let start = Instant::now();
                let page = search(&t.store, text);
                (start.elapsed(), page.items.len(), page.next.is_some())
            })
            .collect();
        let (first, best) = (times[0], times.iter().min().unwrap());
        println!("{what} ({text}): {best:?}, the first time {:?}", first.0);
        assert!(best.0.as_millis() < limit, "{what}: {best:?}");
    }
    let start = Instant::now();
    assert!(!t.store.catch_up(200).unwrap());
    println!("nothing to catch up: {:?}", start.elapsed());
    let start = Instant::now();
    t.store.set_feed_name(feeds[0], Some("Renamed")).unwrap();
    let rename = start.elapsed();
    println!("rename with 5,000 articles: {rename:?}");
    assert!(rename.as_millis() < 500, "{rename:?}");
    for text in ["renamed", "unique", common.as_str()] {
        let start = Instant::now();
        search(&t.store, text);
        println!("{text} after the rename: {:?}", start.elapsed());
        assert!(start.elapsed().as_millis() < 1500);
    }
    time_catching_up(&t.store, 20);
    let mut times: Vec<_> = (0..1000)
        .map(|n| {
            let text = words.text(400);
            let new = story(feeds[n % 1000], &format!("New {n}"), &text);
            let start = Instant::now();
            t.created(new);
            start.elapsed()
        })
        .collect();
    times.sort();
    println!("saving: usually {:?}, slowest {:?}", times[500], times[999]);
}
