//! Queries for feeds, subscriptions and fetch state.

use std::collections::HashSet;
use std::fmt;
use std::sync::atomic::Ordering;
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::types::{Assign, FromSql, FromSqlResult, ToSql, ValueRef};
use rusqlite::{
    Connection, OptionalExtension, Params, Row, Transaction, TransactionBehavior, params,
};
use url::{Host, Url};
use uuid::Uuid;

use super::address::is_followed;
use super::pictures::look_again;
use super::server_feeds::forget_decision;
use super::stopped::note_new_owner;
use super::topics::{FeedTopic, OfFeed};
use super::{
    Id, Link, Store, StoreError, Time, collect_readable, is_spelling_of, not_found, or_missing,
    readable, search,
};
use crate::extract::metadata::{
    host_of, page_key, plain, site_of, without_login, without_tracking,
};
use crate::fetch::is_private_ip;
use crate::opml::clean_name;
use crate::pictures::FileKey;
use crate::settings::{Interval, in_use};
use crate::sources::looks_private;

#[derive(Clone, PartialEq, Eq)]
pub struct Feed {
    pub id: Uuid,
    /// May hold a private token: never log it.
    pub url: Url,
    /// What the feed calls itself. It can be empty. See `FeedInfo::title`.
    pub title: String,
}

impl fmt::Debug for Feed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Feed")
            .field("id", &self.id)
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

impl Feed {
    fn from_row(row: &Row) -> rusqlite::Result<Feed> {
        Ok(Feed {
            id: row.get::<_, Id>("id")?.0,
            url: row.get::<_, Link>("url")?.0,
            title: row.get("title")?,
        })
    }
}

/// A feed as shown in the list of feeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedInfo {
    pub feed: Feed,
    /// The name that the user or a file gave it, or else `own_title`.
    pub title: String,
    /// The feed's own title or, without one, the host of its address.
    pub own_title: String,
    /// Whether the user or a file gave it a name.
    pub named: bool,
    /// The site the feed belongs to, as the feed says or, when it names none, as the import that brought it.
    pub site: Option<Url>,
    pub important: bool,
    /// As the user chose or, until then, whether its address looks like it.
    pub private: bool,
    /// Whether it is on this computer or the home network. Exports leave it out then, like a private one.
    pub at_home: bool,
    /// Whether the user always wants the full page.
    pub full_page: bool,
    /// Whether the pages of its articles must not be fetched.
    pub no_pages: bool,
    /// The user's choice. `None` is as the app does.
    pub interval: Option<Interval>,
    /// The interval in use. A pause and the wait after a failure are not part of it.
    pub checked_every: Duration,
    /// As in `FetchState`, so it may be over.
    pub paused_until: Option<Timestamp>,
    /// Why the last refresh failed. `None` when it worked.
    pub last_error: Option<FeedError>,
    /// `None` for one that works, or has not failed for long enough.
    pub stopped: Option<Stopped>,
    /// `None` for a letter: it has none, or not yet.
    pub icon: Option<FileKey>,
    /// From the user or the catalogue: see `OfFeed`.
    pub topics: Vec<&'static str>,
    /// Only what still counts.
    pub topic_choice: FeedTopic,
    /// Whether it would have topics, had its address not possibly got another owner.
    pub lost_topics: bool,
}

impl FeedInfo {
    /// As in `FetchState`.
    pub(crate) fn waits_for_user(&self) -> bool {
        self.stopped.is_some() && self.last_error == Some(FeedError::OtherFeed)
    }
}

/// A feed that failed on so many days that it is asked only once a month.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped {
    pub at: Timestamp,
    /// When it began to fail.
    pub since: Timestamp,
}

/// What was chosen for a feed, and what it asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedOptions {
    /// As in `FeedInfo`.
    pub private: bool,
    pub full_page: bool,
    pub no_pages: bool,
    /// The host and port on a private network that the user allowed for this feed.
    pub allowed_host: Option<(String, u16)>,
    pub interval: Option<Interval>,
}

/// Why a feed could not be refreshed. The UI has a text for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedError {
    NotAFeed,
    InvalidLink,
    BlockedAddress,
    NotFound,
    /// The site says that the feed is gone for good.
    Gone,
    /// A feed that stopped answers again, but with nothing that is known from before.
    OtherFeed,
    Network,
    Timeout,
    TooLarge,
    /// The site does not let us read the feed.
    Refused,
    /// The site itself has a problem.
    Server,
    /// The database failed, not the feed.
    Storage,
    Unknown,
}

/// What is needed to fetch a feed politely.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FetchState {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// When to fetch again. `None` means as soon as possible.
    pub next_at: Option<Timestamp>,
    /// Until when the server asked for a pause, which holds even when the user asks to refresh.
    pub paused_until: Option<Timestamp>,
    /// Failures since the last success.
    pub failures: u32,
    /// The site that the feed's link redirects to, when that is another one. Without the path,
    /// which may be private.
    pub moved_to: Option<Url>,
    /// Why the last fetch failed. `None` after a success.
    pub last_error: Option<FeedError>,
    /// The automatic interval, measured from the dates of the last posts. In whole seconds.
    pub interval: Option<Duration>,
    pub failing: Failing,
    /// Since when it is asked only once a month, because it seems to be dead.
    pub stopped_at: Option<Timestamp>,
}

impl FetchState {
    /// Whether the feed answers again, but seems to be another one, so that only the user can go on.
    pub(crate) fn waits_for_user(&self) -> bool {
        self.stopped_at.is_some() && self.last_error == Some(FeedError::OtherFeed)
    }
}

/// The days on which a feed failed in a row, as far as they were counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Failing {
    /// The first of these days.
    pub since: Option<Timestamp>,
    pub days: u32,
    /// How many of them, the last ones in a row, said that the feed is gone for good.
    pub gone_days: u32,
    /// When a day was last counted.
    pub counted_at: Option<Timestamp>,
}

impl Store {
    /// Subscribes to a feed. One with the same address is kept, with the new title and site, or with the site that is
    /// known when there is no new one and the feed had not stopped. One that was removed starts anew, but private if
    /// it was: only `restore_feed` keeps its places and all that was chosen for it.
    pub fn add_feed(&self, url: &Url, title: &str, site: Option<&Url>) -> Result<Uuid, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let feed = add_feed(&tx, url, title, site)?;
        tx.commit()?;
        Ok(feed)
    }

    /// Lets a stopped feed start as a new one because the user follows it, in one step: see `start_anew`. `site` is
    /// the one that it names now, if that is known. The pause that its server asked for stays. Does nothing when the
    /// feed has not stopped.
    pub(crate) fn follow_again(&self, feed: Uuid, site: Option<&Url>) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let paused_until = fetch_state(&tx, feed)?.paused_until;
        if start_anew(&tx, feed, site)? {
            let fresh = FetchState {
                paused_until,
                ..FetchState::default()
            };
            set_fetch_state(&tx, feed, &fresh)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Gives a feed its title and site from an answer. It has a title when it was added with one, and later ones do
    /// not change it. The site that comes with the first title wins over one from an import, and any other is taken
    /// only while there is none. Comes before `save_items`, so that the first articles are indexed with the title.
    pub fn fill_feed(&self, id: Uuid, title: &str, site: Option<&Url>) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let own = address(&conn, id)?;
        let site = site.zip(own);
        let site = site.and_then(|(site, own)| shown_site(site, &own));
        let site = site.as_ref().map(Url::as_str);
        // It is told after each fetch, and nearly every feed has both.
        let lacks = "SELECT 1 FROM feed
            WHERE id = ?1 AND (title = '' AND ?2 <> '' OR site IS NULL AND ?3 IS NOT NULL)";
        if !conn
            .prepare_cached(lacks)?
            .exists(params![Id(id), title, site])?
        {
            return Ok(());
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let filled = tx.execute(
            "UPDATE feed SET title = ?2, site = ifnull(?3, site)
             WHERE id = ?1 AND title = '' AND ?2 <> ''",
            params![Id(id), title, site],
        )?;
        if filled > 0 {
            search::renamed(&tx, id)?;
        } else {
            fill_site(&tx, id, site)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Unsubscribes from a feed. Its articles leave Home, and the saved ones stay in the saved
    /// list. Everything is kept for `restore_feed`.
    pub fn remove_feed(&self, id: Uuid) -> Result<(), StoreError> {
        match unfollow(&self.conn(), id, &Time(Timestamp::now()))? {
            0 => Err(StoreError::NotFound),
            _ => Ok(()),
        }
    }

    /// Undoes `remove_feed`. The feed has its importance again. One that is not removed stays as it
    /// is.
    pub fn restore_feed(&self, id: Uuid) -> Result<(), StoreError> {
        restore_feed(&self.conn(), id)
    }

    /// The daily set is picked from important feeds. Picks made before stay.
    pub fn set_feed_important(&self, id: Uuid, important: bool) -> Result<(), StoreError> {
        self.change_subscription(
            "UPDATE subscription SET
                 important = ?3, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE feed_id = ?1 AND deleted_at IS NULL",
            params![Id(id), Time(Timestamp::now()), important],
        )
    }

    /// Calls a feed by a name. `None` or an empty one is the feed's own title.
    pub fn set_feed_name(&self, id: Uuid, name: Option<&str>) -> Result<(), StoreError> {
        let name = chosen_name(name.unwrap_or_default());
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = title_of(&tx, id).optional()?;
        change_one(
            &tx,
            "UPDATE subscription SET
                 name = nullif(?3, ''), updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE feed_id = ?1 AND deleted_at IS NULL",
            params![Id(id), Time(Timestamp::now()), name],
        )?;
        if before != Some(title_of(&tx, id)?) {
            search::renamed(&tx, id)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A private feed is left out of exports. That one is not private also holds for the removed
    /// feeds with another spelling of its address: they would keep it out, and nobody sees them.
    pub fn set_feed_private(&self, id: Uuid, private: bool) -> Result<(), StoreError> {
        // An AI may read a feed that is not private any more.
        self.change_ai(|tx| {
            if !is_followed(tx, id)? {
                return Err(StoreError::NotFound);
            }
            let mut feeds = match private {
                true => vec![],
                false => removed_spellings(tx, id)?,
            };
            feeds.push(id);
            let now = Time(Timestamp::now());
            for feed in feeds {
                set_private(tx, feed, Some(private), &now)?;
            }
            Ok(())
        })
    }

    pub fn set_feed_full_page(&self, id: Uuid, full_page: bool) -> Result<(), StoreError> {
        self.change_subscription(
            "UPDATE subscription SET
                 full_page = ?3, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE feed_id = ?1 AND deleted_at IS NULL",
            params![Id(id), Time(Timestamp::now()), full_page],
        )
    }

    /// Stores what a feed says about the pages of its articles: see `ParsedFeed::no_pages`.
    pub fn set_no_pages(&self, id: Uuid, no_pages: bool) -> Result<(), StoreError> {
        let conn = self.conn();
        let stored: Option<bool> = conn
            .prepare_cached("SELECT no_pages FROM feed WHERE id = ?1")?
            .query_row([Id(id)], |row| row.get(0))
            .optional()?;
        // It is asked after each fetch, and nearly never changes.
        if stored.ok_or(StoreError::NotFound)? != no_pages {
            let sql = "UPDATE feed SET no_pages = ?2 WHERE id = ?1";
            conn.execute(sql, params![Id(id), no_pages])?;
        }
        Ok(())
    }

    /// Lets a feed reach one host and port on a private network, in place of the one before. Only
    /// after the user confirmed it.
    pub fn allow_host(&self, id: Uuid, host: &str, port: u16) -> Result<(), StoreError> {
        allow_host(&self.conn(), id, host, port).map_err(not_found)?;
        Ok(())
    }

    pub fn feed_options(&self, id: Uuid) -> Result<FeedOptions, StoreError> {
        let conn = self.conn();
        let options = conn
            .prepare_cached(
                "SELECT url, private, full_page, no_pages, check_interval, host, port
                 FROM feed
                 JOIN subscription ON subscription.feed_id = feed.id
                 LEFT JOIN allowed_host ON allowed_host.feed_id = feed.id
                 WHERE feed.id = ?1",
            )?
            .query_row([Id(id)], |row| {
                let allowed: (Option<String>, Option<u16>) = (row.get("host")?, row.get("port")?);
                Ok(FeedOptions {
                    private: is_private(row, &row.get::<_, Link>("url")?.0)?,
                    full_page: row.get("full_page")?,
                    no_pages: row.get("no_pages")?,
                    allowed_host: allowed.0.zip(allowed.1),
                    interval: or_missing(row, "check_interval")?,
                })
            });
        options.optional()?.ok_or(StoreError::NotFound)
    }

    /// Runs an update of one subscription, which must exist.
    pub(super) fn change_subscription(
        &self,
        sql: &str,
        params: impl Params,
    ) -> Result<(), StoreError> {
        change_one(&self.conn(), sql, params)
    }

    /// The feeds the user is subscribed to, in the order they were added. Damaged ones are left
    /// out: see `skipped`.
    pub fn feed_infos(&self) -> Result<Vec<FeedInfo>, StoreError> {
        let app = self.settings()?.interval;
        let conn = self.conn();
        let allowed = allowed_hosts(&conn)?;
        let mut statement = conn.prepare_cached(
            "SELECT feed.id, url, title, site, no_pages, important, private, full_page, name,
                 check_interval, interval_s, paused_until, last_error, stopped_at, failing_since, file,
                 topic, topic_at, new_owner_at
             FROM feed
             JOIN subscription ON subscription.feed_id = feed.id
             LEFT JOIN fetch_state ON fetch_state.feed_id = feed.id
             LEFT JOIN feed_icon ON feed_icon.feed_id = feed.id
             WHERE deleted_at IS NULL
             ORDER BY feed.id",
        )?;
        let infos = statement.query_map([], |row| {
            let feed = Feed::from_row(row)?;
            let name: Option<String> = or_missing(row, "name")?;
            let own_title = own_title(&feed.title, &feed.url);
            let interval = or_missing(row, "check_interval")?;
            let of_feed = OfFeed::from_row(row)?;
            Ok(FeedInfo {
                named: name.is_some(),
                title: name.unwrap_or_else(|| own_title.clone()),
                own_title,
                // Not needed to show the feed, so a damaged one counts as none.
                site: or_missing(row, "site")?.and_then(|Link(site)| shown_site(&site, &feed.url)),
                important: row.get("important")?,
                private: is_private(row, &feed.url)?,
                at_home: is_at_home(&feed.url, &allowed),
                full_page: row.get("full_page")?,
                no_pages: row.get("no_pages")?,
                interval,
                checked_every: in_use(interval, app, measured(row)?),
                paused_until: time(row, "paused_until")?,
                last_error: row.get("last_error")?,
                stopped: stopped(row)?,
                icon: or_missing(row, "file")?,
                topics: of_feed.topics,
                topic_choice: of_feed.choice,
                lost_topics: of_feed.is_lost,
                feed,
            })
        })?;
        let (infos, skipped) = collect_readable(infos)?;
        self.skipped_feeds.store(skipped, Ordering::Relaxed);
        Ok(infos)
    }

    pub fn feed(&self, id: Uuid) -> Result<Option<Feed>, StoreError> {
        let conn = self.conn();
        let feed = conn.query_row(
            "SELECT id, url, title FROM feed WHERE id = ?1",
            [Id(id)],
            Feed::from_row,
        );
        Ok(feed.optional()?)
    }

    /// The feeds to refresh: those the user is subscribed to, in the order they were added.
    pub fn feeds(&self) -> Result<Vec<Feed>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT feed.id, url, title FROM feed JOIN subscription ON feed_id = feed.id
             WHERE deleted_at IS NULL
             ORDER BY feed.id",
        )?;
        let (feeds, skipped) = collect_readable(statement.query_map([], Feed::from_row)?)?;
        self.skipped_feeds.store(skipped, Ordering::Relaxed);
        Ok(feeds)
    }

    /// Whether the user is subscribed to a feed.
    pub(crate) fn follows(&self, feed: Uuid) -> Result<bool, StoreError> {
        Ok(is_followed(&self.conn(), feed)?)
    }

    /// The followed feeds whose server once asked for a pause, with its end, which may be over.
    pub(crate) fn pauses(&self) -> Result<Vec<(Url, Timestamp)>, StoreError> {
        let conn = self.conn();
        let mut pauses = conn.prepare_cached(
            "SELECT url, paused_until FROM feed
             JOIN subscription ON subscription.feed_id = feed.id
             JOIN fetch_state ON fetch_state.feed_id = feed.id
             WHERE deleted_at IS NULL AND paused_until IS NOT NULL",
        )?;
        let pauses = pauses.query_map([], |row| {
            Ok((row.get::<_, Link>(0)?.0, row.get::<_, Time>(1)?.0))
        })?;
        Ok(collect_readable(pauses)?.0)
    }

    /// The feed's fetch state, which is the default until one is set.
    pub fn fetch_state(&self, feed: Uuid) -> Result<FetchState, StoreError> {
        fetch_state(&self.conn(), feed)
    }

    pub fn set_fetch_state(&self, feed: Uuid, s: &FetchState) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        set_fetch_state(&tx, feed, s)?;
        tx.commit()?;
        Ok(())
    }

    /// Saves the state after a fetch that started from the state `started`. When another fetch
    /// changed it in the meantime, the items may be a mix of both answers, so the next fetch has to
    /// read everything: the ETag and the date are left out.
    pub(crate) fn finish_fetch(
        &self,
        feed: Uuid,
        started: &FetchState,
        mut s: FetchState,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if fetch_state(&tx, feed)? != *started {
            s.etag = None;
            s.last_modified = None;
        }
        set_fetch_state(&tx, feed, &s)?;
        tx.commit()?;
        Ok(())
    }

    /// The same after a fetch that failed. `end` makes the new state from the one that is stored now:
    /// the user may have followed the feed again meanwhile, and then nothing from before counts.
    pub(crate) fn fail_fetch(
        &self,
        feed: Uuid,
        started: &FetchState,
        end: impl FnOnce(FetchState) -> FetchState,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut now = fetch_state(&tx, feed)?;
        if now != *started {
            now.etag = None;
            now.last_modified = None;
        }
        set_fetch_state(&tx, feed, &end(now))?;
        tx.commit()?;
        Ok(())
    }
}

/// `Store::add_feed` in a transaction.
pub(super) fn add_feed(
    tx: &Transaction,
    url: &Url,
    title: &str,
    site: Option<&Url>,
) -> Result<Uuid, StoreError> {
    let site = site.and_then(|site| shown_site(site, url));
    let known: Option<Id> = tx
        .query_row(
            "SELECT id FROM feed WHERE url = ?1",
            [url.as_str()],
            |row| row.get(0),
        )
        .optional()?;
    let before = known.map(|feed| title_of(tx, feed.0)).transpose()?;
    let feed: Id = tx.query_row(
        "INSERT INTO feed (id, url, title, site) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (url) DO UPDATE SET title = excluded.title, site = ifnull(excluded.site, site)
         RETURNING id",
        params![
            Id(Uuid::now_v7()),
            url.as_str(),
            title,
            site.as_ref().map(Url::as_str)
        ],
        |row| row.get(0),
    )?;
    start_subscription(tx, feed.0, site.as_ref())?;
    // Otherwise all its articles would be indexed again for nothing.
    if before.is_some() && before != Some(title_of(tx, feed.0)?) {
        search::renamed(tx, feed.0)?;
    }
    Ok(feed.0)
}

/// Subscribes to a stored feed. One that was removed starts anew, without its places and what was
/// chosen for it. Only a private one stays private, or an export would show it to others without a
/// word. One that is present stays as it is, and the answer is false. A stopped one counts as new for
/// its server either way: following it again is how the user says that it works. Then `site`
/// takes the place of the one that is known, also when it is none. What a removed feed loses here has to be in
/// `Removed`, for the Undo of a replacement. A new owner that is noted stays, and one that is followed keeps its new
/// site and icon too.
pub(super) fn start_subscription(
    tx: &Transaction,
    feed: Uuid,
    site: Option<&Url>,
) -> rusqlite::Result<bool> {
    let now = Time(Timestamp::now());
    let starts = tx
        .prepare_cached(
            "INSERT INTO subscription (id, feed_id, updated_at, added_at, device_id)
             VALUES (?1, ?2, ?3, ?3, (SELECT id FROM device))
             ON CONFLICT (feed_id) DO UPDATE SET
                 updated_at = excluded.updated_at,
                 added_at = excluded.added_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL,
                 important = 0,
                 private = nullif(private, 0),
                 full_page = 0,
                 name = NULL,
                 check_interval = NULL,
                 topic = NULL,
                 topic_at = NULL,
                 ai_allowed = 0
             WHERE deleted_at IS NOT NULL",
        )?
        .execute(params![Id(Uuid::now_v7()), Id(feed), now])?;
    if starts > 0 {
        look_again(tx, feed)?;
        forget_host(tx, feed)?;
        forget_decision(tx, feed)?;
        remove_places(tx, feed, &now)?;
    }
    // First, because the state says whether it has stopped.
    start_anew(tx, feed, site)?;
    if starts > 0 {
        forget_state(tx, feed)?;
    }
    Ok(starts > 0)
}

/// Lets a stopped feed start as a new one, when the user follows it again and nobody asks them whether it is still
/// the same. Its address may have another owner by now, who is noted. The only way to take the stop away without
/// that is an answer that `Asker::check_known` let pass. False when the feed has not stopped.
fn start_anew(tx: &Transaction, feed: Uuid, site: Option<&Url>) -> rusqlite::Result<bool> {
    let has_stopped = has_stopped(tx, feed)?;
    if has_stopped {
        note_new_owner(tx, feed, site)?;
        forget_state(tx, feed)?;
    }
    Ok(has_stopped)
}

/// So that a feed is asked at once, as a new one, and without the ETag of before.
fn forget_state(tx: &Transaction, feed: Uuid) -> rusqlite::Result<usize> {
    tx.prepare_cached("DELETE FROM fetch_state WHERE feed_id = ?1")?
        .execute([Id(feed)])
}

fn has_stopped(conn: &Connection, feed: Uuid) -> rusqlite::Result<bool> {
    conn.prepare_cached("SELECT 1 FROM fetch_state WHERE feed_id = ?1 AND stopped_at IS NOT NULL")?
        .exists([Id(feed)])
}

/// `Store::allow_host` for code that has the connection already.
pub(super) fn allow_host(
    conn: &Connection,
    feed: Uuid,
    host: &str,
    port: u16,
) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT OR REPLACE INTO allowed_host (feed_id, host, port) VALUES (?1, ?2, ?3)",
        params![Id(feed), host, port],
    )
}

pub(super) fn forget_host(conn: &Connection, feed: Uuid) -> rusqlite::Result<usize> {
    conn.prepare_cached("DELETE FROM allowed_host WHERE feed_id = ?1")?
        .execute([Id(feed)])
}

/// Where a feed stands in the folders.
pub(super) fn places(conn: &Connection, feed: Uuid) -> rusqlite::Result<Vec<Id>> {
    conn.prepare("SELECT id FROM folder_feed WHERE feed_id = ?1 AND deleted_at IS NULL")?
        .query_map([Id(feed)], |row| row.get(0))?
        .collect()
}

/// Takes a feed out of all folders.
pub(super) fn remove_places(conn: &Connection, feed: Uuid, now: &Time) -> rusqlite::Result<usize> {
    conn.prepare_cached(
        "UPDATE folder_feed SET
             deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1 AND deleted_at IS NULL",
    )?
    .execute(params![Id(feed), now])
}

/// The removed feeds that keep this one out of an export: see `private_page`.
fn removed_spellings(conn: &Connection, feed: Uuid) -> rusqlite::Result<Vec<Uuid>> {
    let own = address(conn, feed)?.map(|url| page_key(&url));
    let mut statement = conn.prepare_cached(
        "SELECT feed.id, url, private FROM feed JOIN subscription ON feed_id = feed.id
         WHERE deleted_at IS NOT NULL",
    )?;
    let removed = statement.query_map([], |row| {
        let (Id(id), Link(url)) = (row.get(0)?, row.get(1)?);
        let page = private_page(row, &url)?;
        Ok((page.is_some() && page == own).then_some(id))
    })?;
    Ok(collect_readable(removed)?.0.into_iter().flatten().collect())
}

/// `None` is until the user decides. AI services that were allowed for the feed are not any more.
pub(super) fn set_private(
    conn: &Connection,
    feed: Uuid,
    private: Option<bool>,
    now: &Time,
) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE subscription SET
             private = ?3, ai_allowed = 0, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1",
        params![Id(feed), now, private],
    )
}

/// Unsubscribes from a feed, and does nothing for one that is not followed. Tells how many it were. Undo does not
/// allow AI services again.
pub(super) fn unfollow(conn: &Connection, feed: Uuid, now: &Time) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE subscription SET
             deleted_at = ?2, ai_allowed = 0, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1 AND deleted_at IS NULL",
        params![Id(feed), now],
    )
}

/// `Store::restore_feed` for code that has the connection already.
pub(super) fn restore_feed(conn: &Connection, id: Uuid) -> Result<(), StoreError> {
    change_one(
        conn,
        "UPDATE subscription SET
             updated_at = iif(deleted_at IS NULL, updated_at, ?2),
             device_id = iif(deleted_at IS NULL, device_id, (SELECT id FROM device)),
             deleted_at = NULL
         WHERE feed_id = ?1",
        params![Id(id), Time(Timestamp::now())],
    )
}

/// Runs an update of one row, which must exist.
pub(super) fn change_one(
    conn: &Connection,
    sql: &str,
    params: impl Params,
) -> Result<(), StoreError> {
    match conn.execute(sql, params)? {
        0 => Err(StoreError::NotFound),
        _ => Ok(()),
    }
}

/// The site of a feed as it is stored and shown, without its login and the part after `#`, which can
/// be a token. Also for one that is stored, because older versions of the app kept all. `None` for one that is only an
/// address of the feed itself, or may hold a secret.
pub(crate) fn shown_site(site: &Url, feed: &Url) -> Option<Url> {
    let mut site = without_login(site.clone());
    site.set_fragment(None);
    (!is_spelling_of(&site, feed) && !looks_private(&site)).then_some(site)
}

/// Gives a feed this site, from `shown_site`, if it has none.
pub(super) fn fill_site(
    conn: &Connection,
    feed: Uuid,
    site: Option<&str>,
) -> rusqlite::Result<usize> {
    conn.prepare_cached("UPDATE feed SET site = ?2 WHERE id = ?1 AND site IS NULL")?
        .execute(params![Id(feed), site])
}

/// A name that the user gives a feed or a folder, as it can stand in a file. It can be empty.
pub(super) fn chosen_name(name: &str) -> String {
    clean_name(name.trim()).trim().to_owned()
}

/// The address of a feed, or `None` when it is damaged or unknown.
pub(super) fn address(conn: &Connection, feed: Uuid) -> rusqlite::Result<Option<Url>> {
    let address = conn
        .prepare_cached("SELECT url FROM feed WHERE id = ?1")?
        .query_row([Id(feed)], |row| or_missing(row, 0))
        .optional()?;
    Ok(address.flatten().map(|Link(url)| url))
}

/// Never more of the address than its host, because the rest may hold a token.
pub(crate) fn own_title(title: &str, url: &Url) -> String {
    match title {
        "" => url.host_str().unwrap_or_default(),
        title => title,
    }
    .to_owned()
}

/// What the lists call a feed, as in `FeedInfo::title`. From the columns `name`, `title` and `url`.
pub(super) fn shown_title(row: &Row) -> rusqlite::Result<String> {
    if let Some(name) = or_missing(row, "name")? {
        return Ok(name);
    }
    let title: String = or_missing(row, "title")?.unwrap_or_default();
    Ok(match or_missing(row, "url")? {
        Some(Link(url)) => own_title(&title, &url),
        None => title,
    })
}

/// `shown_title` of one feed.
pub(super) fn title_of(conn: &Connection, id: Uuid) -> rusqlite::Result<String> {
    conn.prepare_cached(
        "SELECT url, title, name FROM feed LEFT JOIN subscription ON feed_id = feed.id
         WHERE feed.id = ?1",
    )?
    .query_row([Id(id)], shown_title)
}

/// From the column `private`, which is null until the user decides.
pub(super) fn is_private(row: &Row, url: &Url) -> rusqlite::Result<bool> {
    Ok(or_missing(row, "private")?.unwrap_or_else(|| looks_private(url)))
}

/// Whether an address is on this computer or the home network, as far as it can be told without DNS: by
/// an IP address that is not public, by a name that never leads elsewhere, or because the user allowed
/// the host for a feed.
pub(super) fn is_at_home(url: &Url, allowed: &HashSet<String>) -> bool {
    url.host().is_some_and(|host| match host {
        Host::Domain(name) => {
            let bare = name.strip_suffix('.').unwrap_or(name);
            allowed.contains(name)
                || bare == "localhost"
                || bare.ends_with(".localhost")
                || bare.ends_with(".local")
        }
        ip => is_private_ip(&ip),
    })
}

/// The most characters of the name of an owner that are shown: hardly any is longer.
const MAX_OWNER: usize = 64;

/// Who answered with a feed, for the user: the host of `site`, and on one that many people share the
/// owner of the pages too, such as `medium.com/@ana`. `None` when the user marked the feed as private, or
/// when it is at home. One that only looks private shows both, because it chose its address and could
/// hide who it is. Any secret is in the rest, which `site_of` leaves out.
pub(super) fn public_site(
    conn: &Connection,
    feed: Uuid,
    site: &Url,
) -> rusqlite::Result<Option<String>> {
    let (Link(url), is_marked): (Link, Option<bool>) = conn
        .prepare_cached(
            "SELECT url, private FROM feed LEFT JOIN subscription ON feed_id = feed.id
             WHERE feed.id = ?1",
        )?
        .query_row([Id(feed)], |row| {
            Ok((row.get("url")?, or_missing(row, "private")?))
        })?;
    let allowed = allowed_hosts(conn)?;
    if is_marked == Some(true) || [&url, site].iter().any(|url| is_at_home(url, &allowed)) {
        return Ok(None);
    }
    let host = host_of(site);
    let owner = site_of(site).and_then(|site| plain(site.path().trim_end_matches('/'), MAX_OWNER));
    Ok(Some(format!("{host}{}", owner.unwrap_or_default())))
}

/// The hosts that the user allowed for any feed, for `is_at_home`.
pub(super) fn allowed_hosts(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    let mut statement = conn.prepare_cached("SELECT DISTINCT host FROM allowed_host")?;
    let hosts = collect_readable(statement.query_map([], |row| row.get(0))?)?.0;
    Ok(hosts.into_iter().collect())
}

/// The `page_key` that a private feed keeps out of exports, whichever feed has it. `None` for one that
/// is not private, and for one that is so without a mark, only by what `page_key` ignores, such as a
/// login: a file could otherwise keep out a feed that has the same address without it.
pub(super) fn private_page(row: &Row, url: &Url) -> rusqlite::Result<Option<String>> {
    let is_private = is_private(row, &without_login(without_tracking(url)))?;
    Ok(is_private.then(|| page_key(url)))
}

/// From the column `interval_s`. A damaged one is measured again.
pub(super) fn measured(row: &Row) -> rusqlite::Result<Option<Duration>> {
    let seconds: Option<u32> = or_missing(row, "interval_s")?;
    Ok(seconds.map(|seconds| Duration::from_secs(seconds.into())))
}

/// A time that the rest of its row can do without.
pub(super) fn time(row: &Row, column: &str) -> rusqlite::Result<Option<Timestamp>> {
    Ok(or_missing(row, column)?.map(|Time(time)| time))
}

/// Without a first day, a feed has not worked since it stopped at the latest.
fn stopped(row: &Row) -> rusqlite::Result<Option<Stopped>> {
    let since = time(row, "failing_since")?;
    let at = time(row, "stopped_at")?;
    Ok(at.map(|at| Stopped {
        at,
        since: since.unwrap_or(at),
    }))
}

pub(super) fn fetch_state(conn: &Connection, feed: Uuid) -> Result<FetchState, StoreError> {
    let mut statement = conn.prepare_cached(
        "SELECT etag, last_modified, next_at, coalesce(failures, 0), moved_to, last_error,
             paused_until, interval_s,
             failing_since, failing_days, gone_days, counted_at, stopped_at
         FROM feed LEFT JOIN fetch_state ON feed_id = id
         WHERE id = ?1",
    )?;
    let state = statement.query_row([Id(feed)], |row| {
        Ok(FetchState {
            etag: row.get(0)?,
            last_modified: row.get(1)?,
            next_at: row.get::<_, Option<Time>>(2)?.map(|time| time.0),
            failures: row.get(3)?,
            moved_to: row.get::<_, Option<Link>>(4)?.map(|link| link.0),
            last_error: row.get(5)?,
            paused_until: row.get::<_, Option<Time>>(6)?.map(|time| time.0),
            interval: measured(row)?,
            failing: Failing {
                since: time(row, "failing_since")?,
                days: or_missing(row, "failing_days")?.unwrap_or_default(),
                gone_days: or_missing(row, "gone_days")?.unwrap_or_default(),
                counted_at: time(row, "counted_at")?,
            },
            stopped_at: time(row, "stopped_at")?,
        })
    });
    // One that is damaged counts as none, so that the feed is asked and gets a new one.
    let state = readable(state.optional())?;
    state
        .unwrap_or(Some(FetchState::default()))
        .ok_or(StoreError::NotFound)
}

/// Leaves alone what a `FetchState` does not hold.
/// A feed that stopped and works again also has its icon looked for at once, if it has none.
pub(super) fn set_fetch_state(
    conn: &Connection,
    feed: Uuid,
    s: &FetchState,
) -> Result<(), StoreError> {
    if s.stopped_at.is_none() && has_stopped(conn, feed)? {
        look_again(conn, feed)?;
    }
    let mut statement = conn.prepare_cached(
        "INSERT INTO fetch_state (
             feed_id, etag, last_modified, next_at, failures, moved_to, last_error,
             paused_until, interval_s,
             failing_since, failing_days, gone_days, counted_at, stopped_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT (feed_id) DO UPDATE SET
             etag = excluded.etag,
             last_modified = excluded.last_modified,
             next_at = excluded.next_at,
             failures = excluded.failures,
             moved_to = excluded.moved_to,
             last_error = excluded.last_error,
             paused_until = excluded.paused_until,
             interval_s = excluded.interval_s,
             failing_since = excluded.failing_since,
             failing_days = excluded.failing_days,
             gone_days = excluded.gone_days,
             counted_at = excluded.counted_at,
             stopped_at = excluded.stopped_at",
    )?;
    let saved = statement.execute(params![
        Id(feed),
        s.etag,
        s.last_modified,
        s.next_at.map(Time),
        s.failures,
        s.moved_to.as_ref().map(Url::as_str),
        s.last_error,
        s.paused_until.map(Time),
        s.interval
            .map(|interval| u32::try_from(interval.as_secs()).unwrap_or(u32::MAX)),
        s.failing.since.map(Time),
        s.failing.days,
        s.failing.gone_days,
        s.failing.counted_at.map(Time),
        s.stopped_at.map(Time),
    ]);
    saved.map_err(not_found)?;
    Ok(())
}

impl ToSql for FeedError {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            FeedError::NotAFeed => "not_a_feed",
            FeedError::InvalidLink => "invalid_link",
            FeedError::BlockedAddress => "blocked_address",
            FeedError::NotFound => "not_found",
            FeedError::Gone => "gone",
            FeedError::OtherFeed => "other_feed",
            FeedError::Network => "network",
            FeedError::Timeout => "timeout",
            FeedError::TooLarge => "too_large",
            FeedError::Refused => "refused",
            FeedError::Server => "server",
            FeedError::Storage => "storage",
            FeedError::Unknown => "unknown",
        };
        name.to_sql(to)
    }
}

impl FromSql for FeedError {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Ok(match value.as_str()? {
            "not_a_feed" => FeedError::NotAFeed,
            "invalid_link" => FeedError::InvalidLink,
            "blocked_address" => FeedError::BlockedAddress,
            "not_found" => FeedError::NotFound,
            "gone" => FeedError::Gone,
            "other_feed" => FeedError::OtherFeed,
            "network" => FeedError::Network,
            "timeout" => FeedError::Timeout,
            "too_large" => FeedError::TooLarge,
            "refused" => FeedError::Refused,
            "server" => FeedError::Server,
            "storage" => FeedError::Storage,
            // Also a name from a newer version of the app.
            _ => FeedError::Unknown,
        })
    }
}
