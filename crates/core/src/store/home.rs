//! Queries for Home and the saved list.

use std::sync::atomic::Ordering;

use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::types::{Assign, FromSql, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use super::articles::cards;
use super::{ArticleSummary, Id, Store, StoreError, Time, parse, readable};
use crate::home::{Cursor, Home, PAGE, PICKS, Page, Reason, expired_day, is_current};

impl Store {
    /// Home on the user's local day, with the page of `rest` that starts at `cursor`. The first
    /// call of each day picks the daily set.
    pub fn home(
        &self,
        now: Timestamp,
        local_day: Date,
        cursor: Option<Cursor>,
    ) -> Result<Home, StoreError> {
        self.open_home(now, local_day, cursor, 0)
    }

    /// Adds up to 10 picks to the daily set.
    pub fn more_priority(&self, now: Timestamp, local_day: Date) -> Result<Home, StoreError> {
        self.open_home(now, local_day, None, PICKS)
    }

    /// The saved articles, also those that are done or whose feed was removed.
    pub fn saved(&self, cursor: Option<Cursor>) -> Result<Page, StoreError> {
        let (saved, skipped) = cards(
            &self.conn(),
            "SELECT * FROM article_card
             WHERE (sort_date, id) < (coalesce(?1, x''), coalesce(?2, x''))
                 AND id IN (
                     SELECT article_id FROM item_state
                     WHERE saved_at IS NOT NULL AND deleted_at IS NULL
                 )
             ORDER BY sort_date DESC, id DESC",
            params![start_date(cursor), start_id(cursor)],
            PAGE + 1,
        )?;
        self.skipped_articles.store(skipped, Ordering::Relaxed);
        Ok(page(saved))
    }

    fn open_home(
        &self,
        now: Timestamp,
        today: Date,
        cursor: Option<Cursor>,
        more: u32,
    ) -> Result<Home, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        start_day(&tx, now, today)?;
        pick(&tx, now, today, more)?;
        let expired = Day(expired_day(today));
        let (mut priority, skipped) = cards(
            &tx,
            "SELECT * FROM article_card
             WHERE picked_on > ?1 AND on_home
             ORDER BY sort_date DESC, id DESC",
            [&expired],
            u32::MAX,
        )?;
        for card in &mut priority {
            card.reason = Some(Reason::ImportantFeed);
        }
        let (rest, skipped_rest) = cards(
            &tx,
            "SELECT * FROM article_card
             WHERE (sort_date, id) < (coalesce(?1, x''), coalesce(?2, x'')) AND on_home
                 AND (picked_on IS NULL OR picked_on <= ?3)
             ORDER BY sort_date DESC, id DESC",
            params![start_date(cursor), start_id(cursor), expired],
            PAGE + 1,
        )?;
        let can_show_more = !candidates(&tx, 1)?.is_empty();
        tx.commit()?;
        self.skipped_articles
            .store(skipped + skipped_rest, Ordering::Relaxed);
        Ok(Home {
            priority,
            rest: page(rest),
            can_show_more,
        })
    }
}

/// Picks the set of `today`, unless that was done. Unfinished picks of the days before count.
fn start_day(tx: &Transaction, now: Timestamp, today: Date) -> rusqlite::Result<()> {
    let last = tx
        .prepare_cached("SELECT day FROM daily_set WHERE deleted_at IS NULL")?
        .query_row([], |row| row.get(0))
        .optional();
    // A damaged day counts as none.
    let last = readable(last)?.flatten();
    if last.is_some_and(|Day(day)| is_current(day, today)) {
        return Ok(());
    }
    // Picks of later days come from a wrong clock. They are free to be picked again.
    tx.prepare_cached(
        "UPDATE daily_pick SET
             deleted_at = ?1, updated_at = ?1, device_id = (SELECT id FROM device)
         WHERE day > ?2 AND deleted_at IS NULL",
    )?
    .execute(params![Time(now), Day(today)])?;
    let kept: u32 = tx
        .prepare_cached("SELECT count(*) FROM article_card WHERE picked_on > ?1 AND on_home")?
        .query_row([Day(expired_day(today))], |row| row.get(0))?;
    let added = pick(tx, now, today, PICKS.saturating_sub(kept))?;
    // An empty set does not count, so the first important feed fills it at once.
    if kept + added > 0 {
        tx.prepare_cached(
            "INSERT INTO daily_set (id, day, updated_at, device_id)
             VALUES (?1, ?2, ?3, (SELECT id FROM device))
             ON CONFLICT (only_row) DO UPDATE SET
                 day = excluded.day,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL",
        )?
        .execute(params![Id(Uuid::now_v7()), Day(today), Time(now)])?;
    }
    Ok(())
}

/// Adds up to `count` picks to the set of `today`, and returns how many there were.
fn pick(tx: &Transaction, now: Timestamp, today: Date, count: u32) -> rusqlite::Result<u32> {
    let mut add = tx.prepare_cached(
        "INSERT INTO daily_pick (id, article_id, day, updated_at, device_id)
         VALUES (?1, ?2, ?3, ?4, (SELECT id FROM device))
         ON CONFLICT (article_id) DO UPDATE SET
             day = excluded.day,
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             deleted_at = NULL",
    )?;
    let mut added = 0;
    for article in candidates(tx, count)? {
        add.execute(params![Id(Uuid::now_v7()), article, Day(today), Time(now)])?;
        added += 1;
    }
    Ok(added)
}

/// The newest articles that could be picked.
fn candidates(conn: &Connection, count: u32) -> rusqlite::Result<Vec<Id>> {
    // Without this check, every article would be read to find none.
    let any_important: bool = conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM subscription WHERE important AND deleted_at IS NULL)",
        )?
        .query_row([], |row| row.get(0))?;
    if !any_important {
        return Ok(vec![]);
    }
    conn.prepare_cached(
        "SELECT id FROM article_card
         WHERE NOT done AND picked_on IS NULL
             AND EXISTS (
                 SELECT 1 FROM item JOIN subscription USING (feed_id)
                 WHERE item.article_id = article_card.id AND important AND deleted_at IS NULL
             )
         ORDER BY sort_date DESC, id DESC
         LIMIT ?1",
    )?
    .query_map([count], |row| row.get(0))?
    .collect()
}

/// The first parameters of a paged query. Without a cursor they are `NULL`, for which the queries
/// use a blob: SQLite sorts it after every text, so that even damaged dates come before it.
fn start_date(cursor: Option<Cursor>) -> Option<Time> {
    cursor.map(|cursor| Time(cursor.sort_date))
}

fn start_id(cursor: Option<Cursor>) -> Option<Id> {
    cursor.map(|cursor| Id(cursor.id))
}

/// Makes a page of up to `PAGE + 1` articles. The extra one tells that there is a next page.
fn page(mut items: Vec<ArticleSummary>) -> Page {
    let has_next = items.len() > PAGE as usize;
    items.truncate(PAGE as usize);
    let last = items.last().filter(|_| has_next);
    let next = last.map(|last| Cursor {
        sort_date: last.sort_date,
        id: last.id,
    });
    Page { items, next }
}

/// A date as text, which sorts by time.
struct Day(Date);

impl ToSql for Day {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        self.0.to_string().to_sql(to)
    }
}

impl FromSql for Day {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        parse(value).map(Day)
    }
}
