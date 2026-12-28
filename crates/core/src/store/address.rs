//! Two addresses of one feed.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::feeds::address;
use super::{Id, Store, StoreError, Time, search};
use crate::fetch::is_web;

impl Store {
    /// The feed answered from another spelling of its address. Gives the feed that has it now: this
    /// one, or one that the user follows too, which gets all that this one has: see `merge`.
    pub fn settle_address(&self, id: Uuid, answered: &Url) -> Result<Uuid, StoreError> {
        let mut conn = self.conn();
        // Nearly every feed answers from its own address, so this is asked before a transaction.
        let own = address(&conn, id)?.ok_or(StoreError::NotFound)?;
        let Some(url) = other_spelling(&own, answered) else {
            return Ok(id);
        };
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !is_followed(&tx, id)? {
            return Ok(id);
        }
        let other = tx
            .query_row(
                "SELECT id FROM feed WHERE url = ?1",
                [url.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let settled = match other {
            Some(Id(other)) if is_followed(&tx, other)? => {
                merge(&tx, id, other)?;
                other
            }
            // A feed that was removed gives its address away: the articles, and what the user read,
            // are with this one.
            Some(Id(other)) => {
                swap_addresses(&tx, id, other)?;
                id
            }
            None => {
                set_address(&tx, id, url.as_str())?;
                id
            }
        };
        tx.commit()?;
        Ok(settled)
    }

    /// The address to subscribe to when a link was answered from this one. The other spelling, unless
    /// only the link itself is known: then that feed is taken, and its address settled afterwards.
    pub(crate) fn address_to_add(&self, link: &Url, answered: &Url) -> Result<Url, StoreError> {
        let Some(other) = other_spelling(link, answered) else {
            return Ok(link.clone());
        };
        let conn = self.conn();
        let mut known = conn.prepare_cached("SELECT 1 FROM feed WHERE url = ?1")?;
        let is_old = !known.exists([other.as_str()])? && known.exists([link.as_str()])?;
        Ok(if is_old { link.clone() } else { other })
    }
}

/// The address that answered, with the login of the feed's own, when it is another spelling of it:
/// they may differ in one last slash, and by https in place of http, with their usual ports. The
/// site itself redirected from one to the other, so both are the same feed.
fn other_spelling(feed: &Url, answered: &Url) -> Option<Url> {
    let is_less_safe = (feed.scheme(), answered.scheme()) == ("https", "http");
    if !is_spelling_of(answered, feed) || is_less_safe || feed.fragment() != answered.fragment() {
        return None;
    }
    let mut url = answered.clone();
    // These fail only for links without a host.
    let _ = url.set_username(feed.username());
    let _ = url.set_password(feed.password());
    (url != *feed).then_some(url)
}

fn same_path(a: &Url, b: &Url) -> bool {
    let (a, b) = (a.path(), b.path());
    a == b || a.strip_suffix('/') == Some(b) || b.strip_suffix('/') == Some(a)
}

/// Whether a link is only the address of the feed itself, which may hold a token, in any spelling
/// that the feed can have had before: see `other_spelling`. The login and the fragment do not matter.
pub(crate) fn is_spelling_of(link: &Url, feed: &Url) -> bool {
    // `Url` leaves out a port that is the usual one.
    let same_scheme =
        link.scheme() == feed.scheme() || (link.port().is_none() && is_web(link) && is_web(feed));
    let same_server = link.host() == feed.host() && link.port() == feed.port() && same_scheme;
    same_server && same_path(link, feed) && link.query() == feed.query()
}

fn is_followed(tx: &Transaction, feed: Uuid) -> rusqlite::Result<bool> {
    let sql = "SELECT 1 FROM subscription WHERE feed_id = ?1 AND deleted_at IS NULL";
    tx.prepare_cached(sql)?.exists([Id(feed)])
}

fn set_address(tx: &Transaction, feed: Uuid, url: &str) -> rusqlite::Result<usize> {
    tx.prepare_cached("UPDATE feed SET url = ?2 WHERE id = ?1")?
        .execute(params![Id(feed), url])
}

fn swap_addresses(tx: &Transaction, feed: Uuid, other: Uuid) -> rusqlite::Result<()> {
    let url = |feed: Uuid| {
        let sql = "SELECT url FROM feed WHERE id = ?1";
        tx.query_row(sql, [Id(feed)], |row| row.get::<_, String>(0))
    };
    let (own, others) = (url(feed)?, url(other)?);
    // No two feeds have the same one, not even in between.
    set_address(tx, other, &format!("swap:{other}"))?;
    set_address(tx, feed, &others)?;
    set_address(tx, other, &own)?;
    Ok(())
}

/// Gives `other` what `feed` has, and unsubscribes from `feed`. What was chosen for `other` stays.
/// What never was comes from `feed`, and one of the two is enough for "important", "private" and
/// "full page".
fn merge(tx: &Transaction, feed: Uuid, other: Uuid) -> Result<(), StoreError> {
    let now = Time(Timestamp::now());
    // With two values, `max` and `min` are null when one of them is. Without `added_at`, a feed is
    // from before that was stored.
    tx.execute(
        "UPDATE subscription AS new SET
             name = coalesce(new.name, old.name),
             check_interval = coalesce(new.check_interval, old.check_interval),
             private = coalesce(max(new.private, old.private), new.private, old.private),
             full_page = max(new.full_page, old.full_page),
             important = max(new.important, old.important),
             added_at = min(new.added_at, old.added_at),
             updated_at = ?3,
             device_id = (SELECT id FROM device)
         FROM (SELECT * FROM subscription WHERE feed_id = ?1) AS old
         WHERE new.feed_id = ?2",
        params![Id(feed), Id(other), now],
    )?;
    // It is on the same host, so without the permission it could not be reached at all.
    tx.execute(
        "INSERT OR IGNORE INTO allowed_host (feed_id, host, port)
         SELECT ?2, host, port FROM allowed_host WHERE feed_id = ?1",
        params![Id(feed), Id(other)],
    )?;
    move_places(tx, feed, other, &now)?;
    move_articles(tx, feed, other, &now)?;
    tx.execute(
        "UPDATE subscription SET
             deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1",
        params![Id(feed), now],
    )?;
    search::renamed(tx, other)?;
    Ok(())
}

/// Moves the articles, with what the user did to them. Where `other` has the same story, its article
/// gets that instead, and the old one stays behind: it may be saved, with a page that is gone.
///
/// The same story has the same key or link, and also the same title or link, because a feed can use
/// an ID again, or give all its items one link.
fn move_articles(tx: &Transaction, feed: Uuid, other: Uuid, now: &Time) -> rusqlite::Result<()> {
    // All are compared before any moves.
    let items: Vec<(i64, Id, Option<Id>)> = tx
        .prepare(
            // Two searches, because with an `OR` SQLite reads the whole feed for each item.
            "SELECT id, article_id, (
                 SELECT article_id FROM (
                     SELECT new.id, new.article_id FROM item AS new
                     WHERE new.feed_id = ?2 AND new.item_key = old.item_key AND (
                         new.title_key IS old.title_key
                         OR new.normalized_link IS old.normalized_link
                     )
                     UNION ALL
                     SELECT new.id, new.article_id FROM item AS new
                     WHERE new.feed_id = ?2 AND new.normalized_link = old.normalized_link
                         AND new.title_key IS old.title_key
                 )
                 ORDER BY id DESC
                 LIMIT 1
             )
             FROM item AS old WHERE feed_id = ?1",
        )?
        .query_map(params![Id(feed), Id(other)], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut move_item = tx.prepare("UPDATE item SET feed_id = ?2 WHERE id = ?1")?;
    let mut copy_state = tx.prepare(
        "INSERT INTO item_state (
             id, article_id, read_at, done_at, saved_at, updated_at, device_id
         )
         SELECT ?1, ?3, read_at, done_at, saved_at, ?4, (SELECT id FROM device)
         FROM item_state WHERE article_id = ?2 AND deleted_at IS NULL
         ON CONFLICT (article_id) DO UPDATE SET
             read_at = coalesce(read_at, excluded.read_at),
             done_at = coalesce(done_at, excluded.done_at),
             saved_at = coalesce(saved_at, excluded.saved_at),
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             deleted_at = NULL",
    )?;
    for (item, article, same) in items {
        match same {
            Some(same) => copy_state.execute(params![Id(Uuid::now_v7()), article, same, now])?,
            None => move_item.execute(params![item, Id(other)])?,
        };
    }
    Ok(())
}

/// The new places have IDs of their own, because the old rows stay as deleted ones. A feed without a
/// place is shown at the top level, so when only one of the two has places, `other` gets one there.
fn move_places(tx: &Transaction, feed: Uuid, other: Uuid, now: &Time) -> rusqlite::Result<()> {
    let sql = "SELECT 1 FROM folder_feed WHERE feed_id = ?1 AND deleted_at IS NULL";
    let other_has_places = tx.prepare_cached(sql)?.exists([Id(other)])?;
    let places: Vec<Id> = tx
        .prepare(
            "UPDATE folder_feed SET
                 deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE feed_id = ?1 AND deleted_at IS NULL
             RETURNING id",
        )?
        .query_map(params![Id(feed), now], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let is_one_implicit = places.is_empty() == other_has_places;
    for place in places {
        // Nothing where it stands already.
        tx.execute(
            "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
             SELECT ?1, folder_id, ?2, position, updated_at, device_id
             FROM folder_feed WHERE id = ?3
             ON CONFLICT DO NOTHING",
            params![Id(Uuid::now_v7()), Id(other), place],
        )?;
    }
    let sql = "SELECT 1 FROM folder_feed
        WHERE feed_id = ?1 AND folder_id IS NULL AND deleted_at IS NULL";
    if is_one_implicit && !tx.prepare_cached(sql)?.exists([Id(other)])? {
        // Its ID is that of the feed, as the list of folders shows such a place, unless that one was
        // moved elsewhere. A longer text comes after its start, so this is after the last one. SQLite
        // needs the `WHERE` to read what follows it. Task 9 brings `position::between` for this.
        tx.execute(
            "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
             SELECT
                 iif(EXISTS (SELECT 1 FROM folder_feed WHERE id = ?2 AND deleted_at IS NULL), ?1, ?2),
                 NULL, ?2, ifnull(max(position), '') || 'V', ?3, (SELECT id FROM device)
             FROM (
                 SELECT position FROM folder_feed WHERE folder_id IS NULL AND deleted_at IS NULL
                 UNION ALL
                 SELECT position FROM folder WHERE parent_id IS NULL AND deleted_at IS NULL
             )
             WHERE true
             ON CONFLICT (id) DO UPDATE SET
                 folder_id = NULL,
                 feed_id = excluded.feed_id,
                 position = excluded.position,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL",
            params![Id(Uuid::now_v7()), Id(other), now],
        )?;
    }
    Ok(())
}
