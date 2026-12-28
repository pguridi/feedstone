//! The search index and its queries.
//!
//! The index tells which articles have all entries of a query: see `Query::entries`. That is not yet a
//! match, because it does not tell where they are, so each of these articles is compared with the query
//! here. So is each one whose entry is outdated.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rusqlite::{
    Connection, ErrorCode, InterruptHandle, OptionalExtension, Params, Transaction,
    TransactionBehavior, ffi, params,
};
use uuid::Uuid;

use super::articles::{Article, List, cards, feeds_of, is_saved, read, without_site_wide};
use super::feeds::{shown_title, title_of};
use super::home::{start_date, start_id};
use super::{
    Id, Json, Store, StoreError, Time, collect_readable, lock, merge, or_missing, readable,
};
use crate::blocks::plain_text;
use crate::extract::tags::PublisherTag;
use crate::home::{Cursor, PAGE, Page};
use crate::search::{Query, fold_fields, index_text};

/// How long one search may compare articles.
const MAX_TIME: Duration = Duration::from_secs(2);
/// How long one step of the backlog may index, as nothing else can use the main connection meanwhile.
const MAX_STEP: Duration = Duration::from_millis(50);

/// The connection for searches, which run one at a time. A new one ends the one before.
pub(super) struct Searches {
    conn: Mutex<Connection>,
    interrupt: InterruptHandle,
    /// The number of the newest search.
    newest: Mutex<u64>,
}

impl Searches {
    pub(super) fn new(conn: Connection) -> Searches {
        Searches {
            interrupt: conn.get_interrupt_handle(),
            conn: Mutex::new(conn),
            newest: Mutex::new(0),
        }
    }

    /// Ends the search that runs, and gives the new one its number.
    fn start(&self) -> u64 {
        // Held during the interrupt, or a late one could hit a search that is newer than this.
        let mut newest = self.newest();
        *newest += 1;
        self.interrupt.interrupt();
        *newest
    }

    fn newest(&self) -> MutexGuard<'_, u64> {
        lock(&self.newest)
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        lock(&self.conn)
    }
}

impl Store {
    /// One page of the articles that a query finds, newest first. Those of removed feeds only when
    /// they are saved. It may have fewer than `PAGE`, or none, and still a next page: after two
    /// seconds a search gives what it has, and the next page goes on from there. The time is only
    /// checked between articles, so what SQLite does before the first one can add to it.
    ///
    /// A newer call ends the one that runs, which then fails with `Superseded`.
    pub fn search(&self, query: &Query, cursor: Option<Cursor>) -> Result<Page, StoreError> {
        self.search_for(MAX_TIME, query, cursor)
    }

    fn search_for(
        &self,
        time: Duration,
        query: &Query,
        cursor: Option<Cursor>,
    ) -> Result<Page, StoreError> {
        let number = self.searches.start();
        let mut conn = self.searches.conn();
        let end = Instant::now() + time;
        let is_newest = || *self.searches.newest() == number;
        let mut page = find(&mut conn, query, cursor, end, &is_newest);
        if page.as_ref().is_err_and(is_index_damaged) {
            self.empty_index()?;
            page = find(&mut conn, query, cursor, end, &is_newest);
        }
        match page {
            Err(StoreError::Database(error))
                if error.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) =>
            {
                Err(StoreError::Superseded)
            }
            page => page,
        }
    }

    /// For a search, whose own connection cannot write.
    fn empty_index(&self) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        empty(&tx)?;
        Ok(tx.commit()?)
    }

    /// Does a part of the work that waits: merges up to `limit` articles that an older version of the
    /// app left, or indexes them, and those of renamed feeds, when all are merged. True while work is
    /// left. To be called at the start, after a feed was added or renamed, and now and then, because a
    /// search or a save that finds the index damaged leaves all of it to this. A step also ends when
    /// it has indexed for about 50 ms, with at least one article done.
    pub fn catch_up(&self, limit: u32) -> Result<bool, StoreError> {
        self.catch_up_for(MAX_STEP, limit)
    }

    fn catch_up_for(&self, time: Duration, limit: u32) -> Result<bool, StoreError> {
        let mut conn = self.conn();
        Ok(merge::backlog(&mut conn, limit)? || backlog(&mut conn, time, limit)?)
    }
}

fn find(
    conn: &mut Connection,
    query: &Query,
    cursor: Option<Cursor>,
    end: Instant,
    is_newest: &dyn Fn() -> bool,
) -> Result<Page, StoreError> {
    if !is_newest() {
        return Err(StoreError::Superseded);
    }
    // One view of the database for all that follows.
    let tx = conn.transaction()?;
    let mut matcher = Matcher {
        conn: &tx,
        query,
        feeds: feeds(&tx)?,
        site_wide: HashMap::new(),
    };
    let (found, next) = scan(&mut matcher, cursor, end, is_newest)?;
    let (items, _) = cards(
        &tx,
        "SELECT * FROM article_card
         WHERE id IN (SELECT unhex(value) FROM json_each(?1))
         ORDER BY sort_date DESC, id DESC",
        [Json(found)],
        PAGE,
        List::Other,
    )?;
    Ok(Page { items, next })
}

/// The IDs of the articles of one page, in hexadecimal, and where the next page starts.
fn scan(
    matcher: &mut Matcher,
    cursor: Option<Cursor>,
    end: Instant,
    is_newest: &dyn Fn() -> bool,
) -> Result<(Vec<String>, Option<Cursor>), StoreError> {
    // The `+` keeps SQLite on the index by date. It would otherwise sort all matches of a common
    // word, while a page is full after the first few.
    let mut statement = matcher.conn.prepare_cached(
        "SELECT sort_date, article.id
         FROM article CROSS JOIN search_row ON article_id = article.id
         WHERE (sort_date, article.id) < (coalesce(?1, x''), coalesce(?2, x''))
             AND (?3 IS NULL OR outdated OR +search_row.id IN (
                 SELECT rowid FROM search_index WHERE search_index MATCH ?3
             ))
         ORDER BY sort_date DESC, article.id DESC",
    )?;
    let mut rows = statement.query(params![
        start_date(cursor),
        start_id(cursor),
        index_query(matcher.query)
    ])?;
    let (mut found, mut checked) = (Vec::new(), None);
    while let Some(row) = rows.next()? {
        if !is_newest() {
            return Err(StoreError::Superseded);
        }
        // At least one is checked, or the next page would start at the same place.
        if found.len() == PAGE as usize || (checked.is_some() && Instant::now() >= end) {
            return Ok((found, checked));
        }
        let place = row.get(0).and_then(|Time(sort_date)| {
            let Id(id) = row.get(1)?;
            Ok(Cursor { sort_date, id })
        });
        let Some(place) = readable(place)? else {
            continue;
        };
        if matcher.is_match(place.id)? {
            found.push(place.id.simple().to_string());
        }
        checked = Some(place);
    }
    Ok((found, None))
}

/// The query for the index, or `None` when it cannot help. Each entry is a string of FTS5, so nothing
/// in it has a meaning there.
fn index_query(query: &Query) -> Option<String> {
    let strings: Vec<_> = query
        .entries()
        .iter()
        .map(|entry| ["\"", &entry.replace('"', "\"\""), "\""].concat())
        .collect();
    (!strings.is_empty()).then(|| strings.join(" AND "))
}

/// What a search needs of a feed.
struct Feed {
    /// As in `FeedInfo::title`.
    name: String,
    is_subscribed: bool,
}

/// All feeds, also those that were removed.
fn feeds(conn: &Connection) -> rusqlite::Result<HashMap<Uuid, Feed>> {
    conn.prepare_cached(
        "SELECT feed.id, url, title, name,
             subscription.id IS NOT NULL AND deleted_at IS NULL AS is_subscribed
         FROM feed LEFT JOIN subscription ON feed_id = feed.id",
    )?
    .query_map([], |row| {
        let feed = Feed {
            name: shown_title(row)?,
            is_subscribed: row.get("is_subscribed")?,
        };
        Ok((row.get::<_, Id>("id")?.0, feed))
    })?
    .collect()
}

/// All that could be shown of a lead, from both the feed and its page.
struct Fields {
    /// The title, the authors and the names of its feeds.
    names: Vec<String>,
    /// Also those that are site-wide.
    tags: Vec<PublisherTag>,
    /// One, or two when its page was loaded. Only one of them is shown.
    texts: Vec<String>,
}

impl Fields {
    fn of(conn: &Connection, lead: Uuid, feeds: Vec<String>) -> rusqlite::Result<Fields> {
        let shown = merge::shown(conn, lead)?;
        let mut names = strings(
            conn,
            "SELECT title FROM article WHERE id = ?1
             UNION ALL SELECT name FROM article_author WHERE article_id = ?1",
            lead,
        )?;
        names.extend(feeds);
        let mut tags =
            conn.prepare_cached("SELECT display, key FROM article_tag WHERE article_id = ?1")?;
        let tags = tags.query_map([Id(shown)], |row| {
            Ok(PublisherTag {
                display: row.get(0)?,
                key: row.get(1)?,
            })
        })?;
        Ok(Fields {
            names,
            tags: collect_readable(tags)?.0,
            texts: strings(
                conn,
                "SELECT text FROM article_content WHERE article_id = ?1",
                shown,
            )?,
        })
    }

    fn folded(&self) -> String {
        let tags = self.tags.iter().map(|tag| &tag.display);
        let all = self.names.iter().chain(tags).chain(&self.texts);
        fold_fields(all.map(String::as_str))
    }
}

/// The values of a query about one article, without those that are missing or damaged.
fn strings(conn: &Connection, sql: &str, article: Uuid) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare_cached(sql)?;
    let values = statement.query_map([Id(article)], |row| or_missing(row, 0))?;
    values.filter_map(Result::transpose).collect()
}

/// Compares articles with a query. It keeps what it learns about their feeds.
struct Matcher<'a> {
    conn: &'a Connection,
    query: &'a Query,
    feeds: HashMap<Uuid, Feed>,
    site_wide: HashMap<Uuid, HashSet<String>>,
}

impl Matcher<'_> {
    /// Whether a lead matches as it is shown, and may be shown.
    fn is_match(&mut self, lead: Uuid) -> Result<bool, StoreError> {
        // A row that stayed behind when its article joined another.
        if merge::lead(self.conn, lead)? != lead {
            return Ok(false);
        }
        let ids = feeds_of(self.conn, lead)?;
        let feeds: Vec<_> = ids.iter().filter_map(|id| self.feeds.get(id)).collect();
        let names = feeds.iter().map(|feed| feed.name.clone()).collect();
        let mut fields = Fields::of(self.conn, lead, names)?;
        if !self.query.matches(&fields.folded()) {
            return Ok(false);
        }
        if !feeds.iter().any(|feed| feed.is_subscribed) && !is_saved(self.conn, lead)? {
            return Ok(false);
        }
        if fields.texts.len() > 1 {
            // Which of the two is shown takes longer to find out.
            let Some(article) = whole(self.conn, lead)? else {
                return Ok(false);
            };
            fields.texts = vec![plain_text(&article.blocks)];
            fields.tags = article.tags;
        } else {
            let all = fields.tags.len();
            fields.tags = without_site_wide(self.conn, &ids, fields.tags, &mut self.site_wide)?;
            if fields.tags.len() == all {
                return Ok(true);
            }
        }
        Ok(self.query.matches(&fields.folded()))
    }
}

/// `articles::read`, with `None` also for an article that is damaged.
fn whole(conn: &Connection, id: Uuid) -> Result<Option<Article>, StoreError> {
    match read(conn, id) {
        Err(StoreError::Database(error)) => Ok(readable(Err(error))?),
        article => article,
    }
}

/// Does one step of the indexing that waits. True while more is left.
fn backlog(conn: &mut Connection, time: Duration, limit: u32) -> Result<bool, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let is_left = mending(&tx, || step(&tx, time, limit))?;
    tx.commit()?;
    Ok(is_left)
}

/// Indexes up to `limit` articles, or as many as it can in this time: those that are outdated, and
/// then those that are not in the index, the newest first. True while more are left.
fn step(tx: &Transaction, time: Duration, limit: u32) -> Result<bool, StoreError> {
    // The extra one tells whether more are left.
    let most = i64::from(limit) + 1;
    let mut waiting = ids(
        tx,
        "SELECT article_id FROM search_row WHERE outdated ORDER BY id DESC LIMIT ?1",
        [most],
    )?;
    waiting.extend(ids(
        tx,
        "SELECT id FROM article_card
         WHERE NOT EXISTS (SELECT 1 FROM search_row WHERE article_id = article_card.id)
         ORDER BY sort_date DESC, id DESC
         LIMIT ?1",
        [most - waiting.len() as i64],
    )?);
    // Only now: finding them takes longer the more are indexed, and would leave time for one each.
    let start = Instant::now();
    let mut done = 0;
    for &article in waiting.iter().take(limit as usize) {
        if done > 0 && start.elapsed() >= time {
            break;
        }
        write(tx, article)?;
        done += 1;
    }
    Ok(done < waiting.len())
}

/// Does work that writes to the index. When the index is damaged, empties it and does the work once
/// more: the index can be made again, and must not stop what is saved with it.
fn mending<T>(tx: &Transaction, work: impl Fn() -> Result<T, StoreError>) -> Result<T, StoreError> {
    let work = || {
        let result = work()?;
        // The index keeps back what it was given until the commit, which could then still fail.
        tx.prepare_cached("INSERT INTO search_index (search_index) VALUES ('flush')")?
            .execute([])?;
        Ok(result)
    };
    match work() {
        Err(error) if is_index_damaged(&error) => {
            empty(tx)?;
            work()
        }
        result => result,
    }
}

/// Only for what a virtual table says about its own content. SQLite has another code for damage to
/// the file, which emptying the index would hide.
fn is_index_damaged(error: &StoreError) -> bool {
    let StoreError::Database(error) = error else {
        return false;
    };
    let cause = error.sqlite_error();
    cause.is_some_and(|cause| cause.extended_code.get() == ffi::SQLITE_CORRUPT_VTAB)
}

/// Empties the index. The articles are compared without it until `backlog` has indexed them again.
fn empty(tx: &Transaction) -> Result<(), StoreError> {
    tx.execute_batch(
        "INSERT INTO search_index (search_index) VALUES ('delete-all');
         UPDATE search_row SET outdated = 1 WHERE NOT outdated;",
    )?;
    Ok(())
}

/// Marks the articles of a feed that got another name or title, which they are found by. `backlog`
/// indexes them again: for a large feed that takes seconds, and nobody should wait for it.
pub(super) fn renamed(tx: &Transaction, feed: Uuid) -> Result<(), StoreError> {
    let mut mark = tx.prepare_cached(
        "UPDATE search_row SET outdated = 1 WHERE article_id = ?1 AND NOT outdated",
    )?;
    let sql = "SELECT DISTINCT article_id FROM item WHERE feed_id = ?1";
    for article in ids(tx, sql, [Id(feed)])? {
        mark.execute([Id(merge::lead(tx, article)?)])?;
    }
    Ok(())
}

fn ids(conn: &Connection, sql: &str, params: impl Params) -> rusqlite::Result<Vec<Uuid>> {
    conn.prepare_cached(sql)?
        .query_map(params, |row| Ok(row.get::<_, Id>(0)?.0))?
        .collect()
}

/// Indexes all that could be shown of an article. For one that is no lead, removes it from the index
/// and indexes its lead, which may show its text.
pub(super) fn index(tx: &Transaction, article: Uuid) -> Result<(), StoreError> {
    mending(tx, || write(tx, article))
}

/// `index` without care for damage. It reads no more than it must, because `backlog` calls it for
/// whole libraries.
fn write(tx: &Transaction, article: Uuid) -> Result<(), StoreError> {
    let row = row_of(tx, article)?;
    if let Some(row) = row {
        tx.prepare_cached("DELETE FROM search_index WHERE rowid = ?1")?
            .execute([row])?;
    }
    let lead = merge::lead(tx, article)?;
    if lead != article {
        tx.prepare_cached("DELETE FROM search_row WHERE article_id = ?1")?
            .execute([Id(article)])?;
        return write(tx, lead);
    }
    let names = feeds_of(tx, article)?
        .into_iter()
        .map(|feed| title_of(tx, feed))
        .collect::<rusqlite::Result<_>>()?;
    let row = match row {
        Some(row) => {
            tx.prepare_cached("UPDATE search_row SET outdated = 0 WHERE id = ?1 AND outdated")?
                .execute([row])?;
            row
        }
        None => tx
            .prepare_cached("INSERT INTO search_row (article_id) VALUES (?1) RETURNING id")?
            .query_row([Id(article)], |row| row.get(0))?,
    };
    tx.prepare_cached("INSERT INTO search_index (rowid, text) VALUES (?1, ?2)")?
        .execute(params![
            row,
            index_text(Fields::of(tx, article, names)?.folded())
        ])?;
    Ok(())
}

/// The number of an article in the index, if it has one.
fn row_of(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<i64>> {
    conn.prepare_cached("SELECT id FROM search_row WHERE article_id = ?1")?
        .query_row([Id(article)], |row| row.get(0))
        .optional()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::{fs, thread};

    use super::super::{MAX_JOURNAL, NewItem, Saved};
    use super::*;
    use crate::blocks::{Block, BlockKind, Inline};
    use crate::extract::metadata::Metadata;

    struct Library {
        folder: PathBuf,
        store: Store,
        articles: Vec<Uuid>,
    }

    impl Library {
        fn new(texts: impl IntoIterator<Item = String>) -> Library {
            let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
            fs::create_dir(&folder).unwrap();
            let store = Store::open(&folder.join("test.db")).unwrap();
            let link = "https://a.example/feed".parse().unwrap();
            let feed = store.add_feed(&link, "Feed", None).unwrap();
            let items = texts.into_iter().enumerate().map(|(n, text)| NewItem {
                feed_id: feed,
                item_key: n.to_string(),
                link: None,
                metadata: Metadata::default(),
                tags: vec![],
                blocks: vec![Block {
                    id: 0,
                    kind: BlockKind::Paragraph {
                        text: vec![Inline::Text(text.clone())],
                    },
                }],
                text,
                is_excerpt: false,
                lacks_pictures: false,
                discussion: None,
                points: None,
                origin: None,
            });
            let saved = store.save_items(items.collect(), None).unwrap();
            let articles = saved
                .iter()
                .filter_map(|saved| match saved {
                    Saved::Created(id) => Some(*id),
                    _ => None,
                })
                .collect();
            Library {
                folder,
                store,
                articles,
            }
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn a_search_without_time_goes_on_at_the_last_article_it_checked() {
        let texts = (0..9).map(|n| format!("{} {n}", ["on", "off", "none"][n % 3]));
        let library = Library::new(texts);
        for (query, count) in [("on", 3), ("off", 3), ("none", 3), ("日本", 0)] {
            let query = Query::parse(query).unwrap();
            let (mut found, mut cursor, mut pages) = (HashSet::new(), None, 0);
            loop {
                let page = library.store.search_for(Duration::ZERO, &query, cursor);
                let page = page.unwrap();
                pages += 1;
                assert!(page.items.len() <= 1);
                for item in page.items {
                    assert!(found.insert(item.id));
                }
                cursor = page.next;
                if cursor.is_none() {
                    break;
                }
            }
            assert_eq!(found.len(), count);
            // Only what the index names is checked, and it cannot help with the last one.
            assert_eq!(pages, if count > 0 { 3 } else { 9 });
        }
    }

    #[test]
    fn a_step_without_time_indexes_one_article() {
        let library = Library::new((0..3).map(|n| format!("word {n}")));
        let store = &library.store;
        let feed = store.feeds().unwrap()[0].id;
        store.set_feed_name(feed, Some("Renamed")).unwrap();
        let outdated = || -> i64 {
            let count = "SELECT count(*) FROM search_row WHERE outdated";
            store.conn().query_row(count, [], |row| row.get(0)).unwrap()
        };
        for left in [2, 1, 0] {
            let is_left = store.catch_up_for(Duration::ZERO, 10).unwrap();
            assert_eq!((is_left, outdated()), (left > 0, left));
        }
    }

    #[test]
    fn the_file_of_recent_changes_stays_small() {
        let library = Library::new([]);
        let store = &library.store;
        let write = |bytes: i64| {
            let sql = "INSERT INTO filler VALUES (zeroblob(?1))";
            store.conn().execute(sql, [bytes]).unwrap();
        };
        let size = || {
            fs::metadata(library.folder.join("test.db-wal"))
                .unwrap()
                .len()
        };
        store
            .conn()
            .execute_batch("CREATE TABLE filler (bytes BLOB)")
            .unwrap();
        // While somebody reads, SQLite can only add to it.
        let mut reader = store.counts();
        let reading = reader.transaction().unwrap();
        let count = "SELECT count(*) FROM filler";
        reading.query_row(count, [], |_| Ok(())).unwrap();
        write(3 * MAX_JOURNAL);
        assert!(size() > 3 * MAX_JOURNAL as u64);
        drop(reading);
        for _ in 0..3 {
            write(1);
        }
        assert!(size() <= MAX_JOURNAL as u64, "{}", size());
    }

    /// Runs until something interrupts it, and tells when it started.
    fn endless(conn: &Connection, started: &mpsc::Sender<()>) -> rusqlite::Result<()> {
        let sql =
            "WITH RECURSIVE n (x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT x FROM n";
        let mut statement = conn.prepare(sql)?;
        let mut rows = statement.query([])?;
        let end = Instant::now() + Duration::from_secs(60);
        while rows.next()?.is_some() && Instant::now() < end {
            let _ = started.send(());
        }
        Ok(())
    }

    #[test]
    fn nothing_waits_for_a_search_and_a_newer_one_interrupts_it() {
        let library = Library::new((0..100).map(|n| n.to_string()));
        let store = &library.store;
        let (started, has_started) = mpsc::channel();
        thread::scope(|scope| {
            let first = scope.spawn(move || endless(&store.searches.conn(), &started));
            has_started.recv().unwrap();
            assert!(store.article(library.articles[0]).unwrap().is_some());
            store.mark_read(library.articles[0]).unwrap();
            assert_eq!(store.unread().unwrap().feeds.values().sum::<u32>(), 99);
            assert!(!first.is_finished());

            let page = store.search(&Query::parse("feed").unwrap(), None).unwrap();
            assert_eq!(page.items.len(), 100);
            let error = first.join().unwrap().unwrap_err();
            let code = error.sqlite_error_code();
            assert_eq!(code, Some(ErrorCode::OperationInterrupted));
        });
    }

    /// The interrupt misses a search that waits for its turn, or is between two statements.
    #[test]
    fn a_search_that_is_no_longer_the_newest_ends_by_itself() {
        let library = Library::new((0..9).map(|n| format!("word {n}")));
        let query = Query::parse("word").unwrap();
        let mut conn = library.store.searches.conn();
        let end = Instant::now() + Duration::from_secs(600);
        for checks in 0..9 {
            let left = Cell::new(checks);
            let is_newest = || left.replace(left.get() - 1) > 0;
            let page = find(&mut conn, &query, None, end, &is_newest);
            assert!(matches!(page, Err(StoreError::Superseded)), "{checks}");
        }
    }

    #[test]
    fn a_search_that_was_interrupted_says_that_a_newer_one_took_its_place() {
        let library = Library::new((0..100).map(|n| format!("{n} {}", "é ".repeat(4_000))));
        let store = &library.store;
        let slow = Query::parse("日本").unwrap();
        thread::scope(|scope| {
            let first = scope.spawn(|| {
                // Until the interrupt meets one: a fast computer may be done before.
                let end = Instant::now() + Duration::from_secs(60);
                while Instant::now() < end {
                    if let Err(error) = store.search_for(Duration::from_secs(600), &slow, None) {
                        return Some(error);
                    }
                }
                None
            });
            while !first.is_finished() {
                store.searches.interrupt.interrupt();
                thread::yield_now();
            }
            let error = first.join().unwrap();
            assert!(matches!(error, Some(StoreError::Superseded)), "{error:?}");
        });
    }

    #[test]
    fn the_connections_for_reading_cannot_write() {
        let library = Library::new([]);
        let reader = library.store.searches.conn();
        for conn in [&*reader, &*library.store.counts()] {
            let error = conn.execute("DELETE FROM feed", []).unwrap_err();
            assert_eq!(error.sqlite_error_code(), Some(ErrorCode::ReadOnly));
        }
    }
}
