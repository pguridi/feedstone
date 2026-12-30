//! What the user did with each article.

use std::cmp::Reverse;

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use super::lists::came_back;
use super::{Id, Store, StoreError, Time, merge, or_missing, readable, server_items, versions};
use crate::extract::metadata::{Metadata, date_of};
use crate::sync::protocol::Mark as ServerMark;

/// What was published longer than this before its feed was added is no news.
const NEWS: SignedDuration = SignedDuration::from_hours(7 * 24);

/// When the user did each thing with an article. `None` when they did not, or undid it.
#[derive(Clone, Copy, Default, PartialEq)]
struct State {
    read_at: Option<Timestamp>,
    done_at: Option<Timestamp>,
    saved_at: Option<Timestamp>,
}

impl State {
    /// What a sync server is told. It knows nothing of "done", which is read for it.
    fn has(&self, mark: ServerMark) -> bool {
        match mark {
            ServerMark::Read => self.read_at.is_some() || self.done_at.is_some(),
            ServerMark::Saved => self.saved_at.is_some(),
        }
    }
}

impl Store {
    pub fn mark_read(&self, id: Uuid) -> Result<(), StoreError> {
        self.change_state(id, |state, now| state.read_at = Some(now))
    }

    /// Done articles leave Home but stay stored.
    pub fn set_done(&self, id: Uuid, done: bool) -> Result<(), StoreError> {
        self.change_state(id, |state, now| {
            state.done_at = done.then(|| state.done_at.unwrap_or(now));
        })
    }

    pub fn set_saved(&self, id: Uuid, saved: bool) -> Result<(), StoreError> {
        self.change_state(id, |state, now| {
            state.saved_at = saved.then(|| state.saved_at.unwrap_or(now));
        })
    }

    /// Changes one state and keeps the others. A state that was deleted starts empty.
    fn change_state(
        &self,
        id: Uuid,
        change: impl FnOnce(&mut State, Timestamp),
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Those of a story belong to the article that stands for it.
        let id = merge::lead(&tx, id)?;
        let (before, after) = change_one(&tx, id, true, change)?;
        for mark in ServerMark::ALL {
            let (was_set, is_set) = (before.has(mark), after.has(mark));
            // Opened again: the server may have it as unread since then.
            let is_opened = mark == ServerMark::Read && after.read_at > before.read_at;
            if was_set != is_set || is_opened {
                server_items::changed(&tx, &[id], mark, is_set, was_set != is_set)?;
            }
        }
        Ok(tx.commit()?)
    }
}

/// Reads and then changes the states of an article that stands for its story. `is_by_user` is false for what a sync
/// server says: then nobody saw the text that is shown here.
fn change_one(
    tx: &Transaction,
    id: Uuid,
    is_by_user: bool,
    change: impl FnOnce(&mut State, Timestamp),
) -> Result<(State, State), StoreError> {
    let now = by_hand(Timestamp::now());
    let mut is_damaged = false;
    let before = tx
        .prepare_cached(
            "SELECT read_at, done_at, saved_at
                 FROM article
                 LEFT JOIN item_state ON article_id = article.id AND deleted_at IS NULL
                 WHERE article.id = ?1",
        )?
        .query_row([Id(id)], |row| {
            // A damaged time still tells that the user did it.
            let mut time = |column| -> rusqlite::Result<_> {
                let time = readable(row.get::<_, Option<Time>>(column))?;
                is_damaged |= time.is_none();
                Ok(time.unwrap_or(Some(Time(now))).map(|time| time.0))
            };
            Ok(State {
                read_at: time(0)?,
                done_at: time(1)?,
                saved_at: time(2)?,
            })
        })
        .optional()?
        .ok_or(StoreError::NotFound)?;
    let mut state = before;
    change(&mut state, now);
    if state == before && !is_damaged {
        return Ok((before, state));
    }
    // What is shown depends on whether the story is saved.
    let shown = match before.saved_at.is_some() && state.saved_at.is_none() {
        true => Some(merge::before_not_saved(tx, id)?),
        false => None,
    };
    tx.prepare_cached(
        "INSERT INTO item_state (
                 id, article_id, read_at, done_at, saved_at, updated_at, device_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT id FROM device))
             ON CONFLICT (article_id) DO UPDATE SET
                 read_at = excluded.read_at,
                 done_at = excluded.done_at,
                 saved_at = excluded.saved_at,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 is_old = is_old AND deleted_at IS NULL,
                 deleted_at = NULL",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        Id(id),
        state.read_at.map(Time),
        state.done_at.map(Time),
        state.saved_at.map(Time),
        Time(now)
    ])?;
    // Before the lists change: this is what the user saw.
    let read_at = state.read_at.filter(|_| state.read_at != before.read_at);
    let read_at = read_at.filter(|_| is_by_user);
    let saved_at = state.saved_at.filter(|_| before.saved_at.is_none());
    if read_at.is_some() || saved_at.is_some() {
        versions::mark_shown(tx, id, state.saved_at.is_some(), read_at, saved_at)?;
    }
    if let Some(shown) = shown {
        merge::not_saved(tx, id, shown)?;
    }
    Ok((before, state))
}

/// Sets a mark or takes it away as a sync server says, and gives since when it was set before. `at` is a time to
/// give back to a star. What is done stays done.
pub(super) fn mark_as_there(
    tx: &Transaction,
    lead: Uuid,
    mark: ServerMark,
    is_set: bool,
    at: Option<Timestamp>,
) -> Result<Option<Timestamp>, StoreError> {
    let (before, _) = change_one(tx, lead, false, |state, now| {
        let time = match mark {
            ServerMark::Read => &mut state.read_at,
            ServerMark::Saved => &mut state.saved_at,
        };
        *time = is_set.then(|| time.or(at).unwrap_or(now));
    })?;
    Ok(match mark {
        ServerMark::Read => before.read_at,
        ServerMark::Saved => before.saved_at,
    })
}

/// Whether a story has a mark, as a sync server understands it.
pub(super) fn has_mark(conn: &Connection, lead: Uuid, mark: ServerMark) -> rusqlite::Result<bool> {
    let sql = match mark {
        ServerMark::Read => {
            "SELECT 1 FROM item_state WHERE article_id = ?1 AND deleted_at IS NULL
                 AND (read_at IS NOT NULL OR done_at IS NOT NULL)"
        }
        ServerMark::Saved => {
            "SELECT 1 FROM item_state WHERE article_id = ?1 AND deleted_at IS NULL
                 AND saved_at IS NOT NULL"
        }
    };
    conn.prepare_cached(sql)?.exists([Id(lead)])
}

/// The moment of something that the user does with one article: whole microseconds, which those of
/// `done_all` never are. So `hand_over` can tell the two apart.
fn by_hand(now: Timestamp) -> Timestamp {
    now - SignedDuration::from_nanos((now.subsec_nanosecond() % 1_000).into())
}

/// Tells for each article of a document whether it is no news. Only the first one with articles after
/// the user added the feed has such: a feed may give a false date to each post, and would else never
/// bring news. The newest one is news whatever its date is, or a feed that is rarely written would
/// look empty.
pub(super) fn old_ones(
    conn: &Connection,
    feed: Uuid,
    articles: &[&Metadata],
) -> rusqlite::Result<Vec<bool>> {
    // Missing for a feed from before this was stored.
    let added_at: Option<Time> = conn
        .prepare_cached("SELECT added_at FROM subscription WHERE feed_id = ?1")?
        .query_row([Id(feed)], |row| or_missing(row, 0))
        .optional()?
        .flatten();
    let Some(added_at) = added_at else {
        return Ok(vec![false; articles.len()]);
    };
    let is_first = !conn
        .prepare_cached(
            // The newest ones first, because a feed that is added again may have many old ones.
            "SELECT 1 FROM item JOIN article ON article.id = article_id
             WHERE feed_id = ?1 AND first_seen >= ?2
             ORDER BY article_id DESC",
        )?
        .exists(params![Id(feed), added_at])?;
    let dates: Vec<_> = articles.iter().map(|article| date_of(article)).collect();
    // The first one of several with the same date, or when none has a date: feeds list the newest
    // first.
    let newest = (0..dates.len()).min_by_key(|n| Reverse(dates[*n]));
    let is_late = |date: Option<Timestamp>| date.is_none_or(|date| date < added_at.0 - NEWS);
    let old = dates.iter().enumerate();
    let old = old.map(|(n, date)| is_first && Some(n) != newest && is_late(*date));
    Ok(old.collect())
}

/// Marks a new article as old.
pub(super) fn mark_old(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO item_state (id, article_id, is_old, updated_at, device_id)
         VALUES (?1, ?2, 1, ?3, (SELECT id FROM device))",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        Id(article),
        Time(Timestamp::now())
    ])?;
    Ok(())
}

/// Takes back that an article was read and done, because it became part of a story that the user may
/// not know. What the user saved stays saved.
pub(super) fn reopen(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    came_back(tx, article)?;
    tx.prepare_cached(
        "UPDATE item_state SET
             read_at = NULL, done_at = NULL, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE article_id = ?1 AND deleted_at IS NULL",
    )?
    .execute(params![Id(article), Time(Timestamp::now())])?;
    Ok(())
}

/// Makes an article news when another one, which it is about to replace, was that.
pub(super) fn keep_news(tx: &Transaction, from: Uuid, to: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE item_state SET is_old = 0
         WHERE article_id = ?2 AND is_old AND NOT EXISTS (
             SELECT 1 FROM item_state WHERE article_id = ?1 AND is_old AND deleted_at IS NULL
         )",
    )?
    .execute([Id(from), Id(to)])?;
    Ok(())
}

/// Moves what the user did with an article to the one that stands for it now. The older time of two is
/// kept, but one of `done_all` only when neither was finished by hand, or its Undo would take that back
/// too. That one is old when all that it stands for are by themselves, so the group has to be changed
/// before. What is left of the first one is only whether it is old.
pub(super) fn hand_over(tx: &Transaction, from: Uuid, to: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO item_state (
             id, article_id, read_at, done_at, saved_at, is_old, updated_at, device_id
         )
         SELECT ?1, ?3, min(read_at),
             -- Times have nine digits: see `by_hand`.
             ifnull(min(iif(done_at LIKE '%000Z', done_at, NULL)), min(done_at)),
             min(saved_at),
             NOT EXISTS (
                 SELECT 1 FROM article
                 LEFT JOIN item_state AS own
                     ON own.article_id = article.id AND own.deleted_at IS NULL
                 WHERE (article.id = ?3 OR article.lead_id = ?3) AND NOT ifnull(own.is_old, 0)
             ),
             ?4, (SELECT id FROM device)
         FROM item_state WHERE article_id IN (?2, ?3) AND deleted_at IS NULL
         HAVING count(*) > 0
         ON CONFLICT (article_id) DO UPDATE SET
             read_at = excluded.read_at,
             done_at = excluded.done_at,
             saved_at = excluded.saved_at,
             is_old = excluded.is_old,
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             deleted_at = NULL",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        Id(from),
        Id(to),
        Time(Timestamp::now())
    ])?;
    // So that the images of a saved story stay.
    tx.prepare_cached(
        "INSERT INTO image_use (article_id, key)
         SELECT ?2, key FROM image_use WHERE article_id = ?1
         ON CONFLICT DO NOTHING",
    )?
    .execute([Id(from), Id(to)])?;
    clear(tx, from)
}

/// Saves an article whose lead does not exist, as after damage, when that one was saved. Does nothing
/// for any other. What was read or done stays behind: nobody can tell any more whether it may pass to
/// what is left of the story.
pub(super) fn keep_saved(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO item_state (id, article_id, saved_at, updated_at, device_id)
         SELECT ?1, article.id, saved_at, ?3, (SELECT id FROM device)
         FROM article JOIN item_state ON article_id = lead_id
         WHERE article.id = ?2 AND saved_at IS NOT NULL AND deleted_at IS NULL
             AND NOT EXISTS (SELECT 1 FROM article AS lead WHERE lead.id = article.lead_id)
         ON CONFLICT (article_id) DO UPDATE SET
             read_at = iif(deleted_at IS NULL, read_at, NULL),
             done_at = iif(deleted_at IS NULL, done_at, NULL),
             saved_at = excluded.saved_at,
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             is_old = is_old AND deleted_at IS NULL,
             deleted_at = NULL",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        Id(article),
        Time(Timestamp::now())
    ])?;
    Ok(())
}

/// Takes back all that the user did with an article, because it belongs to another one now.
fn clear(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    came_back(tx, article)?;
    tx.prepare_cached(
        "UPDATE item_state SET
             read_at = NULL, done_at = NULL, saved_at = NULL, updated_at = ?2,
             device_id = (SELECT id FROM device)
         WHERE article_id = ?1 AND deleted_at IS NULL",
    )?
    .execute(params![Id(article), Time(Timestamp::now())])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clock of a Mac gives no finer moments, so this one is fixed.
    #[test]
    fn what_is_done_by_hand_is_at_a_whole_microsecond() {
        for (now, expected) in [
            (
                "2026-12-27T08:00:00.123456789Z",
                "2026-12-27T08:00:00.123456Z",
            ),
            ("2026-12-27T08:00:00.000000001Z", "2026-12-27T08:00:00Z"),
            ("2026-12-27T08:00:00.123456Z", "2026-12-27T08:00:00.123456Z"),
        ] {
            let at = by_hand(now.parse().unwrap());
            assert_eq!(at, expected.parse::<Timestamp>().unwrap());
        }
    }
}
