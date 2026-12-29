//! SQLite storage, and the only module that contains SQL.

mod address;
pub mod ai;
mod articles;
mod catalogue;
mod counts;
mod feeds;
mod folders;
mod forest;
mod home;
mod images;
mod lists;
mod merge;
mod migrations;
pub(crate) mod pictures;
mod position;
mod positions;
mod replace;
mod schedule;
mod search;
mod server_feeds;
mod settings;
mod states;
mod stopped;
mod sync;
mod topics;
mod versions;

use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::config::DbConfig;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, ErrorCode, OpenFlags, Row, RowIndex, ffi};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::watch;
use url::Url;
use uuid::Uuid;

pub(crate) use address::is_spelling_of;
pub use articles::{
    Article, ArticleSource, ArticleSummary, Comment, ContentSource, FeedVersion, NewItem, NewPage,
    Saved, normalize_link,
};
pub(crate) use articles::{start_of_descriptions, start_of_words};
pub use catalogue::Mark;
pub use counts::Unread;
pub use feeds::{Failing, Feed, FeedError, FeedInfo, FeedOptions, FetchState, Stopped};
pub(crate) use feeds::{own_title, shown_site};
pub use folders::{Added, NewFeed, Node, Outline, RemovedFolder};
pub use lists::ListId;
pub use pictures::{CardPictures, IconsLeft};
pub use replace::Replaced;
pub use server_feeds::{
    Comparison, FirstChoice, ListTaken, MaybeSame, ServerFeeds, Taken, ToSend, WaitingFeed,
};
pub(crate) use stopped::MONTH;
pub use stopped::{Sign, Traits};
pub use sync::{NewServer, Server, Stop, Waits};
pub use topics::{FeedTopic, Topics};
pub use versions::{ComparedText, History, KeptVersion, VersionInfo, Waiting, Why};

/// How long `open` waits for another process that is creating the database. The same as the wait
/// of `rusqlite` for any other lock.
const MAX_WAIT: Duration = Duration::from_secs(5);

/// How large the file beside the database, with the recent changes, may stay once nobody reads them.
const MAX_JOURNAL: i64 = 16 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the database failed")]
    Database(#[from] rusqlite::Error),
    #[error("there is no such feed, article or folder")]
    NotFound,
    /// A folder inside itself or too deep, an empty name, the last place of a feed, or an unknown topic.
    #[error("the change is not allowed")]
    NotAllowed,
    /// For a search, which nobody waits for any more.
    #[error("a newer search took its place")]
    Superseded,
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

fn to_sql_error(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(error.into())
}

/// How many rows a list left out because they are damaged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// By the last call of `latest`, `home`, `more_priority`, `saved` or `articles_in`.
    pub articles: usize,
    /// By the last call of `feeds` or `feed_infos`.
    pub feeds: usize,
}

/// The database. Its methods block, and run one at a time, except `search`, `unread` and `card_pictures`: these have
/// connections of their own, which only read, so that nothing waits for them.
pub struct Store {
    searches: search::Searches,
    counts: Mutex<Connection>,
    /// After the others, so that it is closed last: only one that can write tidies up the files.
    conn: Mutex<Connection>,
    /// Since the topics or that of a feed changed, until the user sees Home. Taken after `conn`, where both are needed.
    choice: Mutex<Option<Choice>>,
    skipped_articles: AtomicUsize,
    skipped_feeds: AtomicUsize,
    /// See `ai::Store::change_ai`.
    ended_ai_waits: watch::Sender<()>,
}

/// The user is choosing topics, or giving them to feeds, one by one.
#[derive(Default)]
struct Choice {
    /// The day of a refresh that ended meanwhile, if its set waits for that.
    refreshed: Option<Date>,
}

impl Store {
    /// Opens the database at `path`, creating or migrating it when needed.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        let store = Self::open_with(path, migrations::MIGRATIONS)?;
        // Needs the tables of every migration.
        lists::watch(&store.conn())?;
        ai::forget_feeds(&store.conn(), Timestamp::now())?;
        Ok(store)
    }

    fn open_with(path: &Path, migrations: &[&str]) -> Result<Store, StoreError> {
        make_private(path);
        let mut conn = Connection::open(path)?;
        configure(&conn)?;
        use_wal(&conn)?;
        conn.pragma_update(None, "journal_size_limit", MAX_JOURNAL)?;
        // Off while migrating, because rebuilding a table would delete the rows that refer to it.
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, false)?;
        migrations::migrate(&mut conn, path, migrations)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, true)?;
        conn.execute(
            "INSERT INTO device (only_row, id) VALUES (1, ?1) ON CONFLICT DO NOTHING",
            [Id(Uuid::now_v7())],
        )?;
        Ok(Store {
            searches: search::Searches::new(open_reader(path)?),
            counts: Mutex::new(open_reader(path)?),
            conn: Mutex::new(conn),
            choice: Mutex::new(None),
            skipped_articles: AtomicUsize::new(0),
            skipped_feeds: AtomicUsize::new(0),
            ended_ai_waits: watch::Sender::default(),
        })
    }

    /// What the lists left out. It says nothing about the content, so it can be logged.
    pub fn skipped(&self) -> Skipped {
        Skipped {
            articles: self.skipped_articles.load(Ordering::Relaxed),
            feeds: self.skipped_feeds.load(Ordering::Relaxed),
        }
    }

    /// Waits for the call that runs now, and lets no other start while the result lives, except those
    /// that only read. For the moment before the app ends.
    pub fn hold(&self) -> impl Drop + '_ {
        self.conn()
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        lock(&self.conn)
    }

    fn choice(&self) -> MutexGuard<'_, Option<Choice>> {
        lock(&self.choice)
    }

    /// The connection for `unread` and `card_pictures`. It cannot write.
    fn counts(&self) -> MutexGuard<'_, Connection> {
        lock(&self.counts)
    }
}

/// A panic elsewhere left no half-made change: an open transaction rolls back.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What every connection has.
fn configure(conn: &Connection) -> rusqlite::Result<()> {
    // Room for every statement of this module. The default is 16.
    conn.set_prepared_statement_cache_capacity(64);
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    Ok(())
}

/// Opens one more connection to a database that is open, which can only read.
fn open_reader(path: &Path) -> rusqlite::Result<Connection> {
    let mut flags = OpenFlags::default();
    flags.remove(OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE);
    let conn = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    configure(&conn)?;
    Ok(conn)
}

/// Turns on the journal that lets others read during a write. Another process may be creating the
/// database at the same moment. SQLite then fails at once, without its usual wait.
fn use_wal(conn: &Connection) -> rusqlite::Result<()> {
    let start = Instant::now();
    loop {
        match conn.pragma_update(None, "journal_mode", "WAL") {
            Err(error)
                if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && start.elapsed() < MAX_WAIT =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

/// Lets only the file's owner read it, and creates it when it is missing. SQLite gives the files it
/// keeps beside a database the same permissions. A failure is left to SQLite, which opens the file
/// next. On Windows, the user's own folders are private already.
fn make_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::fs::{OpenOptions, Permissions, set_permissions};
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let mut options = OpenOptions::new();
        let _ = options.write(true).create_new(true).mode(0o600).open(path);
        let _ = set_permissions(path, Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// `None` for a value that is damaged. Any other error stays one.
fn readable<T>(value: rusqlite::Result<T>) -> rusqlite::Result<Option<T>> {
    use rusqlite::Error::{
        FromSqlConversionFailure, IntegralValueOutOfRange, InvalidColumnType, Utf8Error,
    };
    match value {
        Ok(value) => Ok(Some(value)),
        Err(
            FromSqlConversionFailure(..)
            | IntegralValueOutOfRange(..)
            | InvalidColumnType(..)
            | Utf8Error(..),
        ) => Ok(None),
        Err(error) => Err(error),
    }
}

/// A value that the rest of its row can do without: a damaged one counts as missing.
fn or_missing<T: FromSql>(row: &Row, column: impl RowIndex) -> rusqlite::Result<Option<T>> {
    Ok(readable(row.get(column))?.flatten())
}

/// Collects the rows that can be read, and counts the others.
fn collect_readable<T>(
    rows: impl Iterator<Item = rusqlite::Result<T>>,
) -> rusqlite::Result<(Vec<T>, usize)> {
    let mut skipped = 0;
    let mut found = Vec::new();
    for row in rows {
        match readable(row)? {
            Some(row) => found.push(row),
            None => skipped += 1,
        }
    }
    Ok((found, skipped))
}

/// An ID as its 16 bytes.
#[derive(Clone, Copy)]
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

/// A value stored as JSON.
struct Json<T>(T);

impl<T: Serialize> ToSql for Json<T> {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let json = serde_json::to_string(&self.0).map_err(to_sql_error)?;
        json.to_sql(to)
    }
}

impl<T: DeserializeOwned> FromSql for Json<T> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?)
            .map(Json)
            .map_err(FromSqlError::other)
    }
}

/// Parses stored text. The parser's own error is dropped, because it could repeat a private value.
fn parse<T: FromStr>(value: ValueRef<'_>) -> FromSqlResult<T> {
    value
        .as_str()?
        .parse()
        .map_err(|_| FromSqlError::InvalidType)
}

/// A store in a folder of its own, for the tests inside this module.
#[cfg(test)]
struct TestStore {
    // Before the folder, because Windows removes no open file.
    store: Store,
    folder: crate::test_folder::TestFolder,
}

#[cfg(test)]
impl TestStore {
    fn new() -> TestStore {
        let folder = crate::test_folder::TestFolder::new();
        TestStore {
            store: Store::open(&folder.join("test.db")).unwrap(),
            folder,
        }
    }
}

#[cfg(test)]
impl std::ops::Deref for TestStore {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}
