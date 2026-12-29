//! Counts the days on which a feed failed.

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::address::is_followed;
use super::articles::title_key;
use super::feeds::{
    Failing, FetchState, address, allowed_hosts, fetch_state, is_at_home, set_fetch_state,
    shown_site,
};
use super::pictures::forget_icon;
use super::{Id, Store, StoreError, Time, normalize_link};
use crate::extract::metadata::{is_home, without_login};

/// How often a stopped feed is asked, and for how long a feed fails before it stops.
pub(crate) const MONTH: SignedDuration = SignedDuration::from_hours(30 * 24);
/// The least time between two days that count. Less than 24 hours, because a feed is asked at another
/// time each day. With 410 three days are enough, so those are whole ones.
const DAY: SignedDuration = SignedDuration::from_hours(20);
const GONE_DAY: SignedDuration = SignedDuration::from_hours(24);
/// On how many days a feed fails before it stops, and how many are enough when it is gone for good.
const DAYS: u32 = 10;
const GONE_DAYS: u32 = 3;

/// What a failure says about a feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// Its site says that it is gone for good.
    Gone,
    Failed,
}

/// What tells an entry of a feed from the others.
#[derive(Clone, Copy, Debug)]
pub struct Traits<'a> {
    pub key: &'a str,
    pub link: Option<&'a Url>,
    pub title: Option<&'a str>,
    pub published: Option<Timestamp>,
}

impl Failing {
    /// When a day was last counted. A later time than now is from a clock that was ahead.
    pub(crate) fn last_counted(&self, now: Timestamp) -> Option<Timestamp> {
        self.counted_at.map(|counted_at| counted_at.min(now))
    }
}

impl Store {
    /// Counts a day of failure, at most one in 20 hours, and stops the feed when it is enough. Starts
    /// from the state that is stored now, as `fail_fetch` does and after it: a feed that works by now, or
    /// was followed again, is not counted. Neither is one at home, whose server may be off for a holiday,
    /// nor one that has stopped.
    pub fn count_failure(&self, feed: Uuid, sign: Sign, now: Timestamp) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(stored) = countable(&tx, feed)? else {
            return Ok(());
        };
        let mut state = stored.clone();
        let is_new_day = is_new_day(&stored, sign, now);
        let failing = &mut state.failing;
        // Not later than now, for the same reason as in `last_counted`.
        let since = failing.since.unwrap_or(now).min(now);
        let before = failing.last_counted(now);
        failing.since = Some(since);
        failing.days = failing.days.saturating_add(is_new_day.into());
        failing.gone_days = match sign {
            Sign::Gone => failing.gone_days.saturating_add(is_new_day.into()),
            Sign::Failed => 0,
        };
        failing.counted_at = if is_new_day { Some(now) } else { before };
        let is_dead = failing.gone_days >= GONE_DAYS
            || failing.days >= DAYS && now.duration_since(since) >= MONTH;
        // After so long a pause the clock may be wrong, so another day has to say the same.
        let is_sure = before.is_some_and(|before| now.duration_since(before) <= MONTH);
        if is_dead && is_sure {
            state.stopped_at = Some(now);
            state.next_at = Some(now + MONTH);
        }
        // Most failures are on a day that counts already.
        if state != stored {
            set_fetch_state(&tx, feed, &state)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Whether `count_failure` would count a day.
    pub(crate) fn would_count(
        &self,
        feed: Uuid,
        sign: Sign,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        let state = countable(&self.conn(), feed)?;
        Ok(state.is_some_and(|state| is_new_day(&state, sign, now)))
    }

    /// Changes the state that is stored now, or leaves it when `change` gives none. In one transaction,
    /// because the user may follow the feed again at any time. Tells whether it changed.
    pub(crate) fn change_fetch(
        &self,
        feed: Uuid,
        change: impl FnOnce(FetchState) -> Option<FetchState>,
    ) -> Result<bool, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(state) = change(fetch_state(&tx, feed)?) else {
            return Ok(false);
        };
        set_fetch_state(&tx, feed, &state)?;
        tx.commit()?;
        Ok(true)
    }

    /// Whether the feed has one of these entries. An ID or a link alone does not tell: a feed can use an
    /// ID again, and whoever buys a domain begins with post number 1, too. The date has to agree, or the
    /// title when one of the two has no date, or else both the ID and the link. A link to the start page of
    /// a site says nothing, and neither does one that is the ID.
    pub fn knows_any(&self, feed: Uuid, entries: &[Traits<'_>]) -> Result<bool, StoreError> {
        // `item` has an index for each, and SQLite would use only one of them for both in one query.
        let conn = self.conn();
        let mut by_key = conn.prepare_cached(
            "SELECT 1 FROM item WHERE feed_id = ?1 AND item_key = ?2 AND CASE
                 WHEN published IS NOT NULL AND ?3 IS NOT NULL THEN published = ?3
                 WHEN title_key IS NOT NULL AND ?4 IS NOT NULL THEN title_key = ?4
                 ELSE normalized_link = ?5 END",
        )?;
        // All of it is in the index, because many entries may have one link.
        let mut by_link = conn.prepare_cached(
            "SELECT 1 FROM item WHERE feed_id = ?1 AND normalized_link = ?2 AND CASE
                 WHEN published IS NOT NULL AND ?3 IS NOT NULL THEN published = ?3
                 ELSE title_key = ?4 END",
        )?;
        for entry in entries {
            let link = entry.link.filter(|link| !is_home(link));
            // As it is stored.
            let link = link.map(|link| normalize_link(&without_login(link.clone())));
            let key = Url::parse(entry.key).ok().map(|key| normalize_link(&key));
            // It says no more than the ID then.
            let other = link.as_ref().filter(|link| key.as_ref() != Some(link));
            let title = entry.title.and_then(title_key);
            let date = entry.published.map(Time);
            if by_key.exists(params![Id(feed), entry.key, date, title, other])?
                || by_link.exists(params![Id(feed), link, date, title])?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Notes that the user follows a feed that seems to be another one than before: see `has_new_owner`. `site`
    /// is the one that it names now.
    pub(crate) fn note_new_owner(&self, feed: Uuid, site: Option<&Url>) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        note_new_owner(&tx, feed, site)?;
        tx.commit()?;
        Ok(())
    }

    /// Tells which addresses are at home, as in `FeedInfo`.
    pub(crate) fn homes(&self) -> Result<impl Fn(&Url) -> bool + use<>, StoreError> {
        let allowed = allowed_hosts(&self.conn())?;
        Ok(move |url: &Url| is_at_home(url, &allowed))
    }
}

/// `Store::note_new_owner` for code that has a transaction already. The old site goes also when there is no
/// other, because it is that of the old owner, and so is its icon.
pub(super) fn note_new_owner(
    tx: &Transaction,
    feed: Uuid,
    site: Option<&Url>,
) -> rusqlite::Result<()> {
    forget_icon(tx, feed)?;
    let now = Time(Timestamp::now());
    let own = address(tx, feed)?;
    let site = site.zip(own).and_then(|(site, own)| shown_site(site, &own));
    tx.prepare_cached("UPDATE feed SET new_owner_at = ?2, site = ?3 WHERE id = ?1")?
        .execute(params![Id(feed), now, site.as_ref().map(Url::as_str)])?;
    tx.prepare_cached(
        "INSERT OR IGNORE INTO feed_owner (feed_id, since) SELECT id, ?2 FROM feed WHERE id = ?1",
    )?
    .execute(params![Id(feed), now])?;
    Ok(())
}

/// Both as they are stored.
#[derive(Clone, Debug, Default)]
pub(super) struct OwnerAndSite {
    /// When the address of the feed may have got another owner.
    pub since: Option<String>,
    pub site: Option<String>,
}

pub(super) fn owner_and_site(conn: &Connection, feed: Uuid) -> rusqlite::Result<OwnerAndSite> {
    conn.prepare_cached("SELECT new_owner_at, site FROM feed WHERE id = ?1")?
        .query_row([Id(feed)], |row| {
            let (since, site) = (row.get(0)?, row.get(1)?);
            Ok(OwnerAndSite { since, site })
        })
}

/// Puts back the owner and the site from `before`, unless another owner was noted since `after`. A site that came
/// since then stays. Articles from before count as the feed's own again, and the icon that came meanwhile may be of
/// somebody else, so it goes. The feed is read whole next time, because it names its picture.
pub(super) fn take_back_new_owner(
    tx: &Transaction,
    feed: Uuid,
    after: &OwnerAndSite,
    before: &OwnerAndSite,
) -> rusqlite::Result<()> {
    let changed = tx
        .prepare_cached(
            "UPDATE feed SET new_owner_at = ?3, site = iif(site IS ?5, ?4, site)
             WHERE id = ?1 AND new_owner_at IS ?2",
        )?
        .execute(params![
            Id(feed),
            after.since,
            before.since,
            before.site,
            after.site
        ])?;
    if changed > 0 {
        forget_icon(tx, feed)?;
        tx.prepare_cached(
            "DELETE FROM feed_owner WHERE feed_id = ?1 AND since > ifnull(?3, '') AND since <= ?2",
        )?
        .execute(params![Id(feed), after.since, before.since])?;
        tx.prepare_cached(
            "UPDATE fetch_state SET etag = NULL, last_modified = NULL WHERE feed_id = ?1",
        )?
        .execute([Id(feed)])?;
    }
    Ok(())
}

/// Whether the address of a feed may have got another owner after this moment.
pub(super) fn has_new_owner(
    conn: &Connection,
    feed: Uuid,
    since: Timestamp,
) -> rusqlite::Result<bool> {
    conn.prepare_cached("SELECT 1 FROM feed WHERE id = ?1 AND new_owner_at > ?2")?
        .exists(params![Id(feed), Time(since)])
}

/// Whether the feed surely had one owner from the one moment to the other.
pub(super) fn had_one_owner(
    conn: &Connection,
    feed: Uuid,
    one: Timestamp,
    other: Timestamp,
) -> rusqlite::Result<bool> {
    let changed = conn
        .prepare_cached(
            "SELECT 1 FROM feed_owner
             WHERE feed_id = ?1 AND since > ?2 AND (since <= ?3 OR may_hide_others)",
        )?
        .exists(params![
            Id(feed),
            Time(one.min(other)),
            Time(one.max(other))
        ])?;
    Ok(!changed)
}

/// The state of a feed whose failures count: see `Store::count_failure`.
fn countable(conn: &Connection, feed: Uuid) -> Result<Option<FetchState>, StoreError> {
    let Some(url) = address(conn, feed)? else {
        return Ok(None);
    };
    if !is_followed(conn, feed)? || is_at_home(&url, &allowed_hosts(conn)?) {
        return Ok(None);
    }
    let state = fetch_state(conn, feed)?;
    let is_failing = state.last_error.is_some() && state.stopped_at.is_none();
    Ok(is_failing.then_some(state))
}

/// Whether a failure is on another day than the last one that counted.
fn is_new_day(state: &FetchState, sign: Sign, now: Timestamp) -> bool {
    let day = match sign {
        Sign::Gone => GONE_DAY,
        Sign::Failed => DAY,
    };
    let last = state.failing.last_counted(now);
    last.is_none_or(|last| now.duration_since(last) >= day)
}
