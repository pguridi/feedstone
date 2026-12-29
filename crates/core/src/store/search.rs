//! The search index and its queries.
//!
//! The index tells which articles have all entries of a query: see `Query::entries`. That is not yet a
//! match, because it does not tell where they are, so each of these articles is compared with the query
//! here. So is each one whose entry is outdated.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rusqlite::{
    Connection, ErrorCode, InterruptHandle, OptionalExtension, Transaction, TransactionBehavior,
    ffi, params,
};
use uuid::Uuid;

use super::articles::{List, cards, feed_of, is_saved, own_metadata, read, read_alone, shown_tags};
use super::feeds::{shown_title, title_of};
use super::home::{start_date, start_id};
use super::merge::Use;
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
/// FTS5 may then take longer than this to join what it wrote.
const MAX_STEP: Duration = Duration::from_millis(20);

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
    /// app left, works out whose pictures so many may show, or indexes some that are new in a group, or whose feed got another name, when all are
    /// merged. True while work is left. To be called at the start, after each refresh, after a feed was
    /// added, renamed or moved to another address, and now and then, because a search or a save that
    /// finds the index damaged leaves all of it to this. A step also ends after `MAX_STEP`, with at
    /// least one article indexed. A `limit` of 50 keeps Home quick.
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
    Ok(Page {
        items,
        next,
        moment: None,
    })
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
         WHERE lead_id IS NULL
             AND (sort_date, article.id) < (coalesce(?1, x''), coalesce(?2, x''))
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
        if if_whole(matcher.is_match(place.id))? == Some(true) {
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

/// All feeds, also those that were removed. Without damaged ones.
fn feeds(conn: &Connection) -> rusqlite::Result<HashMap<Uuid, Feed>> {
    let mut statement = conn.prepare_cached(
        "SELECT feed.id, url, title, name,
             subscription.id IS NOT NULL AND deleted_at IS NULL AS is_subscribed
         FROM feed LEFT JOIN subscription ON feed_id = feed.id",
    )?;
    let feeds = statement.query_map([], |row| {
        let feed = Feed {
            name: shown_title(row)?,
            is_subscribed: row.get("is_subscribed")?,
        };
        Ok((row.get::<_, Id>("id")?.0, feed))
    })?;
    Ok(collect_readable(feeds)?.0.into_iter().collect())
}

/// The words that a story may be found by.
struct Fields {
    /// Titles, the authors and the names of its feeds.
    names: Vec<String>,
    tags: Vec<String>,
    /// Those of each article.
    texts: Vec<Vec<String>>,
}

impl Fields {
    /// All that could count for a story: what each of its articles has from the feed and from the
    /// page, also tags that are site-wide. `feeds` are the names of its feeds.
    fn of(
        conn: &Connection,
        lead: Uuid,
        members: &[Uuid],
        feeds: Vec<String>,
    ) -> rusqlite::Result<Fields> {
        let mut names = names_on_card(conn, lead)?;
        names.extend(feeds);
        let (mut tags, mut texts) = (vec![], vec![]);
        for &member in members {
            // The card of a group has the title of only one.
            if members.len() > 1 {
                names.extend(own_metadata(conn, member)?.title.map(|title| title.value));
            }
            tags.extend(strings(
                conn,
                "SELECT display FROM article_tag WHERE article_id = ?1",
                member,
            )?);
            texts.push(strings(
                conn,
                "SELECT text FROM article_content WHERE article_id = ?1",
                member,
            )?);
        }
        Ok(Fields { names, tags, texts })
    }

    fn folded(&self) -> String {
        let all = self.names.iter().chain(&self.tags);
        let all = all.chain(self.texts.iter().flatten());
        fold_fields(all.map(String::as_str))
    }
}

/// The names of a story that `update_lists` writes: its title and its authors.
pub(super) fn names_on_card(conn: &Connection, lead: Uuid) -> rusqlite::Result<Vec<String>> {
    strings(
        conn,
        "SELECT title FROM article WHERE id = ?1
         UNION ALL SELECT name FROM article_author WHERE article_id = ?1",
        lead,
    )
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
    /// Whether a lead may be shown, and matches: as it is shown, and in a group also with the title and
    /// the text of each other article, as that would be shown alone.
    fn is_match(&mut self, lead: Uuid) -> Result<bool, StoreError> {
        let members = merge::members(self.conn, lead)?;
        let feeds = feeds_of(self.conn, &members)?;
        let feeds: Vec<_> = feeds.iter().filter_map(|id| self.feeds.get(id)).collect();
        let names = feeds.iter().map(|feed| feed.name.clone()).collect();
        let mut fields = Fields::of(self.conn, lead, &members, names)?;
        if !self.query.matches(&fields.folded()) {
            return Ok(false);
        }
        if !feeds.iter().any(|feed| feed.is_subscribed) && !is_saved(self.conn, lead)? {
            return Ok(false);
        }
        let shown = merge::stored_choice(self.conn, lead, &members)?;
        if fields.texts.iter().any(|texts| texts.len() > 1) {
            // Which of the two is shown takes longer to find out.
            let Some(article) = read(self.conn, lead)? else {
                return Ok(false);
            };
            // Not when a group shows a page that its article alone would not, or not all of it.
            let is_as_alone = members.len() == 1 || (shown.how == Use::Own && !article.full_page);
            for (member, texts) in members.iter().zip(&mut fields.texts) {
                if texts.len() < 2 {
                    continue;
                }
                texts.clear();
                if !(is_as_alone && *member == shown.article) {
                    let alone = if_whole(read_alone(self.conn, *member))?.flatten();
                    texts.extend(alone.map(|alone| plain_text(&alone.blocks)));
                }
            }
            fields.texts.push(vec![plain_text(&article.blocks)]);
            fields.tags = displays(article.tags);
        } else {
            let all = fields.tags.len();
            // No list can show an article with damaged tags, and neither does a search.
            fields.tags = displays(shown_tags(self.conn, &shown, &mut self.site_wide)?);
            if fields.tags.len() == all {
                return Ok(true);
            }
        }
        Ok(self.query.matches(&fields.folded()))
    }
}

/// The feeds of the articles of a group.
fn feeds_of(conn: &Connection, members: &[Uuid]) -> rusqlite::Result<Vec<Uuid>> {
    let feeds = members
        .iter()
        .filter_map(|member| feed_of(conn, *member).transpose());
    feeds.collect()
}

fn displays(tags: Vec<PublisherTag>) -> Vec<String> {
    tags.into_iter().map(|tag| tag.display).collect()
}

/// `readable` for what gives a `StoreError`: `None` when an article is damaged, so that it stops no
/// other.
fn if_whole<T>(result: Result<T, StoreError>) -> Result<Option<T>, StoreError> {
    match result {
        Err(StoreError::Database(error)) => Ok(readable(Err(error))?),
        result => result.map(Some),
    }
}

/// Does one step of the indexing that waits. True while more is left.
fn backlog(conn: &mut Connection, time: Duration, limit: u32) -> Result<bool, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let is_left = mending(&tx, || step(&tx, time, limit))?;
    tx.commit()?;
    Ok(is_left)
}

/// Indexes up to `limit` articles that are outdated, or as many as it can in this time. True while
/// more are left. By number, because FTS5 writes each article by itself when the numbers go down.
fn step(tx: &Transaction, time: Duration, limit: u32) -> Result<bool, StoreError> {
    let start = Instant::now();
    // The extra one tells whether more are left.
    let waiting: Vec<(i64, Option<Id>)> = tx
        .prepare_cached(
            "SELECT id, article_id FROM search_row WHERE outdated ORDER BY id LIMIT ?1",
        )?
        .query_map([i64::from(limit) + 1], |row| {
            Ok((row.get(0)?, readable(row.get(1))?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut done = 0;
    for (row, article) in waiting.iter().take(limit as usize) {
        if done > 0 && start.elapsed() >= time {
            break;
        }
        let written = match article {
            Some(Id(article)) => if_whole(write(tx, [*article]))?,
            None => None,
        };
        // A damaged one would wait for ever.
        if written.is_none() {
            mark_done(tx, *row)?;
        }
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
    let mut articles =
        tx.prepare_cached("SELECT DISTINCT article_id FROM item WHERE feed_id = ?1")?;
    let articles = articles.query_map([Id(feed)], |row| row.get(0))?;
    for Id(article) in collect_readable(articles)?.0 {
        if let Some(lead) = readable(merge::lead(tx, article))? {
            mark_lead(tx, lead)?;
        }
    }
    Ok(())
}

/// `index_all` for later: `backlog` does the work, which can take long for many or long stories.
pub(super) fn mark(tx: &Transaction, articles: &BTreeSet<Uuid>) -> Result<(), StoreError> {
    if articles.is_empty() {
        return Ok(());
    }
    mending(tx, || {
        for lead in leads(tx, articles.iter().copied())? {
            mark_lead(tx, lead)?;
        }
        Ok(())
    })
}

/// Does nothing for a lead that does not exist, which only damage can name.
fn mark_lead(tx: &Transaction, lead: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO search_row (article_id, outdated) SELECT id, 1 FROM article WHERE id = ?1
         ON CONFLICT (article_id) DO UPDATE SET outdated = 1 WHERE NOT outdated",
    )?
    .execute([Id(lead)])?;
    Ok(())
}

/// `index_all` for one article.
pub(super) fn index(tx: &Transaction, article: Uuid) -> Result<(), StoreError> {
    index_all(tx, &BTreeSet::from([article]))
}

/// Indexes the stories that these articles belong to, each once by its lead. Takes those that are no
/// lead out of the index.
pub(super) fn index_all(tx: &Transaction, articles: &BTreeSet<Uuid>) -> Result<(), StoreError> {
    if articles.is_empty() {
        return Ok(());
    }
    mending(tx, || write(tx, articles.iter().copied()))
}

/// `index_all` without care for damage.
fn write(tx: &Transaction, articles: impl IntoIterator<Item = Uuid>) -> Result<(), StoreError> {
    for lead in leads(tx, articles)? {
        write_lead(tx, lead)?;
    }
    Ok(())
}

/// The leads of these articles. Takes those that are no lead out of the index.
fn leads(
    tx: &Transaction,
    articles: impl IntoIterator<Item = Uuid>,
) -> rusqlite::Result<BTreeSet<Uuid>> {
    let mut leads = BTreeSet::new();
    for article in articles {
        let lead = merge::lead(tx, article)?;
        leads.insert(lead);
        if lead != article
            && let Some(row) = row_of(tx, article)?
        {
            remove(tx, row)?;
            tx.prepare_cached("DELETE FROM search_row WHERE id = ?1")?
                .execute([row])?;
        }
    }
    Ok(leads)
}

/// Indexes all that a lead could be found by. It reads no more than it must, because `backlog` calls
/// it for whole libraries.
fn write_lead(tx: &Transaction, lead: Uuid) -> Result<(), StoreError> {
    let members = merge::members(tx, lead)?;
    let names = feeds_of(tx, &members)?
        .into_iter()
        .filter_map(|feed| title_of(tx, feed).optional().transpose())
        .collect::<rusqlite::Result<_>>()?;
    let row = match row_of(tx, lead)? {
        Some(row) => {
            remove(tx, row)?;
            mark_done(tx, row)?;
            row
        }
        // Only damage can name a lead that does not exist.
        None if !members.contains(&lead) => return Ok(()),
        None => tx
            .prepare_cached("INSERT INTO search_row (article_id) VALUES (?1) RETURNING id")?
            .query_row([Id(lead)], |row| row.get(0))?,
    };
    let fields = Fields::of(tx, lead, &members, names)?;
    tx.prepare_cached("INSERT INTO search_index (rowid, text) VALUES (?1, ?2)")?
        .execute(params![row, index_text(fields.folded())])?;
    Ok(())
}

fn remove(tx: &Transaction, row: i64) -> rusqlite::Result<()> {
    tx.prepare_cached("DELETE FROM search_index WHERE rowid = ?1")?
        .execute([row])?;
    Ok(())
}

fn mark_done(tx: &Transaction, row: i64) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE search_row SET outdated = 0 WHERE id = ?1 AND outdated")?
        .execute([row])?;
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
                audio: None,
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
            store.unread().unwrap();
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
