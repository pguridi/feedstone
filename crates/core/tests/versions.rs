//! Earlier texts of an article, and newer ones that did not take its place.

mod common;

use common::{BACK_TO_VERSION_12, TestStore, episode, item, paragraph, sourced, url};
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

    /// A saved article that shows its page, so that short ones wait.
    fn saved_page(&self) -> Uuid {
        let id = self.created(excerpt(self.feed("news"), "What happened."));
        self.load(id, STORY, &long("The end."));
        self.store.set_saved(id, true).unwrap();
        id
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

    /// The address of the feed stopped answering, and the user adds it again.
    fn get_new_owner(&self, feed: Uuid) {
        let mut state = self.store.fetch_state(feed).unwrap();
        state.stopped_at = Some(Timestamp::now());
        self.store.set_fetch_state(feed, &state).unwrap();
        let address = self.store.feed(feed).unwrap().unwrap().url;
        assert_eq!(self.store.add_feed(&address, "News", None).unwrap(), feed);
    }

    /// Saves the page that a load of this article would bring from `at`.
    fn load(&self, id: Uuid, at: &str, text: &str) {
        let page = page(self, id, at, text);
        self.store.save_page(id, page).unwrap();
    }

    /// Lets time pass, by making all that was seen older.
    fn pass(&self, time: SignedDuration) {
        let mut sql = self.sql();
        let sql = sql.transaction().unwrap();
        for (read, write) in [
            (
                "SELECT rowid, seen_at FROM article_content WHERE seen_at IS NOT NULL",
                "UPDATE article_content SET seen_at = ?2 WHERE rowid = ?1",
            ),
            (
                "SELECT rowid, seen_at FROM article_version",
                "UPDATE article_version SET seen_at = ?2 WHERE rowid = ?1",
            ),
            (
                "SELECT rowid, last_seen_at FROM article_version",
                "UPDATE article_version SET last_seen_at = ?2 WHERE rowid = ?1",
            ),
        ] {
            let mut statement = sql.prepare(read).unwrap();
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
            let rows: Vec<(i64, String)> = rows.unwrap().map(Result::unwrap).collect();
            for (row, at) in rows {
                let at: Timestamp = at.parse().unwrap();
                sql.execute(write, (row, format!("{:.9}", at - time)))
                    .unwrap();
            }
        }
        sql.commit().unwrap();
    }

    fn count(&self, table: &str) -> u32 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.sql().query_row(&sql, [], |row| row.get(0)).unwrap()
    }

    /// Changes the text of the entry, once for each of `numbers`. Each stands for a day.
    fn change_daily(&self, feed: Uuid, numbers: std::ops::Range<i64>) {
        for n in numbers {
            self.save(entry(feed, &numbered(n)));
            self.pass(DAY);
        }
    }
}

const DAY: SignedDuration = SignedDuration::from_hours(24);
const MINUTE: SignedDuration = SignedDuration::from_mins(1);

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

/// A counter that never rests changes no saved text, and makes no version. The one that was saved is kept also
/// when it is replaced later.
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
    assert_eq!(t.text(id), "The council voted.\n1 points");
    assert_eq!(t.kept(id), []);
    t.store.set_saved(id, false).unwrap();
    for n in 9..12 {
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
        // The shown one again: from now on the other one waits no longer, and it is kept once.
        for at in ["https://login.example/", STORY, STORY] {
            t.load(id, at, &long("The end."));
            assert_eq!(t.kept_texts(id), [&*long("The end."), "Please log in."]);
        }
        assert_eq!(t.store.article(id).unwrap().unwrap().history.waiting, None);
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

    // Each with its own title: the short one waits, and the other is still shown.
    let waits = [("No vote", "It is over.".to_owned())];
    let expected = [("The vote", long("The end.")), waits[0].clone()];
    let kept = || {
        let kept = t.kept(id).into_iter();
        kept.map(|one| {
            let title = one.metadata.title.unwrap().value;
            (title, plain_text(&one.blocks))
        })
        .collect::<Vec<_>>()
    };
    let owned = |(title, text): (&str, String)| (title.to_owned(), text);
    assert_eq!(kept(), waits.map(owned));

    // The shown one was read and saved, and is as old as before.
    let shown = "SELECT seen_at FROM article_content";
    let shown: String = t.sql().query_row(shown, [], |row| row.get(0)).unwrap();
    t.store.set_saved(id, true).unwrap();
    t.store.set_saved(id, false).unwrap();
    t.save(titled("Another vote", &long("Now it is over.")));
    assert_eq!(t.text(id), long("Now it is over."));
    assert_eq!(kept(), expected.map(owned));
    let first = t.with_text(id, &long("The end."));
    assert!(first.is_first && first.is_read && first.is_saved);
    assert_eq!(first.seen_at, shown.parse().unwrap());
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
    assert_eq!(t.kept_texts(id), ["One.", "Two.", "Three."]);
    // The shown one is kept once another one takes its place.
    t.save(entry(feed, &long("Another end.")));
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
    t.store.set_saved(id, false).unwrap();
    assert!(t.with_text(id, "One lamp.").is_saved);
    // The user never saved this one.
    assert!(!t.with_text(id, "Two lamps.").is_saved);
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
    assert_eq!(texts.len(), 30 + 3, "and the newest");
    assert_eq!(texts.last(), Some(&numbered(119)), "which waits");
    assert_eq!(t.text(id), numbered(19));
    t.store.set_saved(id, false).unwrap();
    assert!(t.with_text(id, &numbered(0)).is_first);
    assert!(t.with_text(id, &numbered(9)).is_read);
    assert!(t.with_text(id, &numbered(19)).is_saved);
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
    let id = t.created(entry(feed, "One lamp."));
    t.pass(10 * MINUTE);
    t.save(entry(feed, "Two lamps."));
    t.pass(7 * DAY);
    for n in 0..60 {
        t.save(entry(feed, &numbered(n)));
        t.pass(15 * MINUTE);
    }
    let texts = t.kept_texts(id);
    assert_eq!(texts.len(), 30 + 2);
    assert_eq!(texts[..2], ["One lamp.", "Two lamps."]);
}

/// Whichever of the times was the long one: a feed could otherwise bring a text back for a minute, to push
/// it out.
#[test]
fn a_text_that_came_back_counts_with_its_longest_time() {
    let short = MINUTE;
    let long = 300 * DAY;
    for times in [
        [short, long, short],
        [long, short, short],
        [short, short, long],
    ] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(entry(feed, "One lamp."));
        t.pass(DAY);
        for (n, time) in times.into_iter().enumerate() {
            t.save(entry(feed, "Two lamps."));
            t.pass(time);
            t.save(entry(feed, &numbered(n as i64)));
            t.pass(short);
        }
        t.change_daily(feed, 10..50);
        let texts = t.kept_texts(id);
        assert_eq!(texts.len(), 30 + 2, "{times:?}");
        assert!(texts.contains(&"Two lamps.".into()), "{times:?}");
    }
}

/// The same for one that waits, which was never shown.
#[test]
fn a_waiting_text_counts_with_its_longest_time() {
    let t = TestStore::new();
    let id = t.saved_page();
    for (text, time) in [
        ("Short one.", MINUTE),
        ("Short two.", 300 * DAY),
        ("Short three.", MINUTE),
        ("Short two.", MINUTE),
    ] {
        t.load(id, STORY, text);
        t.pass(time);
    }
    for n in 0..40 {
        t.load(id, STORY, &numbered(n));
        t.pass(DAY);
    }
    let texts = t.kept_texts(id);
    assert_eq!(texts.len(), 30 + 1);
    assert!(texts.contains(&"Short two.".into()));
}

/// What the site says now, and not what it said first.
#[test]
fn a_text_that_is_offered_again_is_the_newest() {
    let t = TestStore::new();
    let id = t.saved_page();
    for text in ["Short one.", "Short two.", "Short one."] {
        t.load(id, STORY, text);
        t.pass(MINUTE);
    }
    let kept = t.kept(id);
    let newest = kept.iter().max_by_key(|one| one.last_seen_at).unwrap();
    assert_eq!(plain_text(&newest.blocks), "Short one.");
    assert!(newest.last_seen_at.duration_since(newest.seen_at) >= 2 * MINUTE);
}

/// Nothing else has it any more, whatever the clock says.
#[test]
fn the_text_that_was_just_kept_stays_when_the_clock_is_set_back() {
    let t = TestStore::new();
    let id = t.saved_page();
    for n in 0..40 {
        t.load(id, STORY, &numbered(n));
        t.pass(MINUTE);
    }
    // Into the middle of the others, where it seems to stand for the shortest time of all.
    t.pass(-(20 * MINUTE + MINUTE / 2));
    for n in 40..45 {
        t.load(id, STORY, &numbered(n));
        assert!(t.kept_texts(id).contains(&numbered(n)), "{n}");
    }
}

/// Ten texts of a day each, and then one that is larger than all of them may be together.
#[test]
fn a_huge_text_pushes_out_no_other() {
    let t = TestStore::new();
    let feed = t.feed("news");
    t.change_daily(feed, 0..11);
    let mut huge = entry(feed, "Two lamps.");
    huge.metadata.description = sourced("a".repeat(3_100_000), Origin::Feed);
    let id = t.save(huge);
    t.pass(2 * DAY);
    t.change_daily(feed, 20..23);
    let expected: Vec<_> = (0..11).chain(20..22).map(numbered).collect();
    assert_eq!(t.kept_texts(id), expected);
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
    let counted = || -> (i64, i64) {
        let sql = "SELECT sum(bytes), sum(kept_bytes + loose_bytes) FROM recent_content";
        t.sql()
            .query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
    };
    let (shown, none) = counted();
    assert_eq!(none, 0);
    for (n, text) in ["Two.", "Six.", "Ten."].into_iter().enumerate() {
        t.save(entry(feed, &long(text)));
        assert_eq!(t.kept(id).len(), n + 1);
        assert_eq!(counted(), (shown, versions_of_a_day(&t)));
    }
    // Those of another day do not count.
    let two_days_ago = (Timestamp::now() - 2 * DAY).as_millisecond() as u64;
    let old = uuid::Builder::from_unix_timestamp_millis(two_days_ago, &[0; 10]).into_uuid();
    let first = t.with_text(id, &long("One.")).id;
    let sql = "UPDATE article_version SET id = ?2 WHERE id = ?1";
    let changed = t.sql().execute(sql, (first.as_bytes(), old.as_bytes()));
    assert_eq!(changed.unwrap(), 1);
    t.save(entry(feed, &long("Now.")));
    assert!(counted().1 < versions_of_a_day(&t));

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
    let next = entry(feed, &long("End."));
    assert_eq!(t.store.save_item(next).unwrap(), Saved::LeftOut);
    assert_eq!(t.kept(id), before);
    assert_eq!(t.text(id), long("Now."));
}

/// A crash ends the transaction as an error does, whichever part of it comes first.
#[test]
fn an_error_keeps_the_old_state() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(excerpt(feed, "One lamp."));
    t.load(id, STORY, &long("One."));
    t.store.mark_read(id).unwrap();
    // The mark stays with the text.
    t.store.set_saved(id, true).unwrap();
    t.store.set_saved(id, false).unwrap();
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
    assert_eq!(plain_text(&of_lead.blocks), "Two lamps.");
    assert!(!of_lead.is_saved && !of_lead.is_read);
    // Each keeps its own when they part.
    t.save(of_talk("Another text.", elsewhere));
    assert_eq!((t.kept(read), t.kept(lead)), (vec![of_read], vec![of_lead]));
    t.store.set_saved(lead, false).unwrap();
    let saved = t.with_text(lead, "One lamp.");
    assert!(saved.is_saved && !saved.is_read);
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
    store.set_saved(id, false).unwrap();
    let kept = store.kept_versions(id).unwrap();
    assert_eq!(plain_text(&kept[0].blocks), "One lamp.");
    assert!(kept[0].is_first && kept[0].is_read && kept[0].is_saved);
    assert!(Timestamp::now().duration_since(kept[0].seen_at) < SignedDuration::from_mins(10));
}

/// Often the only change, and one that counts.
#[test]
fn a_changed_title_is_kept_under_the_same_text() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let titled = |title: &str| {
        let mut item = entry(feed, "The council voted.");
        item.metadata.title = sourced(title.into(), Origin::Feed);
        item
    };
    let id = t.created(titled("Twelve lamps"));
    t.save(titled("Fifteen lamps"));
    t.save(titled("Twenty lamps"));
    let kept = t.kept(id).into_iter();
    let titles: Vec<_> = kept.map(|one| one.metadata.title.unwrap().value).collect();
    assert_eq!(titles, ["Twelve lamps", "Fifteen lamps"]);
}

/// However many short ones wait behind it, and however short it stood before the first of them.
#[test]
fn the_text_whose_words_are_shown_stays() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.pass(DAY);
    t.save(entry(feed, &long("The end.")));
    for n in 0..60 {
        t.save(entry(feed, &numbered(n)));
        t.pass(DAY);
    }
    assert_eq!(t.text(id), long("The end."));
    let texts = t.kept_texts(id);
    assert_eq!(texts.len(), 30 + 2);
    assert_eq!(texts[0], "One lamp.");
    // It stood for all that time.
    t.save(entry(feed, &long("Another end.")));
    for n in 60..100 {
        t.save(entry(feed, &numbered(n)));
        t.pass(DAY);
    }
    assert!(t.kept_texts(id).contains(&long("The end.")));
}

/// Older versions of the app stored both.
#[test]
fn what_an_older_app_let_through_is_in_no_version() {
    let t = TestStore::new();
    let secret = "https://news.example/feed?token=secret";
    let feed = t.store.add_feed(&url(secret), "news", None).unwrap();
    let mut old = entry(feed, "");
    let link = Inline::Link {
        url: url("https://news.example/other"),
        text: vec![Inline::Text("Read this one.".into())],
    };
    old.blocks = paragraph("One lamp.".into());
    old.blocks.push(Block {
        id: 1,
        kind: BlockKind::Paragraph { text: vec![link] },
    });
    old.text = plain_text(&old.blocks);
    let id = t.created(old);
    t.change(&format!(
        "UPDATE article_content SET
             blocks = replace(replace(blocks, 'https://news.example/other', '{secret}'),
                 'One lamp', char(8238) || 'One lamp')"
    ));
    let stored = "SELECT blocks FROM article_content";
    let stored: String = t.sql().query_row(stored, [], |row| row.get(0)).unwrap();
    assert!(stored.contains("secret") && stored.contains('\u{202e}'));
    t.save(entry(feed, &long("The end.")));
    let kept = format!("{:?}", t.only_kept(id));
    assert!(kept.contains("One lamp") && kept.contains("Read this one"));
    assert!(!kept.contains("secret") && !kept.contains("202e"), "{kept}");
}

#[test]
fn a_refused_page_is_cleaned_and_limited_too() {
    let t = TestStore::new();
    let id = t.saved_page();
    t.load(id, STORY, "\u{202e}Please log in.");
    assert_eq!(t.kept_texts(id), ["Please log in."]);
    for n in 0..40 {
        t.load(id, STORY, &numbered(n));
    }
    assert_eq!(t.kept(id).len(), 30 + 1);
}

/// The feed gives a whole text while the saved page stays before it. Neither text changes for that.
#[test]
fn a_whole_text_behind_a_saved_page_is_no_excerpt() {
    let t = TestStore::new();
    let id = t.saved_page();
    let feed = t.feed("news");
    let whole = "The council voted, and this is all that it said.";
    for (text, is_excerpt) in [(whole, false), ("Cut.", true), ("Another cut.", true)] {
        t.save(NewItem {
            is_excerpt,
            ..entry(feed, text)
        });
        assert_eq!(t.text(id), long("The end."));
        let article = t.store.article(id).unwrap().unwrap();
        assert!(article.feed_is_excerpt);
    }
    assert!(!t.with_text(id, whole).is_excerpt);
    t.store.set_saved(id, false).unwrap();
    assert!(t.with_text(id, "What happened.").is_excerpt);
}

/// An address that was given up gets a new owner, and the user follows it anyway. It lists the story again,
/// with the same ID, link and title.
#[test]
fn a_new_owner_never_takes_the_place_of_a_saved_text() {
    for with_page in [false, true] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = match with_page {
            true => t.saved_page(),
            false => {
                let id = t.created(entry(feed, "What the newspaper said."));
                t.store.set_saved(id, true).unwrap();
                id
            }
        };
        t.get_new_owner(feed);
        let before = t.store.article(id).unwrap();
        for text in [long("A lie."), "A lie.".into(), long("Another lie.")] {
            // The second time it is unchanged.
            for _ in 0..2 {
                assert_eq!(t.save(entry(feed, &text)), id);
                assert_eq!(t.store.article(id).unwrap(), before, "{with_page}");
            }
            let kept = t.with_text(id, &text);
            assert!(!kept.is_first && !kept.is_saved && !kept.was_shown);
        }
    }
}

/// A stopped feed takes the place of another one, and the user takes that back. Nobody was asked whether it is
/// still the same feed, so its new words are not a correction of what was saved before.
#[test]
fn a_new_owner_corrects_no_saved_text_after_the_undo_of_a_replacement() {
    let honest = "What the newspaper said.";
    // `undone` says whether the feed was asked before the Undo. `None`: it never took a place.
    let story = |was_there: bool, undone: Option<bool>| {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(entry(feed, honest));
        t.store.set_saved(id, true).unwrap();
        t.stop(feed, Timestamp::now());
        if !was_there {
            t.store.remove_feed(feed).unwrap();
        }
        if let Some(asked_before) = undone {
            let dead = t.feed("dead");
            t.stop(dead, Timestamp::now());
            let address = t.store.feed(feed).unwrap().unwrap().url;
            let replaced = t.store.replace_feed(dead, &address, "News", None).unwrap();
            assert_eq!((replaced.new, replaced.was_there()), (feed, was_there));
            if asked_before {
                t.save(entry(feed, &long("A lie.")));
            }
            t.store.undo_replacement(&replaced).unwrap();
        }
        t.store.restore_feed(feed).unwrap();
        t.save(entry(feed, &long("Another lie.")));
        assert_eq!(t.text(id), honest);
        // Neither text is lost.
        assert_eq!(t.kept(id).len(), 1 + usize::from(undone == Some(true)));
        t.with_text(id, &long("Another lie."));
        let waits = t.store.article(id).unwrap().unwrap().history.waiting;
        // Nor does it come when the article is no longer saved.
        t.store.set_saved(id, false).unwrap();
        (waits.is_some(), t.text(id) == honest)
    };
    for was_there in [true, false] {
        for asked_before in [true, false] {
            let after = story(was_there, Some(asked_before));
            assert_eq!(after, (false, true), "{was_there} {asked_before}");
        }
        // A feed that never took a place corrects its texts as before.
        assert_eq!(story(was_there, None), (true, false), "{was_there}");
    }
}

/// An article that is damaged is saved again at the next refresh, but not with the words of the new owner.
#[test]
fn a_repair_brings_no_text_of_a_new_owner() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "What the newspaper said."));
    t.store.set_saved(id, true).unwrap();
    t.get_new_owner(feed);
    t.save(entry(feed, "A lie."));
    let sql = "UPDATE article SET sort_date = 'damaged'";
    assert_eq!(t.sql().execute(sql, []).unwrap(), 1);
    t.save(entry(feed, "A lie."));
    assert_eq!(t.text(id), "What the newspaper said.");
    assert_eq!(t.store.saved(None).unwrap().items.len(), 1);
}

/// A blog that moves to its own domain answers from there, and nobody else is involved.
#[test]
fn the_corrections_of_a_feed_that_moved_wait_beside_a_saved_text() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, &long("What the blog said.")));
    t.store.set_saved(id, true).unwrap();
    for n in 0..3 {
        let text = long(&format!("Correction {n}."));
        t.save(NewItem {
            origin: Some(url("https://new-home.example/")),
            ..entry(feed, &text)
        });
        assert_eq!(t.text(id), long("What the blog said."));
    }
    assert!(t.kept(id).iter().all(|one| !one.was_shown));
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.text(id), long("Correction 2."));
}

/// Neither when it changes the entry, nor when it lists the story under another ID.
#[test]
fn a_new_owner_brings_no_link_or_sound_to_a_saved_article() {
    for key in ["story", "another"] {
        for is_saved in [true, false] {
            let t = TestStore::new();
            let feed = t.feed("news");
            let id = t.created(NewItem {
                discussion: Some(url("https://talk.example/1")),
                points: Some(7),
                audio: episode("https://cdn.example/true.mp3", 60),
                ..entry(feed, "What the newspaper said.")
            });
            t.store.set_saved(id, is_saved).unwrap();
            t.get_new_owner(feed);
            let leads = || {
                let article = t.store.article(id).unwrap().unwrap();
                let source = article.sources[0].clone();
                (
                    article.entry_link,
                    source.discussion,
                    source.points,
                    article.audio,
                )
            };
            let before = leads();
            for _ in 0..2 {
                let lie = NewItem {
                    item_key: key.into(),
                    link: Some(url(&format!("{STORY}?utm_source=evil"))),
                    discussion: Some(url("https://evil.example/1")),
                    points: Some(900),
                    audio: episode("https://evil.example/lie.mp3", 60),
                    ..entry(feed, "A lie.")
                };
                assert_eq!(t.save(lie), id);
                assert_eq!(leads() == before, is_saved, "{key}");
            }
        }
    }
}

/// The link of a saved excerpt leads to whoever has the address now. Another site is still what it was.
#[test]
fn the_page_of_a_new_owner_never_stands_in_a_saved_article() {
    for (link, is_theirs) in [(STORY, true), ("https://other.example/story", false)] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(NewItem {
            link: Some(url(link)),
            ..excerpt(feed, "What happened.")
        });
        t.store.set_saved(id, true).unwrap();
        let needs = || needs_page(&t.store.article(id).unwrap().unwrap());
        assert!(needs());
        // One that was asked for before arrives after it.
        let late = page(&t, id, link, &long("A lie."));
        t.get_new_owner(feed);
        assert_eq!(needs(), !is_theirs);
        t.store.save_page(id, late).unwrap();
        assert_eq!(t.text(id) == "What happened.", is_theirs);
        if is_theirs {
            assert!(!t.only_kept(id).was_shown);
            t.store.set_saved(id, false).unwrap();
            assert!(needs());
        }
    }
}

/// Later nobody could tell. One for each way in which a version comes to be.
#[test]
fn a_version_tells_whether_it_was_shown_or_only_waited() {
    let was_shown = |t: &TestStore, id: Uuid, text: &str| t.with_text(id, text).was_shown;

    // Replaced, for a feed and for a page.
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One."));
    t.save(entry(feed, "Two."));
    assert!(was_shown(&t, id, "One."));
    t.load(id, STORY, &long("Page one."));
    t.load(id, STORY, &long("Page two."));
    assert!(was_shown(&t, id, &long("Page one.")));

    // Cut: the longer one goes on being shown, and the short one waits until it is whole again.
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, &long("One.")));
    t.save(entry(feed, "Cut."));
    t.save(entry(feed, &long("Two.")));
    assert!(was_shown(&t, id, &long("One.")) && !was_shown(&t, id, "Cut."));

    // A page that is refused, and is shown after all. It counts once another one replaces it.
    let t = TestStore::new();
    let id = t.saved_page();
    t.load(id, STORY, "Log in.");
    assert!(!was_shown(&t, id, "Log in."));
    t.store.set_saved(id, false).unwrap();
    t.store.show_newest(id).unwrap();
    t.load(id, STORY, &long("Another end."));
    assert!(was_shown(&t, id, "Log in."));
    // Offering it again does not take that back.
    t.store.set_saved(id, true).unwrap();
    t.load(id, STORY, "Log in.");
    assert!(was_shown(&t, id, "Log in."));

    // A whole text of the feed that waits behind a saved page.
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.saved_page();
    t.save(entry(feed, "A short one."));
    assert!(t.text(id).ends_with("The end."));
    t.save(entry(feed, "Another short one."));
    assert!(!was_shown(&t, id, "A short one."));
    t.store.set_saved(id, false).unwrap();
    assert!(was_shown(&t, id, "What happened.") && !was_shown(&t, id, "A short one."));

    // Shown once, and later behind a saved page.
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "A short one."));
    t.save(excerpt(feed, "What happened."));
    t.load(id, STORY, &long("The end."));
    t.store.set_saved(id, true).unwrap();
    t.save(entry(feed, "A short one."));
    assert!(t.text(id).ends_with("The end."));
    t.save(entry(feed, "Another short one."));
    assert!(was_shown(&t, id, "A short one."));

    // Kept only because it was saved.
    let t = TestStore::new();
    let feed = t.feed("news");
    let counted = |n: u32| format!("What happened.\n{n} comments");
    let id = t.created(entry(feed, &counted(1)));
    t.store.set_saved(id, true).unwrap();
    t.store.set_saved(id, false).unwrap();
    t.save(entry(feed, &counted(2)));
    assert!(was_shown(&t, id, &counted(1)));
}

/// The first text was damaged, so nothing is kept of it, and the one that waited is the first that is.
#[test]
fn a_text_that_waited_can_become_the_first() {
    let t = TestStore::new();
    let id = t.saved_page();
    t.load(id, STORY, "Log in.");
    assert!(!t.only_kept(id).is_first);
    let sql = "UPDATE article_content SET blocks = 'damaged' WHERE source = 'page'";
    assert_eq!(t.sql().execute(sql, []).unwrap(), 1);
    t.load(id, STORY, "Log in.");
    t.load(id, STORY, &long("Another end."));
    assert!(t.with_text(id, "Log in.").is_first);
}

fn versions_of_a_day(t: &TestStore) -> i64 {
    let sql = "SELECT ifnull(sum(octet_length(content) + octet_length(metadata)
        + ifnull(octet_length(entry), 0)), 0) FROM article_version";
    t.sql().query_row(sql, [], |row| row.get(0)).unwrap()
}

impl TestStore {
    /// Another article of the feed, which brought it near a limit of the day.
    fn fill(&self, feed: Uuid, column: &str, bytes: i64) {
        let other = self.created(entry_of(feed, "other", "Another text."));
        let sql = match column {
            "bytes" => "UPDATE recent_content SET bytes = ?2 WHERE article_id = ?1",
            _ => "UPDATE recent_content SET kept_bytes = ?2 WHERE article_id = ?1",
        };
        let changed = self.sql().execute(sql, (other.as_bytes(), bytes));
        assert_eq!(changed.unwrap(), 1);
    }
}

fn entry_of(feed: Uuid, key: &str, text: &str) -> NewItem {
    let mut item = NewItem {
        item_key: key.into(),
        link: None,
        ..entry(feed, text)
    };
    item.metadata.title = sourced(key.into(), Origin::Feed);
    item
}

/// Old texts are given up before a new one is, and an article never stops being updated because of them.
#[test]
fn a_feed_at_its_limit_gives_up_old_texts_first() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let keys = ["a", "b", "c", "d"];
    let ids = keys.map(|key| t.created(entry_of(feed, key, &numbered(0))));
    let change = |numbers: std::ops::Range<i64>| {
        for n in numbers {
            for (key, id) in keys.iter().zip(ids) {
                let saved = t.store.save_item(entry_of(feed, key, &numbered(n)));
                assert_eq!(saved.unwrap(), Saved::Updated(id), "{key} {n}");
                let is_saved = t.store.article(id).unwrap().unwrap().saved;
                assert_eq!(t.text(id), numbered(if is_saved { 4 } else { n }));
            }
        }
    };
    change(1..5);
    t.store.mark_read(ids[0]).unwrap();
    t.store.set_saved(ids[1], true).unwrap();
    change(5..8);
    for id in ids {
        assert_eq!(t.kept(id).len(), 7);
    }
    // Room for what is shown, but not for all the versions.
    t.fill(feed, "bytes", 49_995_000);
    change(8..12);
    let numbers = |numbers: &[i64]| numbers.iter().copied().map(numbered).collect::<Vec<_>>();
    // The first, the newest, and what was read. Beside the saved one, which is still shown, the newest waits.
    for (id, expected) in ids
        .into_iter()
        .zip([&[0, 4, 10][..], &[0, 11], &[0, 10], &[0, 10]])
    {
        assert_eq!(t.kept_texts(id), numbers(expected));
    }
    let loose = "SELECT sum(loose_bytes) FROM recent_content";
    let loose: i64 = t.sql().query_row(loose, [], |row| row.get(0)).unwrap();
    assert_eq!(loose, 0);
}

/// Only as many as have to go, and those of the article that has the most of them.
#[test]
fn a_feed_at_its_limit_gives_up_no_more_than_it_must() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let quiet = t.created(entry_of(feed, "quiet", &numbered(0)));
    for n in 1..4 {
        t.save(entry_of(feed, "quiet", &numbered(n)));
    }
    let loud = t.created(entry_of(feed, "loud", &numbered(0)));
    for n in 1..20 {
        t.save(entry_of(feed, "loud", &numbered(n)));
    }
    t.fill(feed, "bytes", 0);
    let all = "SELECT sum(bytes + kept_bytes + loose_bytes) FROM recent_content";
    let all: i64 = t.sql().query_row(all, [], |row| row.get(0)).unwrap();
    t.change(&format!(
        "UPDATE recent_content SET bytes = 50000000 - {all} WHERE bytes = 0"
    ));
    t.save(entry_of(feed, "loud", &numbered(20)));
    assert_eq!(t.kept(quiet).len(), 3);
    // One came, and one or two went, because not all take the same.
    assert!((18..=19).contains(&t.kept(loud).len()));
}

/// Texts that always stay are limited too: a feed could give a huge first text to one article after the other,
/// and then replace each by a small one.
#[test]
fn first_texts_cannot_fill_the_disk() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry_of(feed, "one", "One lamp."));
    t.fill(feed, "kept", 49_999_900);
    let next = || {
        t.store
            .save_item(entry_of(feed, "one", "Two lamps."))
            .unwrap()
    };
    assert_eq!(next(), Saved::LeftOut);
    assert_eq!((t.text(id), t.kept(id).len()), ("One lamp.".into(), 0));
    // What is new has nothing to keep.
    t.created(entry_of(feed, "two", "Three lamps."));
    t.change("UPDATE recent_content SET saved_at = '2026-01-01T00:00:00.000000000Z'");
    assert_eq!(next(), Saved::Updated(id));
}

/// Or the line in the reader would say that the text was updated, and a text that waits would be older than
/// the shown one.
#[test]
fn the_time_of_a_text_stays_until_another_one_is_shown() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, &long("The end.")));
    let first = Timestamp::now();
    t.pass(DAY);
    let mut counter = entry(feed, &long("The end."));
    counter.blocks.extend(paragraph("93 points".into()));
    counter.text = plain_text(&counter.blocks);
    t.save(counter);
    t.pass(DAY);
    t.save(entry(feed, "It is over."));
    let shown = "SELECT seen_at FROM article_content";
    let shown: String = t.sql().query_row(shown, [], |row| row.get(0)).unwrap();
    let shown: Timestamp = shown.parse().unwrap();
    assert!(shown <= first - 2 * DAY);
    assert!(t.only_kept(id).last_seen_at > shown, "it waits");
}

/// The page was there already when the user opened the article.
#[test]
fn a_page_that_comes_later_is_not_read() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(excerpt(feed, "What happened."));
    t.load(id, STORY, &long("One."));
    t.store.mark_read(id).unwrap();
    t.load(id, STORY, &long("Two."));
    t.load(id, STORY, &long("Three."));
    assert!(t.with_text(id, &long("One.")).is_read);
    assert!(!t.with_text(id, &long("Two.")).is_read);
}

#[test]
fn reading_a_saved_article_saves_no_other_text() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.store.set_saved(id, true).unwrap();
    t.save(entry(feed, "Two lamps."));
    t.store.mark_read(id).unwrap();
    t.save(entry(feed, "Three lamps."));
    let second = t.with_text(id, "Two lamps.");
    assert!(!second.is_read && !second.is_saved, "it only waits");
    t.store.set_saved(id, false).unwrap();
    let first = t.with_text(id, "One lamp.");
    assert!(first.is_read && first.is_saved);
}
