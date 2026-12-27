//! SQLite storage, and the only module that contains SQL.

mod articles;
mod feeds;
mod migrations;

use std::path::Path;
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use jiff::Timestamp;
use rusqlite::config::DbConfig;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, ffi};
use url::Url;
use uuid::Uuid;

pub(crate) use articles::fnv1a;
pub use articles::{Article, ArticleSummary, ContentSource, NewItem, Saved, normalize_link};
pub use feeds::{Feed, FetchState};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the database failed")]
    Database(#[from] rusqlite::Error),
    #[error("there is no such feed or article")]
    NotFound,
    #[error("the database was made by a newer version of the app")]
    TooNew,
}

/// For a write that refers to an ID from the caller: a broken reference means that the feed or
/// article does not exist.
fn not_found(error: rusqlite::Error) -> StoreError {
    match error.sqlite_error() {
        Some(cause) if cause.extended_code.get() == ffi::SQLITE_CONSTRAINT_FOREIGNKEY => {
            StoreError::NotFound
        }
        _ => StoreError::Database(error),
    }
}

/// The database. Its methods block, and run one at a time.
pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    /// Opens the database at `path`, creating or migrating it when needed.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        Self::open_with(path, migrations::MIGRATIONS)
    }

    fn open_with(path: &Path, migrations: &[&str]) -> Result<Store, StoreError> {
        let mut conn = Connection::open(path)?;
        // Room for every statement of this module. The default is 16.
        conn.set_prepared_statement_cache_capacity(32);
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // Off while migrating, because rebuilding a table would delete the rows that refer to it.
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, false)?;
        migrations::migrate(&mut conn, path, migrations)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, true)?;
        conn.execute(
            "INSERT INTO device (only_row, id) VALUES (1, ?1) ON CONFLICT DO NOTHING",
            [Id(Uuid::now_v7())],
        )?;
        Ok(Store {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic elsewhere left no half-made change: an open transaction rolls back.
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// An ID as its 16 bytes.
struct Id(Uuid);

impl ToSql for Id {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        self.0.as_bytes().to_sql(to)
    }
}

impl FromSql for Id {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        <[u8; 16]>::column_result(value).map(|bytes| Id(Uuid::from_bytes(bytes)))
    }
}

/// A link read from text.
struct Link(Url);

impl FromSql for Link {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        parse(value).map(Link)
    }
}

/// A time as text. It always has nine decimals, because only text of one length sorts by time.
struct Time(Timestamp);

impl ToSql for Time {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        format!("{:.9}", self.0).to_sql(to)
    }
}

impl FromSql for Time {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        parse(value).map(Time)
    }
}

/// Parses stored text. The parser's own error is dropped, because it could repeat a private value.
fn parse<T: FromStr>(value: ValueRef<'_>) -> FromSqlResult<T> {
    value
        .as_str()?
        .parse()
        .map_err(|_| FromSqlError::InvalidType)
}
