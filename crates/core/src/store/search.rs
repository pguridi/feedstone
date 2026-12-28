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
    TransactionBehavior, params,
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
    /// seconds a search gives what it has, and the next page goes on from there.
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
        let page = find(&mut conn, query, cursor, end, &|| {
            *self.searches.newest() == number
        });
        match page {
            Err(StoreError::Database(error))
                if error.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) =>
            {
                Err(StoreError::Superseded)
            }
            page => page,
        }
    }

    /// Does a part of the work that waits: merges up to `limit` articles that an older version of the
    /// app left, or indexes them, and those of renamed feeds, when all are merged. True while work is
    /// left. To be called at the start, and after a feed was added or renamed.
    pub fn catch_up(&self, limit: u32) -> Result<bool, StoreError> {
        let mut conn = self.conn();
        Ok(merge::backlog(&mut conn, limit)? || backlog(&mut conn, limit)?)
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

/// Indexes up to `limit` articles: those that are outdated, and then those that are not in the index,
/// the newest first. True while more are left.
fn backlog(conn: &mut Connection, limit: u32) -> Result<bool, StoreError> {
    // The extra one tells whether more are left.
    let most = i64::from(limit) + 1;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut waiting = ids(
        &tx,
        "SELECT article_id FROM search_row WHERE outdated ORDER BY id DESC LIMIT ?1",
        [most],
    )?;
    waiting.extend(ids(
        &tx,
        "SELECT id FROM article_card
         WHERE NOT EXISTS (SELECT 1 FROM search_row WHERE article_id = article_card.id)
         ORDER BY sort_date DESC, id DESC
         LIMIT ?1",
        [most - waiting.len() as i64],
    )?);
    for &article in waiting.iter().take(limit as usize) {
        index(&tx, article)?;
    }
    tx.commit()?;
    Ok(waiting.len() > limit as usize)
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
/// It reads no more than it must, because `backlog` calls it for whole libraries.
pub(super) fn index(tx: &Transaction, article: Uuid) -> Result<(), StoreError> {
    let row = row_of(tx, article)?;
    if let Some(row) = row {
        tx.prepare_cached("DELETE FROM search_index WHERE rowid = ?1")?
            .execute([row])?;
    }
    let lead = merge::lead(tx, article)?;
    if lead != article {
        tx.prepare_cached("DELETE FROM search_row WHERE article_id = ?1")?
            .execute([Id(article)])?;
        return index(tx, lead);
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
    use std::path::PathBuf;
    use std::{fs, thread};

    use super::super::{NewItem, Saved};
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
    fn nothing_waits_for_a_search_and_a_newer_one_ends_it() {
        // Slow enough that the first search is still running at the end.
        let library = Library::new((0..100).map(|n| format!("{n} {}", "é ".repeat(8_000))));
        let store = &library.store;
        let endless = Query::parse("日本").unwrap();
        let other = Query::parse("feed").unwrap();
        let search = |query| store.search_for(Duration::from_secs(600), query, None);
        thread::scope(|scope| {
            let first = scope.spawn(|| search(&endless));
            while *store.searches.newest() == 0 || store.searches.conn.try_lock().is_ok() {
                thread::yield_now();
            }
            assert!(store.article(library.articles[0]).unwrap().is_some());
            store.mark_read(library.articles[0]).unwrap();
            assert_eq!(store.unread().unwrap().feeds.values().sum::<u32>(), 99);
            assert!(!first.is_finished());

            assert_eq!(search(&other).unwrap().items.len(), 100);
            assert!(matches!(first.join().unwrap(), Err(StoreError::Superseded)));
        });
    }

    #[test]
    fn the_connection_for_searches_cannot_write() {
        let library = Library::new([]);
        let reader = library.store.searches.conn();
        for conn in [&*reader, &*library.store.counts()] {
            assert!(conn.execute("DELETE FROM feed", []).is_err());
        }
    }
}
