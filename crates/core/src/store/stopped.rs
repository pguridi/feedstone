//! Counts the days on which a feed failed.

use jiff::{SignedDuration, Timestamp};
use rusqlite::{TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::address::is_followed;
use super::feeds::{FetchState, address, allowed_hosts, fetch_state, is_at_home, set_fetch_state};
use super::{Id, Store, StoreError, normalize_link};
use crate::extract::metadata::{is_home, without_login};

/// How often a stopped feed is asked, and for how long a feed fails before it stops.
pub(crate) const MONTH: SignedDuration = SignedDuration::from_hours(30 * 24);
/// The least time between two days that count. Less than 24 hours, because a feed is asked at another
/// time each day.
const DAY: SignedDuration = SignedDuration::from_hours(20);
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

impl Store {
    /// Counts a day of failure, at most one in 20 hours, and stops the feed when it is enough. Starts
    /// from the state that is stored now, as `fail_fetch` does and after it: a feed that works by now, or
    /// was followed again, is not counted. Neither is one at home, whose server may be off for a holiday.
    pub fn count_failure(&self, feed: Uuid, sign: Sign, now: Timestamp) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(url) = address(&tx, feed)? else {
            return Ok(());
        };
        if !is_followed(&tx, feed)? || is_at_home(&url, &allowed_hosts(&tx)?) {
            return Ok(());
        }
        let stored = fetch_state(&tx, feed)?;
        let mut state = stored.clone();
        if state.last_error.is_none() {
            return Ok(());
        }
        let failing = &mut state.failing;
        // A later time is from a clock that was ahead.
        let past = |time: Timestamp| time.min(now);
        let since = past(failing.since.unwrap_or(now));
        let before = failing.counted_at.map(past);
        let passed = before.map(|before| now.duration_since(before));
        let is_new_day = passed.is_none_or(|passed| passed >= DAY);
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
        let is_sure = passed.is_some_and(|passed| passed <= MONTH);
        if state.stopped_at.is_none() && is_dead && is_sure {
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

    /// Whether the feed has an entry with one of these IDs or links, or never had any entry. A link to
    /// the start page of a site says nothing about an entry.
    pub fn knows_any(
        &self,
        feed: Uuid,
        entries: &[(&str, Option<&Url>)],
    ) -> Result<bool, StoreError> {
        let conn = self.conn();
        let mut any = conn.prepare_cached("SELECT 1 FROM item WHERE feed_id = ?1")?;
        if !any.exists([Id(feed)])? {
            return Ok(true);
        }
        let mut by_key =
            conn.prepare_cached("SELECT 1 FROM item WHERE feed_id = ?1 AND item_key = ?2")?;
        let mut by_link =
            conn.prepare_cached("SELECT 1 FROM item WHERE feed_id = ?1 AND normalized_link = ?2")?;
        for (key, link) in entries {
            if by_key.exists(params![Id(feed), key])? {
                return Ok(true);
            }
            let link = link.filter(|link| !is_home(link));
            // As it is stored.
            let link = link.map(|link| normalize_link(&without_login(link.clone())));
            // Without a link nothing is equal to it.
            if by_link.exists(params![Id(feed), link])? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Tells which addresses are at home, as in `FeedInfo`.
    pub(crate) fn homes(&self) -> Result<impl Fn(&Url) -> bool + use<>, StoreError> {
        let allowed = allowed_hosts(&self.conn())?;
        Ok(move |url: &Url| is_at_home(url, &allowed))
    }
}
