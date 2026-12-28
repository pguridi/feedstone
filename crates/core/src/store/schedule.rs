//! How often each feed is checked.

use std::time::Duration;

use jiff::Timestamp;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde::de::IntoDeserializer;
use serde::de::value::{Error as ValueError, StrDeserializer};
use uuid::Uuid;

use super::feeds::{change_subscription, measured};
use super::settings::stored;
use super::{FeedError, Id, Store, StoreError, Time, collect_readable, or_missing, to_sql_error};
use crate::settings::{Interval, in_use};

impl Store {
    /// Chooses how often to check a feed. `None` is as the app does. A shorter choice counts from
    /// now, and a longer one from the next check.
    pub fn set_feed_interval(
        &self,
        id: Uuid,
        interval: Option<Interval>,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        change_subscription(
            &tx,
            "UPDATE subscription SET
                 check_interval = ?3, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE feed_id = ?1 AND deleted_at IS NULL",
            params![Id(id), Time(Timestamp::now()), interval],
        )?;
        hasten(&tx, stored(&tx)?.interval, Some(id))?;
        tx.commit()?;
        Ok(())
    }

    /// Brings forward each check that is later than its interval allows, which comes from a clock that
    /// was ahead.
    pub(crate) fn hasten_all(&self) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        hasten(&tx, stored(&tx)?.interval, None)?;
        tx.commit()?;
        Ok(())
    }

    /// Makes feeds due that only failed because this computer was offline, for when it may be back, and
    /// those that worked before and failed once: a hotel's login page may have answered another feed.
    /// Answers how many, with those that were due already. More failures and a pause stay as they are.
    pub fn hasten_offline(&self) -> Result<usize, StoreError> {
        let hastened = self.conn().execute(
            "UPDATE fetch_state SET next_at = ?1
             WHERE (failures = 0 OR failures = 1 AND interval_s IS NOT NULL)
                 AND last_error IN (?2, ?3)
                 AND (paused_until IS NULL OR paused_until <= ?1)
                 AND feed_id IN (SELECT feed_id FROM subscription WHERE deleted_at IS NULL)",
            params![
                Time(Timestamp::now()),
                FeedError::Network,
                FeedError::Timeout
            ],
        )?;
        Ok(hastened)
    }

    /// The interval in use for a feed, whose posts ask for this one.
    pub(crate) fn interval_in_use(
        &self,
        feed: Uuid,
        measured: Option<Duration>,
    ) -> Result<Duration, StoreError> {
        let app = self.settings()?.interval;
        let own = self
            .conn()
            .prepare_cached("SELECT check_interval FROM subscription WHERE feed_id = ?1")?
            .query_row([Id(feed)], |row| or_missing(row, 0))
            .optional()?;
        Ok(in_use(own.flatten(), app, measured))
    }
}

/// Brings the next check of a feed forward when the interval in use is shorter than what is left.
/// Without a feed, of all. A pause and the wait after a failure stay as they are.
pub(super) fn hasten(
    tx: &Transaction,
    app: Interval,
    feed: Option<Uuid>,
) -> Result<(), StoreError> {
    let now = Timestamp::now();
    let mut statement = tx.prepare_cached(
        "SELECT feed_id, next_at, interval_s, check_interval
         FROM fetch_state JOIN subscription USING (feed_id)
         WHERE deleted_at IS NULL AND failures = 0
             AND (paused_until IS NULL OR paused_until <= ?1)
             AND (?2 IS NULL OR feed_id = ?2)",
    )?;
    let planned = statement.query_map(params![Time(now), feed.map(Id)], |row| {
        let Id(feed) = row.get("feed_id")?;
        let next: Option<Time> = or_missing(row, "next_at")?;
        let interval = in_use(or_missing(row, "check_interval")?, app, measured(row)?);
        Ok((feed, next, now + interval))
    })?;
    for (feed, next, sooner) in collect_readable(planned)?.0 {
        // Without a time it is due already.
        if next.is_some_and(|Time(next)| next > sooner) {
            tx.prepare_cached("UPDATE fetch_state SET next_at = ?2 WHERE feed_id = ?1")?
                .execute(params![Id(feed), Time(sooner)])?;
        }
    }
    Ok(())
}

/// As the text that serde gives it, which the settings have too.
impl ToSql for Interval {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = serde_json::to_value(self).map_err(to_sql_error)?;
        name.as_str().to_sql(to)
    }
}

impl FromSql for Interval {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let name: StrDeserializer<ValueError> = value.as_str()?.into_deserializer();
        Interval::deserialize(name).map_err(|_| FromSqlError::InvalidType)
    }
}
