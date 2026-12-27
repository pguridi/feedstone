//! Queries for the settings, which are one JSON value.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::{Id, Store, StoreError, Time, to_sql_error};
use crate::settings::Settings;

impl Store {
    /// The user's settings, which are the defaults until some are saved.
    pub fn settings(&self) -> Result<Settings, StoreError> {
        let conn = self.conn();
        let stored: Option<String> = conn
            .prepare_cached("SELECT value FROM setting WHERE deleted_at IS NULL")?
            .query_row([], |row| row.get(0))
            .optional()?;
        Ok(stored.map_or_else(Settings::default, |json| Settings::from_stored(&json)))
    }

    /// Saves the settings and returns them as saved, within their limits. Saving the same again
    /// writes nothing.
    pub fn save_settings(&self, settings: &Settings) -> Result<Settings, StoreError> {
        let settings = settings.clone().within_limits();
        let json = serde_json::to_string(&settings).map_err(to_sql_error)?;
        self.conn()
            .prepare_cached(
                "INSERT INTO setting (id, value, updated_at, device_id)
                 VALUES (?1, ?2, ?3, (SELECT id FROM device))
                 ON CONFLICT (only_row) DO UPDATE SET
                     value = excluded.value,
                     updated_at = excluded.updated_at,
                     device_id = excluded.device_id,
                     deleted_at = NULL
                 WHERE value <> excluded.value OR deleted_at IS NOT NULL",
            )?
            .execute(params![Id(Uuid::now_v7()), json, Time(Timestamp::now())])?;
        Ok(settings)
    }
}
