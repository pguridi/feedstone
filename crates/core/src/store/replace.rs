//! One feed that takes the place of another.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::address::is_followed;
use super::feeds::{add_feed, fetch_state, is_private, restore_feed, start_subscription, title_of};
use super::{Id, Link, Store, StoreError, Time, or_missing, search};

/// A feed that took the place of a stopped one, for `undo_replacement`.
#[derive(Clone, Debug)]
pub struct Replaced {
    pub old: Uuid,
    pub new: Uuid,
    /// Whether the user followed the new one already.
    pub was_there: bool,
    /// Since when the new one is followed, as it is stored. Another time is from the user, who followed
    /// it again.
    added_at: Option<String>,
    /// What the user had chosen for the new one, when the replacement made it private.
    private_before: Option<Option<bool>>,
}

impl Store {
    /// Follows a feed in the place of a stopped one. It gets the folders and all that was chosen for the
    /// old one, unless the user follows it already: then it keeps its own. It is private when either was.
    /// A permission for a private host stays with the old one, as do its places, for Undo.
    ///
    /// All in one transaction, so that the app can end at any time. `NotFound` when the old one does not
    /// stand still any more, or would take its own place.
    pub fn replace_feed(
        &self,
        old: Uuid,
        url: &Url,
        title: &str,
        site: Option<&Url>,
    ) -> Result<Replaced, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !is_followed(&tx, old)? || fetch_state(&tx, old)?.stopped_at.is_none() {
            return Err(StoreError::NotFound);
        }
        let sql = "SELECT id FROM feed WHERE url = ?1";
        let known = tx.query_row(sql, [url.as_str()], |row| row.get(0));
        let known = known.optional()?.map(|Id(feed)| feed);
        if known == Some(old) {
            return Err(StoreError::NotFound);
        }
        let private_before = known.map(|new| privacy(&tx, new)).transpose()?;
        let private_before = private_before.and_then(|(chosen, _)| chosen);
        let there = match known {
            Some(new) if is_followed(&tx, new)? => Some(new),
            _ => None,
        };
        let new = match there {
            Some(new) => {
                // It has answered, so it does not stand still any more.
                start_subscription(&tx, new)?;
                new
            }
            None => {
                let new = add_feed(&tx, url, title, site)?;
                pass_on(&tx, old, new)?;
                new
            }
        };
        let now = Time(Timestamp::now());
        let makes_private = privacy(&tx, old)?.1 && !privacy(&tx, new)?.1;
        if makes_private {
            set_private(&tx, new, Some(true), &now)?;
        }
        unfollow(&tx, old, &now)?;
        let added_at = tx.query_row(
            "SELECT added_at FROM subscription WHERE feed_id = ?1",
            [Id(new)],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(Replaced {
            old,
            new,
            was_there: there.is_some(),
            added_at,
            private_before: makes_private.then_some(private_before),
        })
    }

    /// Takes back `replace_feed`, also late and more than once. What the user did since then stays: a feed
    /// that they followed or removed themselves is left as it is.
    pub fn undo_replacement(&self, replaced: &Replaced) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = Time(Timestamp::now());
        if let Some(before) = replaced.private_before
            && privacy(&tx, replaced.new)?.0 == Some(true)
        {
            set_private(&tx, replaced.new, before, &now)?;
        }
        let sql = "SELECT 1 FROM subscription WHERE feed_id = ?1 AND added_at IS ?2";
        if !replaced.was_there
            && tx
                .prepare_cached(sql)?
                .exists(params![Id(replaced.new), replaced.added_at])?
        {
            unfollow(&tx, replaced.new, &now)?;
        }
        restore_feed(&tx, replaced.old)?;
        tx.commit()?;
        Ok(())
    }
}

/// What the user chose about "private", if anything, and whether the feed counts as private.
fn privacy(tx: &Transaction, feed: Uuid) -> rusqlite::Result<(Option<bool>, bool)> {
    tx.prepare_cached(
        "SELECT url, private FROM feed LEFT JOIN subscription ON feed_id = feed.id
         WHERE feed.id = ?1",
    )?
    .query_row([Id(feed)], |row| {
        let Link(url) = row.get("url")?;
        Ok((or_missing(row, "private")?, is_private(row, &url)?))
    })
}

fn set_private(
    tx: &Transaction,
    feed: Uuid,
    private: Option<bool>,
    now: &Time,
) -> rusqlite::Result<usize> {
    tx.execute(
        "UPDATE subscription SET
             private = ?3, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1",
        params![Id(feed), now, private],
    )
}

/// Does nothing for a feed that is not followed.
fn unfollow(tx: &Transaction, feed: Uuid, now: &Time) -> rusqlite::Result<usize> {
    tx.execute(
        "UPDATE subscription SET
             deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1 AND deleted_at IS NULL",
        params![Id(feed), now],
    )
}

/// Gives a feed that was just added the choices and the places of another. They stay with that one too.
fn pass_on(tx: &Transaction, old: Uuid, new: Uuid) -> Result<(), StoreError> {
    let before = title_of(tx, new)?;
    tx.execute(
        "UPDATE subscription AS new SET
             name = old.name, important = old.important, full_page = old.full_page,
             check_interval = old.check_interval
         FROM (SELECT * FROM subscription WHERE feed_id = ?1) AS old
         WHERE new.feed_id = ?2",
        params![Id(old), Id(new)],
    )?;
    let places: Vec<Id> = tx
        .prepare("SELECT id FROM folder_feed WHERE feed_id = ?1 AND deleted_at IS NULL")?
        .query_map([Id(old)], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for place in places {
        tx.execute(
            "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
             SELECT ?1, folder_id, ?2, position, ?4, (SELECT id FROM device)
             FROM folder_feed WHERE id = ?3",
            params![Id(Uuid::now_v7()), Id(new), place, Time(Timestamp::now())],
        )?;
    }
    if before != title_of(tx, new)? {
        search::renamed(tx, new)?;
    }
    Ok(())
}
