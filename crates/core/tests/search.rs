//! Search, tested through real SQLite files.

mod common;

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::time::{Duration, Instant};

use common::{TestStore, item, page, paragraph, sourced};
use feedstone_core::blocks::plain_text;
use feedstone_core::extract::metadata::{ArticleDate, Metadata, Origin};
use feedstone_core::extract::tags::clean_tags;
use feedstone_core::home::Page;
use feedstone_core::search::{Query, fold};
use feedstone_core::store::{NewItem, Store, StoreError};
use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, ErrorCode, ToSql};
use uuid::Uuid;

/// The state of a library from before search, which 010 leaves to `catch_up`.
const NOT_INDEXED: &str = "DELETE FROM search_index; UPDATE search_row SET outdated = 1;";

fn search(store: &Store, text: &str) -> Page {
    let query = Query::parse(text).unwrap_or_else(|| panic!("nothing to search in {text:?}"));
    store.search(&query, None).unwrap()
}

impl TestStore {
    /// What the first page has.
    fn found(&self, text: &str) -> Vec<Uuid> {
        let page = search(&self.store, text);
        page.items.iter().map(|item| item.id).collect()
    }

    fn finds(&self, text: &str) -> bool {
        !self.found(text).is_empty()
    }

    fn count(&self, sql: &str) -> i64 {
        self.sql().query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn outdated(&self) -> i64 {
        self.count("SELECT count(*) FROM search_row WHERE outdated")
    }

    /// How many articles the index does not have as they are now.
    fn waiting(&self) -> i64 {
        self.count("SELECT count(*) FROM article")
            - self.count("SELECT count(*) FROM search_row WHERE NOT outdated")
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

/// One step of at most 10 articles. How many it gets done depends on the computer. False at the end.
fn catches_up(t: &TestStore, store: &Store) -> bool {
    let before = t.waiting();
    let is_left = store.catch_up(10).unwrap();
    let after = t.waiting();
    assert_eq!(is_left, after > 0);
    assert!(before == 0 || (after < before && before - after <= 10));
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

#[test]
fn pages_give_each_article_once_while_new_ones_arrive() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let save = |n: i64| t.created(dated(story(feed, &format!("Story {n}"), "common"), n));
    let mut all: Vec<_> = (0..250).map(save).collect();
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
    for n in 0..100 {
        t.created(dated(story(feed, &format!("Story {n}"), "common"), n));
    }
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
    let all_are_found = |store: &Store, text: &str| {
        let page = search(store, text);
        let found: Vec<_> = page.items.iter().map(|item| item.id).collect();
        assert_eq!(found, newest);
    };
    assert_eq!(t.outdated(), 25);
    all_are_found(&store, "common");
    assert!(catches_up(&t, &store));
    all_are_found(&store, "common");
    let sql = t.sql();
    let mut indexed = sql
        .prepare("SELECT article_id FROM search_row WHERE NOT outdated ORDER BY id DESC")
        .unwrap();
    let indexed: Vec<_> = indexed
        .query_map([], |row| row.get(0).map(Uuid::from_bytes))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(indexed, newest[..indexed.len()]);

    store.set_feed_name(feed, Some("Renamed")).unwrap();
    drop(store);
    // As after quitting halfway.
    let store = t.reopened();
    all_are_found(&store, "renamed");
    while catches_up(&t, &store) {}
    all_are_found(&store, "common");
    all_are_found(&store, "renamed");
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
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        let broken = t.created(story(feed, "one", "common"));
        let whole = t.created(story(feed, "two", "common"));
        t.sql().execute(damage, [broken.as_bytes()]).unwrap();
        assert!(t.found("common").contains(&whole), "{damage}");
        t.sql().execute_batch(NOT_INDEXED).unwrap();
        while t.store.catch_up(10).unwrap() {}
        assert!(t.found("common").contains(&whole), "{damage}");
        if damage.contains("link") {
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

/// 30 articles, and a store that was opened after the damage.
fn damaged(damage: &str) -> (TestStore, Uuid, Store) {
    let t = TestStore::new();
    let feed = t.feed("a");
    for n in 0..30 {
        let text = format!("common word{n}");
        t.created(dated(story(feed, &format!("Story {n}"), &text), n));
    }
    t.change(damage);
    let store = t.reopened();
    (t, feed, store)
}

#[test]
fn a_damaged_index_stops_no_saving_and_is_made_again() {
    for damage in DAMAGE {
        let (t, feed, store) = damaged(damage);
        let edited = dated(story(feed, "Story 3", "common giraffe"), 3);
        store
            .save_item(edited)
            .unwrap_or_else(|error| panic!("{damage}: {error:?}"));
        let id = search(&store, "giraffe").items[0].id;
        store
            .save_item(dated(story(feed, "New", "common zebra"), 99))
            .unwrap_or_else(|error| panic!("{damage}: {error:?}"));
        let version = store.article(id).unwrap().unwrap().feed_version;
        store.save_page(id, page(version)).unwrap();
        // All are found while the index is made again, and it is emptied only once.
        assert_eq!(search(&store, "common").items.len(), 31, "{damage}");
        let left = t.waiting();
        assert!(left <= 29, "{damage}: {left}");
        while catches_up(&t, &store) {}
        assert_eq!(t.waiting(), 0);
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
    for damage in DAMAGE {
        let (_t, _, store) = damaged(damage);
        let found = search(&store, "common").items.len();
        // Without its lists of rows the index looks whole, only empty. Nothing can tell.
        assert!(found == 30 || found == 0, "{damage}: {found}");

        let (t, feed, store) = damaged(damage);
        store.set_feed_name(feed, Some("Renamed")).unwrap();
        while store.catch_up(10).unwrap() {}
        assert_eq!(t.waiting(), 0);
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
    state: u64,
}

impl Words {
    fn new() -> Words {
        let syllables = [
            "ta", "ri", "on", "es", "que", "mo", "de", "la", "ción", "ing", "er", "sta", "pro",
            "ver", "an", "tu",
        ];
        let mut words = Words {
            words: vec![],
            state: 7,
        };
        let mut known = HashSet::new();
        while known.len() < 30_000 {
            let count = 1 + words.random() % 4;
            let word: String = (0..count)
                .map(|_| syllables[(words.random() % 16) as usize])
                .collect();
            if known.insert(word.clone()) {
                words.words.push(word);
            }
        }
        words
    }

    fn random(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state >> 8
    }

    fn text(&mut self, count: usize) -> String {
        let words: Vec<_> = (0..count)
            .map(|_| {
                let part = (self.random() % 1_000_000) as f64 / 1_000_000.0;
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
    tx.commit().unwrap();

    conn.execute_batch("DROP TABLE search_index; DROP TABLE search_row")
        .unwrap();
    let start = Instant::now();
    let migration = include_str!("../src/store/sql/010_search.sql");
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
