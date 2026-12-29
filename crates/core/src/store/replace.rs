//! One feed that takes the place of another.

use std::fmt;

use jiff::Timestamp;
use rusqlite::types::Value;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::address::is_followed;
use super::feeds::{
    FetchState, add_feed, allow_host, fetch_state, forget_host, is_private, places, remove_places,
    restore_feed, set_fetch_state, set_private, start_subscription, title_of, unfollow,
};
use super::home::{give_turns_back, move_turns};
use super::pictures::forget_icon;
use super::topics::{give_topic, topic_by_hand};
use super::{Id, Link, Store, StoreError, Time, or_missing, search};

/// A feed that took the place of a stopped one, for `undo_replacement`.
#[derive(Clone, Debug)]
pub struct Replaced {
    pub old: Uuid,
    pub new: Uuid,
    /// `None` when the user followed the new one already.
    came: Option<Came>,
    made_private: Option<MadePrivate>,
    /// The picks of the old one, which count as turns of the new one since then.
    turns: Vec<Uuid>,
}

/// That the replacement brought the new feed.
#[derive(Clone, Debug)]
struct Came {
    /// Since when it is followed, as it is stored. Another time is from the user, who followed it again.
    added_at: Option<String>,
    /// What it had, when it was removed before.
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
    /// Important, full page, name, interval, since when it was followed, private, and the topic with its time, as
    /// they are stored.
    choices: [Value; 8],
    /// `None` when it has to be followed again.
    deleted_at: Option<String>,
    title: String,
    site: Option<String>,
    /// When its address may have got another owner, as it is stored. Undo leaves a later one.
    new_owner_at: Option<String>,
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
                start_subscription(&tx, new, site)?;
                new
            }
            None => {
                let new = add_feed(&tx, url, title, site)?;
                pass_on(&tx, old, new)?;
                new
            }
        };
        let now = Time(Timestamp::now());
        let (before, is_private) = privacy(&tx, new)?;
        let makes_private = privacy(&tx, old)?.1 && !is_private;
        if makes_private {
            set_private(&tx, new, Some(true), &now)?;
        }
        let turns = move_turns(&tx, old, new, &now)?;
        unfollow(&tx, old, &now)?;
        let (added_at, at) = times(&tx, new)?;
        tx.commit()?;
        Ok(Replaced {
            old,
            new,
            came: there.is_none().then_some(Came { added_at, removed }),
            made_private: makes_private.then_some(MadePrivate { before, at }),
            turns,
        })
    }

    /// Takes back `replace_feed`, also late and more than once. What the user did since then stays: a feed
    /// that they followed or removed themselves is left as it is. So is a new owner that the replacement noted,
    /// because nobody was asked whether the new feed still is the same: its words correct nothing that was saved
    /// before. One that stays followed also keeps its site and icon of now.
    pub fn undo_replacement(&self, replaced: &Replaced) -> Result<(), StoreError> {
        self.undo(replaced, &[replaced.new]).map(drop)
    }

    /// Returns the turns that the old feed has again: see `give_turns_back`.
    fn undo(&self, replaced: &Replaced, holders: &[Uuid]) -> Result<Vec<Uuid>, StoreError> {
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
        if let Some(came) = &replaced.came
            && came.added_at == added_at
            && unfollow(&tx, new, &now)? > 0
            && let Some(removed) = &came.removed
        {
            give_back(&tx, new, removed, &now)?;
        }
        let turns = come_back(&tx, replaced, holders, &now)?;
        tx.commit()?;
        Ok(turns)
    }

    /// Takes back one of the replacements in `done`, which has the oldest first, and forgets it when that
    /// worked. A later one may need what this one brought, and then it stays until that one is undone.
    pub fn undo_one_of(&self, done: &mut Vec<Replaced>, at: usize) -> Result<(), StoreError> {
        let one = &done[at];
        // Its turns went on with whoever took the place of the new one later.
        let mut holders = vec![one.new];
        for later in &done[at + 1..] {
            if holders.contains(&later.old) && !holders.contains(&later.new) {
                holders.push(later.new);
            }
        }
        let turns = match done[at + 1..].iter().any(|later| later.new == one.new) {
            true => {
                let mut conn = self.conn();
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let turns = come_back(&tx, one, &holders, &Time(Timestamp::now()))?;
                tx.commit()?;
                turns
            }
            false => self.undo(one, &holders)?,
        };
        let undone = done.remove(at);
        for later in &mut done[at..] {
            // They are back where they came from, and not where the later one found them.
            later.turns.retain(|turn| !turns.contains(turn));
            // It took another place, and now it is followed for itself.
            if later.new == undone.old
                && let Some(came) = &mut later.came
                && let Some(removed) = &mut came.removed
            {
                removed.deleted_at = None;
            }
        }
        // It also takes back what this one did to the new feed.
        if let Some(heir) = done[at..].iter_mut().find(|later| later.new == undone.new) {
            heir.made_private = heir.made_private.take().or(undone.made_private);
            heir.came = heir.came.take().or(undone.came);
        }
        Ok(())
    }
}

/// The old feed is followed again, and has its turns. Returns those.
fn come_back(
    tx: &Transaction,
    replaced: &Replaced,
    holders: &[Uuid],
    now: &Time,
) -> Result<Vec<Uuid>, StoreError> {
    restore_feed(tx, replaced.old)?;
    let turns = give_turns_back(tx, &replaced.turns, holders, replaced.old, now)?;
    Ok(turns)
}

impl Replaced {
    /// Whether the user followed the new one already.
    pub fn was_there(&self) -> bool {
        self.came.is_none()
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
                      topic, topic_at, deleted_at, title, site, new_owner_at, host, port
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
                row.get(6)?,
                row.get(7)?,
            ],
            deleted_at: row.get("deleted_at")?,
            title: row.get("title")?,
            site: row.get("site")?,
            new_owner_at: row.get("new_owner_at")?,
            places,
            allowed_host: host.zip(row.get("port")?),
            state,
        })
    });
    Ok(removed.optional()?)
}

/// Gives a feed what it had when it was removed. One that the user made private since then stays private.
fn give_back(tx: &Transaction, feed: Uuid, was: &Removed, now: &Time) -> Result<(), StoreError> {
    let before = title_of(tx, feed)?;
    let [
        important,
        full_page,
        name,
        interval,
        added_at,
        private,
        topic,
        topic_at,
    ] = &was.choices;
    // A topic from before a new owner that was noted since then stays ended, also when the clock was ahead.
    tx.execute(
        "UPDATE subscription SET
             important = ?2, full_page = ?3, name = ?4, check_interval = ?5, added_at = ?6,
             private = iif(private = 1, 1, ?7), topic = ?8,
             topic_at = min(?9, coalesce((
                 SELECT new_owner_at FROM feed WHERE id = ?1 AND new_owner_at IS NOT ?12
             ), ?9)),
             deleted_at = ?10,
             updated_at = ?11, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1",
        params![
            Id(feed),
            important,
            full_page,
            name,
            interval,
            added_at,
            private,
            topic,
            topic_at,
            was.deleted_at,
            now,
            was.new_owner_at
        ],
    )?;
    let new_owner_at: Option<String> = tx.query_row(
        "UPDATE feed SET title = ?2, site = ?3 WHERE id = ?1 RETURNING new_owner_at",
        params![Id(feed), was.title, was.site],
        |row| row.get(0),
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
    let mut state = was.state.clone();
    if new_owner_at != was.new_owner_at {
        // The icon that came meanwhile may be of somebody else. The feed is read whole next time, because it names
        // its picture.
        forget_icon(tx, feed)?;
        (state.etag, state.last_modified) = (None, None);
    }
    set_fetch_state(tx, feed, &state)?;
    if before != title_of(tx, feed)? {
        search::renamed(tx, feed)?;
    }
    Ok(())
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

/// Gives a feed that was just added the choices and the places of another. They stay with that one too. A topic
/// goes along only while it counts, and from now on.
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
    if let Some(topic) = topic_by_hand(tx, old)? {
        give_topic(tx, new, topic, &Time(Timestamp::now()))?;
    }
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
