//! Two addresses of one feed.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::feeds::address;
use super::{Id, Store, StoreError, Time, search};
use crate::fetch::is_web;

impl Store {
    /// The feed answered from another spelling of its address. Gives the feed that has it now: this
    /// one, or one that the user follows too, which keeps its choices and gets the places of this
    /// one, its importance, and its name when it has none.
    pub fn settle_address(&self, id: Uuid, answered: &Url) -> Result<Uuid, StoreError> {
        let mut conn = self.conn();
        // Nearly every feed answers from its own address, so this is asked before a transaction.
        let Some(url) = spelling(&conn, id, answered)? else {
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
}

/// The address that a feed should have after this answer, when that is another one.
fn spelling(conn: &Connection, feed: Uuid, answered: &Url) -> Result<Option<Url>, StoreError> {
    let url = address(conn, feed)?.ok_or(StoreError::NotFound)?;
    Ok(other_spelling(&url, answered))
}

/// The address that answered, with the login of the feed's own, when it is another spelling of it:
/// they may differ in one last slash, and by https in place of http, with their usual ports. The
/// site itself redirected from one to the other, so both are the same feed.
pub(crate) fn other_spelling(feed: &Url, answered: &Url) -> Option<Url> {
    let is_safer = (feed.scheme(), answered.scheme()) == ("http", "https");
    // `Url` leaves out a port that is the usual one.
    let same_server = feed.host() == answered.host()
        && feed.port() == answered.port()
        && (feed.scheme() == answered.scheme() || (is_safer && feed.port().is_none()));
    let same_path = same_path(feed, answered);
    let same_rest = feed.query() == answered.query() && feed.fragment() == answered.fragment();
    if !(same_server && same_path && same_rest) {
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
    let is_usual = |url: &Url| is_web(url) && url.port().is_none();
    let same_server = link.host() == feed.host()
        && link.port() == feed.port()
        && (link.scheme() == feed.scheme() || (is_usual(link) && is_usual(feed)));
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

/// Gives `other` what `feed` has, and unsubscribes from `feed`. Its articles stay, as after a
/// removal.
fn merge(tx: &Transaction, feed: Uuid, other: Uuid) -> Result<(), StoreError> {
    let now = Time(Timestamp::now());
    let is_named = tx.execute(
        "UPDATE subscription SET
             name = old.name, updated_at = ?3, device_id = (SELECT id FROM device)
         FROM (SELECT name FROM subscription WHERE feed_id = ?1) AS old
         WHERE feed_id = ?2 AND subscription.name IS NULL AND old.name IS NOT NULL",
        params![Id(feed), Id(other), now],
    )? > 0;
    tx.execute(
        "UPDATE subscription SET
             important = 1, updated_at = ?3, device_id = (SELECT id FROM device)
         WHERE feed_id = ?2 AND NOT important
             AND (SELECT important FROM subscription WHERE feed_id = ?1)",
        params![Id(feed), Id(other), now],
    )?;
    // It is on the same host, so without the permission it could not be reached at all.
    tx.execute(
        "INSERT OR IGNORE INTO allowed_host (feed_id, host, port)
         SELECT ?2, host, port FROM allowed_host WHERE feed_id = ?1",
        params![Id(feed), Id(other)],
    )?;
    move_places(tx, feed, other, &now)?;
    tx.execute(
        "UPDATE subscription SET
             deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1",
        params![Id(feed), now],
    )?;
    if is_named {
        search::renamed(tx, other)?;
    }
    Ok(())
}

/// The new places have IDs of their own, because the old rows stay as deleted ones. A feed without a
/// place is shown at the top level, so when only one of the two has places, `other` gets one there.
fn move_places(tx: &Transaction, feed: Uuid, other: Uuid, now: &Time) -> rusqlite::Result<()> {
    let has_places = |feed: Uuid| {
        let sql = "SELECT 1 FROM folder_feed WHERE feed_id = ?1 AND deleted_at IS NULL";
        tx.prepare_cached(sql)?.exists([Id(feed)])
    };
    let is_one_implicit = has_places(feed)? != has_places(other)?;
    let places: Vec<Id> = tx
        .prepare(
            "UPDATE folder_feed SET
                 deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE feed_id = ?1 AND deleted_at IS NULL
             RETURNING id",
        )?
        .query_map(params![Id(feed), now], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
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
    if is_one_implicit {
        // A longer text comes after its start, so this is after the last one.
        tx.execute(
            "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
             SELECT ?1, NULL, ?2, ifnull(max(position), '') || 'V', ?3, (SELECT id FROM device)
             FROM (
                 SELECT position FROM folder_feed WHERE folder_id IS NULL AND deleted_at IS NULL
                 UNION ALL
                 SELECT position FROM folder WHERE parent_id IS NULL AND deleted_at IS NULL
             )
             WHERE true
             ON CONFLICT DO NOTHING",
            params![Id(Uuid::now_v7()), Id(other), now],
        )?;
    }
    Ok(())
}
