//! How often each feed is checked.

use jiff::Timestamp;
use rusqlite::params;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use serde::Deserialize;
use serde::de::IntoDeserializer;
use serde::de::value::{Error as ValueError, StrDeserializer};
use uuid::Uuid;

use super::{Id, Store, StoreError, Time, to_sql_error};
use crate::settings::Interval;

impl Store {
    /// Chooses how often to check a feed. `None` is as the app does.
    pub fn set_feed_interval(
        &self,
        id: Uuid,
        interval: Option<Interval>,
    ) -> Result<(), StoreError> {
        self.change_subscription(
            "UPDATE subscription SET
                 check_interval = ?3, updated_at = ?2, device_id = (SELECT id FROM device)
             WHERE feed_id = ?1 AND deleted_at IS NULL",
            params![Id(id), Time(Timestamp::now()), interval],
        )
    }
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
