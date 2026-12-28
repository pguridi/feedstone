//! One feed that takes the place of another.

use std::fmt;

use jiff::Timestamp;
use rusqlite::types::Value;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::address::is_followed;
use super::feeds::{
    FetchState, add_feed, allow_host, fetch_state, forget_host, is_private, remove_places,
    restore_feed, set_fetch_state, set_private, start_subscription, title_of, unfollow,
};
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
    made_private: Option<MadePrivate>,
    /// What the new one had, when it was removed before.
    removed: Option<Removed>,
}

/// That the replacement made the new feed private.
#[derive(Clone, Debug)]
struct MadePrivate {
    /// What the user had chosen before.
    before: Option<bool>,
    /// When its choices last changed, as it is stored. Another time is from the user, or may be.
    at: Option<String>,
}

/// What a removed feed had, for the Undo of its removal.
#[derive(Clone)]
struct Removed {
    /// Important, full page, name, interval, since when it was followed, and private, as they are stored.
    choices: [Value; 6],
    /// `None` when it has to be followed again.
    deleted_at: Option<String>,
    title: String,
    site: Option<String>,
    places: Vec<Id>,
    allowed_host: Option<(String, u16)>,
    state: FetchState,
}

/// Its addresses can hold a secret.
impl fmt::Debug for Removed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Removed").finish_non_exhaustive()
    }
}

impl Store {
    /// Follows a feed in the place of a stopped one. It gets the folders and all that was chosen for the
    /// old one, unless the user follows it already: then it keeps its own. It is private when either was.
    /// A permission for a private host stays with the old one, as do its places, for Undo.
    ///
    /// All in one transaction, so that the app can end at any time. `NotFound` when the old one does not
    /// stand still any more, or would take its own place. Also when the new one waits for the user to say
    /// whether it still is the same feed.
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
        let removed = match known {
            Some(new) if there.is_none() => removed(&tx, new)?,
            _ => None,
        };
        let new = match there {
            Some(new) if fetch_state(&tx, new)?.waits_for_user() => {
                return Err(StoreError::NotFound);
            }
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
        let (added_at, at) = times(&tx, new)?;
        tx.commit()?;
        Ok(Replaced {
            old,
            new,
            was_there: there.is_some(),
            added_at,
            made_private: makes_private.then_some(MadePrivate {
                before: private_before,
                at,
            }),
            removed,
        })
    }

    /// Takes back `replace_feed`, also late and more than once. What the user did since then stays: a feed
    /// that they followed or removed themselves is left as it is.
    pub fn undo_replacement(&self, replaced: &Replaced) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = Time(Timestamp::now());
        let new = replaced.new;
        let (added_at, changed_at) = times(&tx, new)?;
        // In doubt it stays private, or an export would show it to others without a word.
        if let Some(made) = &replaced.made_private
            && made.at == changed_at
        {
            set_private(&tx, new, made.before, &now)?;
        }
        if !replaced.was_there
            && replaced.added_at == added_at
            && unfollow(&tx, new, &now)? > 0
            && let Some(removed) = &replaced.removed
        {
            give_back(&tx, new, removed, &now)?;
        }
        restore_feed(&tx, replaced.old)?;
        tx.commit()?;
        Ok(())
    }

    /// Takes back one of the replacements in `done`, which has the oldest first, and forgets it when that
    /// worked. A later one may need what this one brought, and then it stays until that one is undone.
    pub fn undo_one_of(&self, done: &mut Vec<Replaced>, at: usize) -> Result<(), StoreError> {
        let heir = done[at + 1..]
            .iter()
            .position(|later| later.new == done[at].new);
        match heir {
            Some(_) => self.restore_feed(done[at].old)?,
            None => self.undo_replacement(&done[at])?,
        }
        let undone = done.remove(at);
        for later in &mut done[at..] {
            // It took another place, and now it is followed for itself.
            if later.new == undone.old
                && let Some(removed) = &mut later.removed
            {
                removed.deleted_at = None;
            }
        }
        if let Some(heir) = heir {
            done[at + heir].inherit(undone);
        }
        Ok(())
    }
}

impl Replaced {
    /// Also takes back what an earlier replacement did to the same new feed.
    fn inherit(&mut self, earlier: Replaced) {
        self.made_private = self.made_private.take().or(earlier.made_private);
        if self.was_there {
            self.was_there = earlier.was_there;
            self.added_at = earlier.added_at;
            self.removed = earlier.removed;
        }
    }
}

/// Since when a feed is followed, and when its choices last changed, as it is stored.
fn times(tx: &Transaction, feed: Uuid) -> rusqlite::Result<(Option<String>, Option<String>)> {
    tx.query_row(
        "SELECT added_at, updated_at FROM subscription WHERE feed_id = ?1",
        [Id(feed)],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// What a removed feed has. `None` for one that was never followed.
fn removed(tx: &Transaction, feed: Uuid) -> Result<Option<Removed>, StoreError> {
    let state = fetch_state(tx, feed)?;
    let places = places(tx, feed)?;
    let sql = "SELECT important, full_page, name, check_interval, added_at, private,
                      deleted_at, title, site, host, port
               FROM feed JOIN subscription ON subscription.feed_id = feed.id
               LEFT JOIN allowed_host ON allowed_host.feed_id = feed.id
               WHERE feed.id = ?1";
    let removed = tx.query_row(sql, [Id(feed)], |row| {
        let host: Option<String> = row.get("host")?;
        Ok(Removed {
            choices: [
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ],
            deleted_at: row.get("deleted_at")?,
            title: row.get("title")?,
            site: row.get("site")?,
            places,
            allowed_host: host.zip(row.get("port")?),
            state,
        })
    });
    Ok(removed.optional()?)
}

/// Gives a feed what it had when it was removed. One that the user made private since then stays private.
fn give_back(tx: &Transaction, feed: Uuid, was: &Removed, now: &Time) -> Result<(), StoreError> {
    let [important, full_page, name, interval, added_at, private] = &was.choices;
    tx.execute(
        "UPDATE subscription SET
             important = ?2, full_page = ?3, name = ?4, check_interval = ?5, added_at = ?6,
             private = iif(private = 1, 1, ?7), deleted_at = ?8,
             updated_at = ?9, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1",
        params![
            Id(feed),
            important,
            full_page,
            name,
            interval,
            added_at,
            private,
            was.deleted_at,
            now
        ],
    )?;
    tx.execute(
        "UPDATE feed SET title = ?2, site = ?3 WHERE id = ?1",
        params![Id(feed), was.title, was.site],
    )?;
    remove_places(tx, feed, now)?;
    for place in &was.places {
        tx.execute(
            "UPDATE folder_feed SET
                 deleted_at = NULL, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE id = ?1",
            params![place, now],
        )?;
    }
    forget_host(tx, feed)?;
    if let Some((host, port)) = &was.allowed_host {
        allow_host(tx, feed, host, *port)?;
    }
    set_fetch_state(tx, feed, &was.state)?;
    search::renamed(tx, feed)?;
    Ok(())
}

/// Where a feed stands in the folders.
fn places(tx: &Transaction, feed: Uuid) -> rusqlite::Result<Vec<Id>> {
    tx.prepare("SELECT id FROM folder_feed WHERE feed_id = ?1 AND deleted_at IS NULL")?
        .query_map([Id(feed)], |row| row.get(0))?
        .collect()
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
    for place in places(tx, old)? {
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
