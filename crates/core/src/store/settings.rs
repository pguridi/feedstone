//! Queries for the settings, which are one JSON value.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

use super::schedule::hasten;
use super::{Id, Json, Store, StoreError, Time, readable};
use crate::settings::Settings;

impl Store {
    /// The user's settings, which are the defaults until some are saved.
    pub fn settings(&self) -> Result<Settings, StoreError> {
        Ok(stored(&self.conn())?)
    }

    /// Saves the settings and returns them as saved, within their limits. Saving the same again
    /// writes nothing. When feeds are to be checked more often, that counts from now.
    pub fn save_settings(&self, settings: &Settings) -> Result<Settings, StoreError> {
        let settings = settings.clone().within_limits();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = stored(&tx)?.interval;
        tx.prepare_cached(
            "INSERT INTO setting (id, value, updated_at, device_id)
                 VALUES (?1, ?2, ?3, (SELECT id FROM device))
                 ON CONFLICT (only_row) DO UPDATE SET
                     value = excluded.value,
                     updated_at = excluded.updated_at,
                     device_id = excluded.device_id,
                     deleted_at = NULL
                 WHERE value <> excluded.value OR deleted_at IS NOT NULL",
        )?
        .execute(params![
            Id(Uuid::now_v7()),
            Json(&settings),
            Time(Timestamp::now())
        ])?;
        if settings.interval != before {
            hasten(&tx, settings.interval, None)?;
        }
        tx.commit()?;
        Ok(settings)
    }
}

pub(super) fn stored(conn: &Connection) -> rusqlite::Result<Settings> {
    let stored = conn
        .prepare_cached("SELECT value FROM setting WHERE deleted_at IS NULL")?
        .query_row([], |row| row.get::<_, String>(0))
        .optional();
    let stored = readable(stored)?.flatten();
    Ok(stored.map_or_else(Settings::default, |json| Settings::from_stored(&json)))
}
