//! How often each feed is checked.

use jiff::Timestamp;
use rusqlite::params;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use uuid::Uuid;

use super::{Id, Store, StoreError, Time};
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

impl ToSql for Interval {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            Interval::Automatic => "automatic",
            Interval::M15 => "m15",
            Interval::M30 => "m30",
            Interval::H1 => "h1",
            Interval::H3 => "h3",
            Interval::H12 => "h12",
            Interval::H24 => "h24",
        };
        name.to_sql(to)
    }
}

impl FromSql for Interval {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Ok(match value.as_str()? {
            "automatic" => Interval::Automatic,
            "m15" => Interval::M15,
            "m30" => Interval::M30,
            "h1" => Interval::H1,
            "h3" => Interval::H3,
            "h12" => Interval::H12,
            "h24" => Interval::H24,
            _ => return Err(FromSqlError::InvalidType),
        })
    }
}
