//! The list of a folder or a feed.

use std::collections::HashSet;
use std::sync::atomic::Ordering;

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, Rows, TransactionBehavior, params};
use uuid::Uuid;

use super::address::is_followed;
use super::articles::{ArticleSummary, List, cards, feeds_of};
use super::forest::Forest;
use super::home::{start_date, start_id};
use super::{Id, Json, Store, StoreError, Time, readable, server_items};
use crate::home::{Cursor, Moment, PAGE, Page};

/// How many articles that are not done are looked at before the feeds are. Nearly every list fills its
/// page from these.
const WALK: usize = 2_000;

/// Numbers each article that comes into a list: a new one, one that joins or leaves a story, one
/// that an edit led elsewhere (see 009), one that another address of its feed had, and all of a feed
/// that got a place in a folder, stands in a folder that was moved, or was removed and is back.
/// `came_back` adds those that were done. Only the newest number is kept. In memory, so only for as
/// long as the store is open.
const WATCH: &str = "
    CREATE TEMP TABLE arrival (
        number     INTEGER PRIMARY KEY,
        article_id BLOB NOT NULL
    ) STRICT;
    CREATE INDEX temp.arrival_by_article ON arrival (article_id, number);
    CREATE TEMP TRIGGER only_the_newest AFTER INSERT ON arrival BEGIN
        DELETE FROM arrival WHERE article_id = new.article_id AND number < new.number;
    END;
    CREATE TEMP TRIGGER article_came AFTER INSERT ON main.article BEGIN
        INSERT INTO arrival (article_id) VALUES (new.id);
    END;
    CREATE TEMP TRIGGER article_joined AFTER UPDATE OF lead_id ON main.article
    WHEN new.lead_id IS NOT old.lead_id BEGIN
        INSERT INTO arrival (article_id) VALUES (new.id);
    END;
    CREATE TEMP TRIGGER article_edited AFTER UPDATE OF page_key ON main.article
    WHEN new.page_key IS NOT old.page_key AND ltrim(new.page_key, '?') LIKE '!%' BEGIN
        INSERT INTO arrival (article_id) VALUES (new.id);
    END;
    CREATE TEMP TRIGGER article_moved AFTER UPDATE OF feed_id ON main.item
    WHEN new.feed_id IS NOT old.feed_id BEGIN
        INSERT INTO arrival (article_id) VALUES (new.article_id);
    END;
    CREATE TEMP TRIGGER feed_placed AFTER INSERT ON main.folder_feed
    WHEN new.deleted_at IS NULL BEGIN
        INSERT INTO arrival (article_id) SELECT article_id FROM item WHERE feed_id = new.feed_id;
    END;
    CREATE TEMP TRIGGER feed_replaced
    AFTER UPDATE OF folder_id, feed_id, deleted_at ON main.folder_feed
    WHEN new.deleted_at IS NULL AND (
        old.deleted_at IS NOT NULL
        OR new.folder_id IS NOT old.folder_id OR new.feed_id IS NOT old.feed_id
    ) BEGIN
        INSERT INTO arrival (article_id) SELECT article_id FROM item WHERE feed_id = new.feed_id;
    END;
    CREATE TEMP TRIGGER feed_restored AFTER UPDATE OF deleted_at ON main.subscription
    WHEN new.deleted_at IS NULL AND old.deleted_at IS NOT NULL BEGIN
        INSERT INTO arrival (article_id) SELECT article_id FROM item WHERE feed_id = new.feed_id;
    END;
    CREATE TEMP TRIGGER folder_moved AFTER UPDATE OF parent_id ON main.folder
    WHEN new.parent_id IS NOT old.parent_id BEGIN
        INSERT INTO arrival (article_id)
            WITH RECURSIVE inside (id) AS (
                VALUES (new.id)
                UNION
                SELECT folder.id FROM folder JOIN inside ON folder.parent_id = inside.id
            )
            SELECT article_id FROM item WHERE feed_id IN (
                SELECT feed_id FROM folder_feed WHERE folder_id IN inside AND deleted_at IS NULL
            );
    END;";

/// Starts to number what comes into the lists through this connection, which is the one that writes.
pub(super) fn watch(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.execute_batch(WATCH)
}

/// Numbers a story that is done and about to be open again, though the user did not open it in its
/// list. To be called before that.
pub(super) fn came_back(conn: &Connection, article: Uuid) -> rusqlite::Result<()> {
    conn.prepare_cached(
        "INSERT INTO arrival (article_id)
         SELECT id FROM article WHERE (id = ?1 OR lead_id = ?1) AND EXISTS (
             SELECT 1 FROM item_state
             WHERE article_id = ?1 AND done_at IS NOT NULL AND deleted_at IS NULL
         )",
    )?
    .execute([Id(article)])?;
    Ok(())
}

/// What a list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListId {
    /// With the folders inside it.
    Folder(Uuid),
    Feed(Uuid),
}

impl Store {
    /// One page of a list, newest first and without what is done. Damaged articles are left out, so it
    /// may have fewer than `PAGE` and still a next page: see `skipped`.
    pub fn articles_in(&self, list: ListId, cursor: Option<Cursor>) -> Result<Page, StoreError> {
        let conn = self.conn();
        let feeds = feeds_in(&conn, list)?;
        let moment = match cursor {
            None => Some(now(&conn)?),
            Some(_) => None,
        };
        // The extra one tells that there is a next page.
        let most = PAGE as usize + 1;
        let found = match walk(&conn, &feeds, cursor, most)? {
            Some(found) => found,
            None => from_feeds(&conn, &feeds, None, cursor, most)?,
        };
        let (page, skipped) = page_of(&conn, found)?;
        self.skipped_articles.store(skipped, Ordering::Relaxed);
        Ok(Page { moment, ..page })
    }

    /// Marks all that is in a list as done at one time, which `undo_done_all` takes back. Also tells
    /// how many articles that were. What came into the list after `seen` stays open, because the user
    /// did not see it. `None` is for a list that was not shown: all that it has now.
    ///
    /// Known limit: `seen` only knows what came through this store, so not what a second copy of the
    /// app wrote.
    pub fn done_all(
        &self,
        list: ListId,
        seen: Option<Moment>,
    ) -> Result<(Timestamp, u32), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let found = from_feeds(&tx, &feeds_in(&tx, list)?, seen, None, usize::MAX)?;
        // Not what is too damaged to be shown: nobody finished that.
        let found = cards_of(&tx, &found)?.0;
        let at = unused_moment(&tx, Timestamp::now())?;
        for article in &found {
            // As in `change_state`: a state that was deleted starts empty.
            tx.prepare_cached(
                "INSERT INTO item_state (id, article_id, done_at, updated_at, device_id)
                 VALUES (?1, ?2, ?3, ?3, (SELECT id FROM device))
                 ON CONFLICT (article_id) DO UPDATE SET
                     read_at = iif(deleted_at IS NULL, read_at, NULL),
                     saved_at = iif(deleted_at IS NULL, saved_at, NULL),
                     is_old = is_old AND deleted_at IS NULL,
                     done_at = excluded.done_at,
                     updated_at = excluded.updated_at,
                     device_id = excluded.device_id,
                     deleted_at = NULL",
            )?
            .execute(params![Id(Uuid::now_v7()), Id(article.id), Time(at)])?;
        }
        server_items::done_together(&tx, at, true)?;
        tx.commit()?;
        Ok((at, found.len() as u32))
    }

    /// Takes back what `done_all` did at this moment, except where the user changed it since.
    pub fn undo_done_all(&self, at: Timestamp) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Like `came_back`, for all of them at once.
        tx.execute(
            "INSERT INTO arrival (article_id)
             SELECT article_id FROM item_state WHERE done_at = ?1 AND deleted_at IS NULL
             UNION ALL
             SELECT article.id FROM item_state JOIN article ON lead_id = article_id
             WHERE done_at = ?1 AND deleted_at IS NULL",
            [Time(at)],
        )?;
        server_items::done_together(&tx, at, false)?;
        tx.execute(
            "UPDATE item_state SET
                 done_at = NULL, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE done_at = ?1 AND deleted_at IS NULL",
            params![Time(at), Time(Timestamp::now())],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// The feeds of a list. A feed that was removed has none.
fn feeds_in(conn: &Connection, list: ListId) -> Result<HashSet<Uuid>, StoreError> {
    match list {
        ListId::Folder(id) => Forest::load(conn)?.feeds_in(id),
        ListId::Feed(id) if is_followed(conn, id)? => Ok(HashSet::from([id])),
        ListId::Feed(_) => Err(StoreError::NotFound),
    }
}

/// The next articles of these feeds, from the newest ones of all feeds. `None` when those were not
/// enough to know.
fn walk(
    conn: &Connection,
    feeds: &HashSet<Uuid>,
    cursor: Option<Cursor>,
    most: usize,
) -> rusqlite::Result<Option<Vec<Cursor>>> {
    let mut statement = conn.prepare_cached(
        "SELECT sort_date, id FROM article
         WHERE lead_id IS NULL AND (sort_date, id) < (coalesce(?1, x''), coalesce(?2, x''))
             AND NOT EXISTS (
                 SELECT 1 FROM item_state
                 WHERE article_id = article.id AND done_at IS NOT NULL AND deleted_at IS NULL
             )
         ORDER BY sort_date DESC, id DESC",
    )?;
    let mut rows = statement.query(params![start_date(cursor), start_id(cursor)])?;
    let mut found = vec![];
    for _ in 0..WALK {
        let Some(row) = rows.next()? else {
            return Ok(Some(found));
        };
        let Some(place) = place(row)? else { continue };
        if feeds_of(conn, place.id)?
            .iter()
            .any(|feed| feeds.contains(feed))
        {
            found.push(place);
            if found.len() == most {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

/// The moment of a list that is read now.
fn now(conn: &Connection) -> rusqlite::Result<Moment> {
    conn.prepare_cached("SELECT ifnull(max(number), 0) FROM arrival")?
        .query_row([], |row| row.get(0).map(Moment))
}

/// The next articles of these feeds, from all that the feeds have. With `seen`, only stories that one
/// of these feeds had in the list by then. One query together with the cards would take many times as
/// long.
fn from_feeds(
    conn: &Connection,
    feeds: &HashSet<Uuid>,
    seen: Option<Moment>,
    cursor: Option<Cursor>,
    most: usize,
) -> rusqlite::Result<Vec<Cursor>> {
    // `CROSS JOIN` keeps SQLite from reading every article there is.
    let mut statement = conn.prepare_cached(
        "SELECT sort_date, id FROM article
         WHERE id IN (
                 SELECT ifnull(member.lead_id, member.id)
                 FROM json_each(?3) AS feed
                 CROSS JOIN item ON item.feed_id = unhex(feed.value)
                 CROSS JOIN article AS member ON member.id = item.article_id
                 WHERE ?4 IS NULL OR NOT EXISTS (
                     SELECT 1 FROM arrival WHERE article_id = member.id AND number > ?4
                 )
             )
             AND (sort_date, id) < (coalesce(?1, x''), coalesce(?2, x''))
             AND NOT EXISTS (
                 SELECT 1 FROM item_state
                 WHERE article_id = article.id AND done_at IS NOT NULL AND deleted_at IS NULL
             )
         ORDER BY sort_date DESC, id DESC",
    )?;
    let feeds: Vec<_> = feeds.iter().map(|feed| feed.simple().to_string()).collect();
    let seen = seen.map(|Moment(number)| number);
    let mut rows = statement.query(params![
        start_date(cursor),
        start_id(cursor),
        Json(feeds),
        seen
    ])?;
    places(&mut rows, most)
}

/// The page with the first `PAGE` of these articles. One more tells that there is a next page. Also counts the
/// damaged ones.
pub(super) fn page_of(
    conn: &Connection,
    mut found: Vec<Cursor>,
) -> rusqlite::Result<(Page, usize)> {
    let has_next = found.len() > PAGE as usize;
    found.truncate(PAGE as usize);
    let next = found.last().filter(|_| has_next).copied();
    let (items, skipped) = cards_of(conn, &found)?;
    let page = Page {
        items,
        next,
        moment: None,
    };
    Ok((page, skipped))
}

/// The next places from a query, without those that are damaged.
pub(super) fn places(rows: &mut Rows, most: usize) -> rusqlite::Result<Vec<Cursor>> {
    let mut found = vec![];
    while found.len() < most
        && let Some(row) = rows.next()?
    {
        found.extend(place(row)?);
    }
    Ok(found)
}

/// What a list shows of these articles, and how many are too damaged for that. Without the columns of
/// the view that only Home needs, which take long for many.
fn cards_of(conn: &Connection, found: &[Cursor]) -> rusqlite::Result<(Vec<ArticleSummary>, usize)> {
    let ids = found.iter().map(|place| place.id.simple().to_string());
    cards(
        conn,
        "SELECT id, title, site, author, sort_date, read, saved, done, icon, thumbnail
         FROM article_card
         WHERE id IN (SELECT unhex(value) FROM json_each(?1))
         ORDER BY sort_date DESC, id DESC",
        [Json(ids.collect::<Vec<_>>())],
        u32::MAX,
        List::Other,
    )
}

/// The place of an article in a list. One with a damaged date has none.
fn place(row: &rusqlite::Row) -> rusqlite::Result<Option<Cursor>> {
    readable(row.get(0).and_then(|Time(sort_date)| {
        let Id(id) = row.get(1)?;
        Ok(Cursor { sort_date, id })
    }))
}

/// About `now`, but no moment at which anything else was done or will be: clocks stand still for up to
/// 16 ms, and count in steps of 100 ns or more on Windows and macOS. Never a whole microsecond.
fn unused_moment(conn: &Connection, now: Timestamp) -> rusqlite::Result<Timestamp> {
    let step = SignedDuration::from_nanos(1);
    let mut at = now - SignedDuration::from_nanos((now.subsec_nanosecond() % 1_000).into()) + step;
    let mut statement = conn.prepare_cached("SELECT 1 FROM item_state WHERE done_at = ?1")?;
    while at.subsec_nanosecond() % 1_000 == 0 || statement.exists([Time(at)])? {
        at += step;
    }
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::super::TestStore;
    use super::*;

    /// A feed that is moved many times must not fill the memory.
    #[test]
    fn an_article_has_one_number() {
        let store = TestStore::new();
        let link = "https://a.example/feed".parse().unwrap();
        let feed = store.add_feed(&link, "A", None).unwrap();
        let ids = [(); 2].map(|()| {
            let (conn, id) = (store.conn(), Uuid::now_v7());
            let sql = "INSERT INTO article (id, first_seen, sort_date) VALUES (?1, '', '')";
            conn.execute(sql, [Id(id)]).unwrap();
            let sql = "INSERT INTO item (feed_id, item_key, article_id, fingerprint)
                VALUES (?1, hex(?2), ?2, 0)";
            conn.execute(sql, [Id(feed), Id(id)]).unwrap();
            id
        });
        let numbers = || {
            let conn = store.conn();
            let mut statement = conn
                .prepare("SELECT article_id, number FROM arrival ORDER BY number")
                .unwrap();
            let rows = statement.query_map([], |row| Ok((row.get::<_, Id>(0)?.0, row.get(1)?)));
            let rows: Vec<(Uuid, i64)> = rows.unwrap().map(Result::unwrap).collect();
            assert_eq!(rows.len(), 2);
            assert_eq!(now(&conn).unwrap(), Moment(rows[1].1));
            rows
        };
        let folders = ["F", "G"].map(|name| store.create_folder(None, name).unwrap());
        let mut last = numbers();
        for folder in folders.iter().cycle().take(6) {
            store.move_node(feed, Some(*folder), None).unwrap();
            let next = numbers();
            assert!(next[0].1 > last[1].1, "both are newer: {last:?} {next:?}");
            last = next;
        }
        // Only the newest number counts, also for one that came first.
        store.set_done(ids[0], true).unwrap();
        came_back(&store.conn(), ids[0]).unwrap();
        assert_eq!(numbers()[1].0, ids[0]);
    }

    /// The clock of a Mac is too fine to give the same moment twice, so it stands still here.
    #[test]
    fn a_moment_is_used_once() {
        let store = TestStore::new();
        let conn = store.conn();
        conn.pragma_update(None, "foreign_keys", false).unwrap();
        for now in [
            "2026-12-28T10:00:00.1234567Z",
            "2026-12-28T10:00:00.123456Z",
        ] {
            let now = now.parse().unwrap();
            let moments = [(); 3].map(|()| {
                let at = unused_moment(&conn, now).unwrap();
                let sql = "INSERT INTO item_state (id, article_id, done_at, updated_at, device_id)
                    VALUES (?1, ?1, ?2, ?2, x'')";
                conn.execute(sql, params![Id(Uuid::now_v7()), Time(at)])
                    .unwrap();
                at.subsec_nanosecond()
            });
            let first = moments[0];
            assert!(first > 123_456_000 && first < 123_456_010, "{first}");
            assert_eq!(moments, [first, first + 1, first + 2]);
        }
    }

    /// Undo tells by this what was finished by hand, so not even a thousand in one step of a clock may
    /// give whole microseconds.
    #[test]
    fn a_moment_is_never_a_whole_microsecond() {
        let store = TestStore::new();
        let conn = store.conn();
        conn.pragma_update(None, "foreign_keys", false).unwrap();
        let now = "2026-12-28T10:00:00.123456Z".parse().unwrap();
        // All that are left before the next one.
        conn.execute_batch(
            "INSERT INTO item_state (id, article_id, done_at, updated_at, device_id)
             WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < 999)
             SELECT CAST(printf('%016d', n) AS BLOB), CAST(printf('%016d', n) AS BLOB),
                 printf('2026-12-28T10:00:00.123456%03dZ', n), '', x''
             FROM n;",
        )
        .unwrap();
        let at = unused_moment(&conn, now).unwrap();
        assert_eq!(at.subsec_nanosecond(), 123_457_001);
    }
}
