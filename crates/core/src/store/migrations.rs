//! Database migrations, each run in a transaction after a backup.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::backup::NO_PROGRESS;
use rusqlite::{Connection, TransactionBehavior, ffi};

use super::{StoreError, make_private};

/// Every migration, oldest first. The database's `user_version` is how many have run. Never edit
/// one that has been released: all of these are, unless it says otherwise, and a test holds their fingerprints.
pub(super) const MIGRATIONS: &[&str] = &[
    include_str!("sql/001_initial.sql"),
    include_str!("sql/002_home.sql"),
    include_str!("sql/003_images.sql"),
    include_str!("sql/004_fetch_limits.sql"),
    include_str!("sql/005_page_entry.sql"),
    include_str!("sql/006_pauses.sql"),
    include_str!("sql/007_missing_pictures.sql"),
    include_str!("sql/008_sources.sql"),
    include_str!("sql/009_merge.sql"),
    include_str!("sql/010_search.sql"),
    include_str!("sql/011_audio.sql"),
    include_str!("sql/012_stopped.sql"),
    include_str!("sql/013_versions.sql"),
    include_str!("sql/014_pictures.sql"),
    include_str!("sql/015_owners.sql"),
    include_str!("sql/016_topics.sql"),
    include_str!("sql/017_server.sql"),
    // Not released yet, so its number may still change: with its name and its place in this list.
    include_str!("sql/018_ai.sql"),
];

/// How many backups are kept.
const BACKUPS: usize = 2;

/// Brings the database at `path` up to date. Either every missing migration runs or none does.
pub(super) fn migrate(
    conn: &mut Connection,
    path: &Path,
    migrations: &[&str],
) -> Result<(), StoreError> {
    let current = version(conn)?;
    if current == migrations.len() {
        return Ok(());
    }
    if (1..migrations.len()).contains(&current) {
        back_up(conn, &backup_path(path, current))?;
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Read again, because another process may have migrated in the meantime.
    let missing = migrations.get(version(&tx)?..).ok_or(StoreError::TooNew)?;
    let before = broken_references(&tx)?;
    for migration in missing {
        tx.execute_batch(migration)?;
    }
    // Foreign keys are off now, so nothing else notices a broken reference. An old one is no
    // reason to keep the app from opening.
    let after = broken_references(&tx)?;
    if after
        .iter()
        .any(|(kind, count)| *count > before.get(kind).copied().unwrap_or(0))
    {
        let broken = ffi::Error::new(ffi::SQLITE_CONSTRAINT_FOREIGNKEY);
        return Err(rusqlite::Error::SqliteFailure(broken, None).into());
    }
    tx.pragma_update(None, "user_version", migrations.len() as i64)?;
    tx.commit()?;
    remove_old_backups(path, current);
    Ok(())
}

/// How many references are broken, by the table that has them and the table they name. Not by row,
/// because a migration that rebuilds a table may number its rows again.
fn broken_references(conn: &Connection) -> rusqlite::Result<HashMap<(String, String), usize>> {
    let mut statement = conn.prepare("PRAGMA foreign_key_check")?;
    let broken = statement.query_map([], |row| Ok((row.get(0)?, row.get(2)?)))?;
    let mut counts = HashMap::new();
    for kind in broken {
        *counts.entry(kind?).or_default() += 1;
    }
    Ok(counts)
}

/// Copies the database to `path`, over an older backup. The copy has another name until it is
/// complete, and keeps it when `path` cannot be replaced, such as a folder.
fn back_up(conn: &Connection, path: &Path) -> rusqlite::Result<()> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    // What an interrupted backup left. SQLite would refuse to write over damaged data.
    let _ = fs::remove_file(&partial);
    make_private(Path::new(&partial));
    conn.backup("main", &partial, NO_PROGRESS)?;
    let _ = fs::rename(&partial, path);
    Ok(())
}

/// How many migrations have run.
fn version(conn: &Connection) -> Result<usize, StoreError> {
    let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    Ok(version as usize)
}

/// Beside the database, one for each version.
fn backup_path(path: &Path, version: usize) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".v{version}.backup"));
    name.into()
}

/// Deletes the backups of the database at `path`, except `BACKUPS`: the one of the version that was
/// just `made`, and the highest others. Higher ones may be older, when the user went back to an older
/// copy. What is not certainly a backup stays, and so does one that cannot be deleted.
fn remove_old_backups(path: &Path, made: usize) {
    // `parent` of a file name alone is an empty path, which is no folder.
    let folder = path.parent().filter(|folder| folder != &Path::new(""));
    let Ok(entries) = fs::read_dir(folder.unwrap_or(Path::new("."))) else {
        return;
    };
    let mut backups: Vec<_> = entries
        .flatten()
        // Not for a link to a file.
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| Some((backup_version(path, &entry.file_name())?, entry.path())))
        .collect();
    backups.sort_by_key(|(version, _)| (*version == made, *version));
    backups.truncate(backups.len().saturating_sub(BACKUPS));
    for (_, backup) in backups {
        let _ = fs::remove_file(backup);
    }
}

/// The version in the name of a backup, if it is exactly the one that `backup_path` gives.
fn backup_version(path: &Path, name: &OsStr) -> Option<usize> {
    let rest = name.to_str()?.strip_suffix(".backup")?;
    let version = rest.rsplit_once(".v")?.1.parse().ok()?;
    let is_ours = version > 0 && backup_path(path, version).file_name() == Some(name);
    is_ours.then_some(version)
}

#[cfg(test)]
mod tests {
    use rusqlite::config::DbConfig;
    use uuid::Uuid;

    use super::super::{FeedTopic, Id, Store};
    use super::*;
    use crate::home::Reason;
    use crate::store::ai::AiPermission;
    use crate::test_folder::TestFolder;

    const ADDS_COLUMN: &str = "ALTER TABLE feed ADD COLUMN extra TEXT NOT NULL DEFAULT 'new';";
    const FAILS_LATE: &str = "ALTER TABLE feed ADD COLUMN extra TEXT; DELETE FROM subscription; \
        DELETE FROM feed; INSERT INTO missing VALUES (1);";

    /// A version 1 database with one feed, in its own folder.
    struct Old {
        folder: TestFolder,
        path: PathBuf,
        feed: Uuid,
    }

    impl Old {
        fn new() -> Self {
            let folder = TestFolder::new();
            let path = folder.join("test.db");
            let feed = add_feed(&Store::open_with(&path, &MIGRATIONS[..1]).unwrap());
            Old { folder, path, feed }
        }

        fn open_with(&self, second: &str) -> Result<Store, StoreError> {
            Store::open_with(&self.path, &[MIGRATIONS[0], second])
        }

        fn backups(&self) -> Vec<PathBuf> {
            let entries = fs::read_dir(&*self.folder).unwrap();
            let paths = entries.map(|entry| entry.unwrap().path());
            paths
                .filter(|path| path.to_str().unwrap().ends_with(".backup"))
                .collect()
        }
    }

    /// Adds the one feed of these tests, or finds it. In SQL, because `Store::add_feed` needs the
    /// newest schema.
    fn add_feed(store: &Store) -> Uuid {
        let conn = store.conn();
        let new = Id(Uuid::now_v7());
        conn.execute(
            "INSERT INTO feed (id, url, title) VALUES (?1, 'https://a.example/feed', 'A')
             ON CONFLICT DO NOTHING",
            [&new],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO subscription (id, feed_id, updated_at, device_id)
             SELECT ?1, feed.id, '', device.id FROM feed, device WHERE true
             ON CONFLICT DO NOTHING",
            [&new],
        )
        .unwrap();
        let id = conn.query_row("SELECT id FROM feed", [], |row| row.get::<_, Id>(0));
        id.unwrap().0
    }

    /// Somebody's data depends on these. Do not correct a value here: undo the change to the
    /// migration, and write a new one. A new migration adds its own line.
    #[test]
    fn a_released_migration_never_changes() {
        let released: [u64; 17] = [
            0x68f0_de12_69c5_940e,
            0x8818_3723_8495_ef9f,
            0x3013_80b5_d12a_35c8,
            0x26e5_8284_92d0_d49e,
            0x220e_5269_17f2_7c5f,
            0x49a8_7ff2_f1c3_f6c3,
            0x1394_8ec6_3a58_6d15,
            0x277b_521d_d284_2ae0,
            0x3995_ac53_56f9_e462,
            0x6590_4811_c17d_ae7e,
            0x1e8c_35a7_e470_ebd4,
            0x6def_ab77_dcc3_091c,
            0x04ac_c874_97cb_9f82,
            0xe052_e012_5812_5048,
            0xa929_b950_f671_1e11,
            0x2a2d_f016_3f14_e254,
            0xc039_eb46_ca1e_3f6e,
        ];
        let mut hashes: Vec<_> = MIGRATIONS.iter().map(|sql| fingerprint(sql)).collect();
        // Until it is released, its place may change. Then its fingerprint moves into the list above.
        hashes.remove(before_ai());
        assert_eq!(hashes, released);
    }

    /// How many migrations there are before that of the AI.
    fn before_ai() -> usize {
        let is_ai = |sql: &&str| sql.contains("CREATE TABLE ai_usage");
        MIGRATIONS.iter().position(is_ai).unwrap()
    }

    /// SQLite drops the triggers of a table with it, so a migration that builds one anew has to write them again.
    #[test]
    fn no_migration_loses_a_trigger() {
        let store = Store::open(&Old::new().path).unwrap();
        let sql = "SELECT group_concat(name) FROM sqlite_schema WHERE type = 'trigger'";
        let names: String = store.conn().query_row(sql, [], |row| row.get(0)).unwrap();
        assert_eq!(names, "icon_of_another_site");
    }

    /// FNV-1a, because the standard hasher may change. Windows may check files out with `\r\n`.
    fn fingerprint(sql: &str) -> u64 {
        let bytes = sql.bytes().filter(|byte| *byte != b'\r');
        bytes.fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    #[test]
    fn a_new_database_needs_no_backup() {
        let old = Old::new();
        assert!(old.backups().is_empty());
        let store = Store::open(&old.path).unwrap();
        assert_eq!(version(&store.conn()).unwrap(), MIGRATIONS.len());
    }

    #[test]
    fn a_migration_keeps_the_data_and_leaves_a_backup() {
        let old = Old::new();
        for _ in 0..2 {
            // The second time, there is nothing to do.
            let store = old.open_with(ADDS_COLUMN).unwrap();
            assert_eq!(version(&store.conn()).unwrap(), 2);
            assert_eq!(add_feed(&store), old.feed);
            let extra: String = store
                .conn()
                .query_row("SELECT extra FROM feed", [], |row| row.get(0))
                .unwrap();
            assert_eq!(extra, "new");
        }
        let backups = old.backups();
        assert_eq!(backups, [old.folder.join("test.db.v1.backup")]);
        let backup = Store::open_with(&backups[0], &MIGRATIONS[..1]).unwrap();
        assert_eq!(version(&backup.conn()).unwrap(), 1);
        assert_eq!(add_feed(&backup), old.feed);
    }

    #[test]
    fn a_migration_can_rebuild_a_table_that_others_refer_to() {
        let old = Old::new();
        let store = old
            .open_with(
                "CREATE TABLE new_feed (id BLOB PRIMARY KEY, url TEXT UNIQUE, title TEXT) STRICT;
                 INSERT INTO new_feed SELECT id, url, title FROM feed;
                 DROP TABLE feed;
                 ALTER TABLE new_feed RENAME TO feed;",
            )
            .unwrap();
        assert_eq!(add_feed(&store), old.feed);
        let count = "SELECT count(*) FROM subscription JOIN feed ON feed.id = feed_id";
        let subscriptions: u32 = store.conn().query_row(count, [], |row| row.get(0)).unwrap();
        assert_eq!(subscriptions, 1);
    }

    #[test]
    fn a_failed_migration_changes_nothing() {
        let old = Old::new();
        for _ in 0..2 {
            assert!(matches!(
                old.open_with(FAILS_LATE),
                Err(StoreError::Database(_))
            ));
            let store = Store::open_with(&old.path, &MIGRATIONS[..1]).unwrap();
            assert_eq!(version(&store.conn()).unwrap(), 1);
            assert_eq!(add_feed(&store), old.feed);
        }
        // It works once the migration does.
        assert_eq!(
            version(&old.open_with(ADDS_COLUMN).unwrap().conn()).unwrap(),
            2
        );
    }

    /// A crash ends the transaction like an error does, whichever statement it comes in.
    #[test]
    fn a_crash_in_the_middle_of_012_leaves_the_library_as_it_was() {
        let old = Old::new();
        drop(Store::open_with(&old.path, &MIGRATIONS[..11]).unwrap());
        let failing = "INSERT INTO fetch_state (feed_id, failures) SELECT id, 40 FROM feed";
        let conn = Connection::open(&old.path).unwrap();
        conn.execute(failing, []).unwrap();
        let columns = || -> u32 {
            let sql = "SELECT count(*) FROM pragma_table_info('fetch_state')";
            conn.query_row(sql, [], |row| row.get(0)).unwrap()
        };
        let before = columns();
        let starts: Vec<_> = MIGRATIONS[11].match_indices("ALTER TABLE").collect();
        assert_eq!(starts.len(), 5);
        for (start, begun) in starts {
            let mut migrations = MIGRATIONS[..11].to_vec();
            migrations.push(&MIGRATIONS[11][..start + begun.len()]);
            assert!(Store::open_with(&old.path, &migrations).is_err());
            assert_eq!((version(&conn).unwrap(), columns()), (11, before));
        }
        drop(Store::open_with(&old.path, &MIGRATIONS[..12]).unwrap());
        assert_eq!(columns(), before + 5);
        let store = Store::open(&old.path).unwrap();
        let state = store.fetch_state(old.feed).unwrap();
        assert_eq!((state.failures, state.stopped_at), (40, None));
    }

    /// With an article that was read, from each version that people have.
    #[test]
    fn an_old_database_gets_versions() {
        let seen = "2026-01-02T03:04:05.000000000Z";
        for version in 1..13 {
            let old = Old::new();
            drop(Store::open_with(&old.path, &MIGRATIONS[..version]).unwrap());
            let conn = Connection::open(&old.path).unwrap();
            conn.execute_batch(
                "INSERT INTO article (id, first_seen, sort_date)
                     VALUES (x'01', '2026-01-02T03:04:05.000000000Z', '');
                 INSERT INTO article_content (article_id, source, feed_version, metadata,
                         block_format, blocks, text)
                     VALUES (x'01', 'feed', 0, '{}', 1, '[]', '');
                 INSERT INTO item_state (id, article_id, read_at, updated_at, device_id)
                     VALUES (x'02', x'01', '2026-01-02T03:04:05.000000000Z', '', x'03');",
            )
            .unwrap();
            drop(conn);
            let store = Store::open(&old.path).unwrap();
            let found: (String, String, bool, u32) = store
                .conn()
                .query_row(
                    "SELECT ifnull(seen_at, first_seen), read_at, saved_at IS NOT NULL,
                         (SELECT count(*) FROM article_version)
                     FROM article_content JOIN article_content_state USING (article_id, source)
                         JOIN article ON article.id = article_id",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .unwrap();
            assert_eq!(found, (seen.into(), seen.into(), false, 0), "{version}");
        }
    }

    /// What a library of version 13 has that this migration reads or changes.
    const BEFORE_PICTURES: &str = "
        PRAGMA foreign_keys = OFF;
        INSERT INTO article (id, first_seen, sort_date, title, site_name)
            VALUES (x'01', '', '', 'One', 'A'), (x'02', '', '', 'Two', 'A');
        INSERT INTO article_content (article_id, source, feed_version, metadata, block_format, blocks, text)
            VALUES (x'01', 'feed', 0, '{}', 1, '[]', ''), (x'02', 'feed', 0, '{}', 1, '[]', '');
        INSERT INTO item (feed_id, item_key, article_id, fingerprint)
            SELECT id, 'one', x'01', 0 FROM feed;
        INSERT INTO fetch_state (feed_id, etag, last_modified, failures) SELECT id, 'e', 'm', 3 FROM feed;";

    /// All that the file says about its tables, and how much is in them.
    fn state_of(conn: &Connection) -> (usize, String, u32, u32) {
        let count = |sql: &str| conn.query_row(sql, [], |row| row.get(0)).unwrap();
        let schema = "SELECT group_concat(sql, ';') FROM sqlite_schema";
        let schema = conn.query_row(schema, [], |row| row.get(0)).unwrap();
        let asked = "SELECT count(*) FROM fetch_state WHERE etag = 'e' AND last_modified = 'm'";
        let articles = "SELECT count(*) FROM article";
        (
            version(conn).unwrap(),
            schema,
            count(articles),
            count(asked),
        )
    }

    /// Whichever statement it comes in, and also when the disk is full there.
    #[test]
    fn a_migration_to_014_that_ends_early_leaves_the_library_as_it_was() {
        let old = Old::new();
        drop(Store::open_with(&old.path, &MIGRATIONS[..13]).unwrap());
        let conn = Connection::open(&old.path).unwrap();
        conn.execute_batch(BEFORE_PICTURES).unwrap();
        let before = state_of(&conn);
        assert_eq!((before.0, before.2, before.3), (13, 2, 1));
        let sql = MIGRATIONS[13];
        let mut ends = vec![];
        for begun in "CREATE ALTER DROP UPDATE ".split_inclusive(' ') {
            let lines = sql.match_indices(begun);
            ends.extend(lines.map(|(start, begun)| format!("{} ", &sql[..start + begun.len()])));
        }
        assert!(ends.len() >= 11, "{}", ends.len());
        // The file may not grow by a single page.
        let full_disk = "PRAGMA max_page_count = 1;";
        ends.push([full_disk, sql].concat());
        for end in &ends {
            let mut migrations = MIGRATIONS[..13].to_vec();
            migrations.push(end);
            let result = Store::open_with(&old.path, &migrations);
            assert!(result.is_err(), "{:.60} … {}", end, end.len());
            assert_eq!(state_of(&conn), before);
        }
        let store = Store::open(&old.path).unwrap();
        let state = store.fetch_state(old.feed).unwrap();
        assert_eq!(
            (state.etag, state.last_modified, state.failures),
            (None, None, 3)
        );
    }

    /// Whichever statement it comes in, and also when the disk is full there.
    #[test]
    fn a_migration_to_015_that_ends_early_leaves_the_library_as_it_was() {
        let old = Old::new();
        drop(Store::open_with(&old.path, &MIGRATIONS[..14]).unwrap());
        let conn = Connection::open(&old.path).unwrap();
        let noted = "UPDATE feed SET new_owner_at = '2026-01-02T03:04:05.000000000Z'";
        conn.execute(noted, []).unwrap();
        let before = state_of(&conn);
        assert_eq!(before.0, 14);
        let sql = MIGRATIONS[14];
        let insert = sql.find("INSERT").unwrap();
        // The file may not grow by a single page.
        let full_disk = "PRAGMA max_page_count = 1;";
        for end in [
            [&sql[..insert], " CREATE "].concat(),
            [sql, " CREATE "].concat(),
            [full_disk, sql].concat(),
        ] {
            let mut migrations = MIGRATIONS[..14].to_vec();
            migrations.push(&end);
            assert!(Store::open_with(&old.path, &migrations).is_err());
            assert_eq!(state_of(&conn), before);
        }
        let store = Store::open(&old.path).unwrap();
        let owners = "SELECT count(*) FROM feed_owner WHERE may_hide_others";
        let owners: u32 = store
            .conn()
            .query_row(owners, [], |row| row.get(0))
            .unwrap();
        assert_eq!(owners, 1);
        // An app that does not know the migration leaves the library alone.
        drop(store);
        let older = Store::open_with(&old.path, &MIGRATIONS[..14]);
        assert!(matches!(older, Err(StoreError::TooNew)));
    }

    /// What a library of version 15 has that 016 adds something to.
    const BEFORE_TOPICS: &str = "
        PRAGMA foreign_keys = OFF;
        INSERT INTO article (id, first_seen, sort_date)
            VALUES (x'0123456789abcdef0123456789abcdef', '2026-12-01T00:00:00.000000000Z',
                '2026-12-01T00:00:00.000000000Z');
        INSERT INTO item (feed_id, item_key, article_id, fingerprint)
            SELECT id, 'one', x'0123456789abcdef0123456789abcdef', 0 FROM feed;
        UPDATE subscription SET important = 1;
        INSERT INTO daily_pick (id, article_id, day, first_day, updated_at, device_id)
            VALUES (x'02', x'0123456789abcdef0123456789abcdef', '2026-12-27', '2026-12-27', '', x'03');
        INSERT INTO closed_day (id, day, updated_at, device_id) VALUES (x'04', '2026-12-27', '', x'03');";

    fn before_topics() -> (Old, Connection) {
        let old = Old::new();
        drop(Store::open_with(&old.path, &MIGRATIONS[..15]).unwrap());
        let conn = Connection::open(&old.path).unwrap();
        conn.execute_batch(BEFORE_TOPICS).unwrap();
        (old, conn)
    }

    /// Whichever statement it comes in, and also when the disk is full there.
    /// Each of `ends` in the place of that migration fails, and so do one that is broken at its end and a full disk.
    fn changes_nothing_at(old: &Old, place: usize, mut ends: Vec<String>) {
        let sql = MIGRATIONS[place];
        ends.push([sql, " CREATE "].concat());
        // The file may not grow by a single page.
        let full_disk = "PRAGMA max_page_count = 1;";
        ends.push([full_disk, sql].concat());
        let conn = Connection::open(&old.path).unwrap();
        let before = state_of(&conn);
        for end in &ends {
            let mut migrations = MIGRATIONS[..place].to_vec();
            migrations.push(end);
            assert!(Store::open_with(&old.path, &migrations).is_err());
            assert_eq!(state_of(&conn), before);
        }
    }

    #[test]
    fn a_migration_to_016_that_ends_early_leaves_the_library_as_it_was() {
        let (old, conn) = before_topics();
        let before = state_of(&conn);
        assert_eq!((before.0, before.2), (15, 1));
        let sql = MIGRATIONS[15];
        let begun = "ALTER TABLE ";
        let alters = sql.match_indices(begun);
        let ends: Vec<_> = alters
            .map(|(start, _)| [&sql[..start], begun].concat())
            .collect();
        assert_eq!(ends.len(), 5);
        changes_nothing_at(&old, 15, ends);
        drop(Store::open(&old.path).unwrap());
        // An app that does not know the migration leaves the library alone, and its backup is there.
        let older = Store::open_with(&old.path, &MIGRATIONS[..15]);
        assert!(matches!(older, Err(StoreError::TooNew)));
        let backup = Connection::open(old.folder.join("test.db.v15.backup")).unwrap();
        assert_eq!(state_of(&backup), before);
    }

    /// Nobody chose topics yet, so a day that was closed stays so, and the picks say why as before.
    #[test]
    fn an_old_library_gets_topics() {
        let (old, conn) = before_topics();
        drop(conn);
        let store = Store::open(&old.path).unwrap();
        assert!(store.topics().unwrap().chosen.is_empty());
        assert_eq!(store.topics().unwrap().without, [old.feed]);
        let is_full = "SELECT is_full FROM closed_day";
        let is_full: bool = store
            .conn()
            .query_row(is_full, [], |row| row.get(0))
            .unwrap();
        assert!(is_full);
        let (now, day) = ("2026-12-27T12:00:00Z", "2026-12-27");
        let home = store.home(now.parse().unwrap(), day.parse().unwrap(), None);
        let priority = home.unwrap().priority;
        assert_eq!(priority.len(), 1);
        assert_eq!(priority[0].reason, Some(Reason::ImportantFeed));
        store.set_topics(&["rust"]).unwrap();
        store
            .set_feed_topic(old.feed, FeedTopic::Chosen("rust"))
            .unwrap();
        assert_eq!(store.topics().unwrap().feeds["rust"], 1);
    }

    /// It would never open again.
    #[test]
    fn a_damaged_library_gets_topics_too() {
        let damages = "
            UPDATE daily_pick SET article_id = x'09', day = 'junk', first_day = '';
            UPDATE closed_day SET day = 'junk';
            UPDATE subscription SET feed_id = x'09';
            UPDATE feed SET url = 'junk', new_owner_at = 'junk';
            DELETE FROM article;
            DELETE FROM feed";
        for damage in damages.split(';') {
            let (old, conn) = before_topics();
            assert!(conn.execute(damage, []).unwrap() > 0);
            drop(conn);
            let use_it = || {
                let store = Store::open(&old.path)?;
                store.set_topics(&["rust"])?;
                store.topics()?;
                let day = "2026-12-28".parse().unwrap();
                store.home("2026-12-28T12:00:00Z".parse().unwrap(), day, None)?;
                store.close_day(day)
            };
            use_it().unwrap_or_else(|error: StoreError| panic!("{damage}: {error}"));
        }
    }

    /// Whichever statement it comes in, and also when the disk is full there.
    #[test]
    fn a_migration_for_the_ai_that_ends_early_leaves_the_library_as_it_was() {
        let old = Old::new();
        let place = before_ai();
        drop(Store::open_with(&old.path, &MIGRATIONS[..place]).unwrap());
        let conn = Connection::open(&old.path).unwrap();
        let before = state_of(&conn);
        assert_eq!(before.0, place);
        let sql = MIGRATIONS[place];
        let begins = "CREATE |INSERT |ALTER ";
        let ends: Vec<_> = begins
            .split('|')
            .flat_map(|begun| sql.match_indices(begun))
            .map(|(start, begun)| [&sql[..start], begun].concat())
            .collect();
        assert_eq!(ends.len(), 12);
        changes_nothing_at(&old, place, ends);
        let store = Store::open(&old.path).unwrap();
        assert_ne!(store.ai_permission(old.feed).unwrap(), AiPermission::Given);
        assert!(
            store
                .ai_connections(jiff::Timestamp::now())
                .unwrap()
                .is_empty()
        );
        assert_eq!(store.ai_budget().unwrap().month_limit, 5_000_000_000);
        assert!(!store.ai_budget().unwrap().plan_in_background);
        drop(store);
        // An app that does not know the migration leaves the library alone.
        let older = Store::open_with(&old.path, &MIGRATIONS[..place]);
        assert!(matches!(older, Err(StoreError::TooNew)));
    }

    /// With an article and a feed from each version that people have: nobody's picture stands anywhere yet.
    #[test]
    fn an_old_database_gets_pictures() {
        for version in 1..14 {
            let old = Old::new();
            drop(Store::open_with(&old.path, &MIGRATIONS[..version]).unwrap());
            let conn = Connection::open(&old.path).unwrap();
            conn.execute_batch(
                "INSERT INTO article (id, first_seen, sort_date) VALUES (x'01', '', '');
                 INSERT INTO item (feed_id, item_key, article_id, fingerprint)
                     SELECT id, 'one', x'01', 0 FROM feed;
                 INSERT INTO fetch_state (feed_id, etag, failures) SELECT id, 'e', 3 FROM feed;",
            )
            .unwrap();
            drop(conn);
            let store = Store::open(&old.path).unwrap();
            let conn = store.conn();
            let found: (Option<String>, u32, u32) = conn
                .query_row(
                    "SELECT etag, failures, (SELECT count(*) FROM feed_icon) FROM fetch_state",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(found, (None, 3, 0), "{version}");
            let nobodys = "SELECT icon IS NULL AND thumbnail IS NULL FROM article_card";
            assert!(
                conn.query_row(nobodys, [], |row| row.get::<_, bool>(0))
                    .unwrap()
            );
        }
    }

    /// It would never open again.
    #[test]
    fn a_damaged_library_gets_pictures_too() {
        let damages = "UPDATE article SET shown_id = x'09', lead_id = x'08' WHERE id = x'02';
             UPDATE article SET id = x'' WHERE id = x'02';
             UPDATE item SET article_id = x'09', feed_id = x'09';
             UPDATE fetch_state SET feed_id = x'09', etag = '';
             UPDATE article_content SET metadata = 'junk', blocks = 'junk';
             DELETE FROM article_content;
             DELETE FROM feed";
        for damage in damages.split(";\n") {
            let old = Old::new();
            drop(Store::open_with(&old.path, &MIGRATIONS[..13]).unwrap());
            let conn = Connection::open(&old.path).unwrap();
            conn.execute_batch(BEFORE_PICTURES).unwrap();
            conn.execute_batch(damage).unwrap();
            drop(conn);
            let store = Store::open(&old.path).unwrap_or_else(|error| panic!("{damage}: {error}"));
            let mut calls = 0;
            while store
                .catch_up(1)
                .unwrap_or_else(|error| panic!("{damage}: {error}"))
            {
                calls += 1;
                assert!(calls < 100, "{damage}: it ends");
            }
            store
                .latest(10)
                .unwrap_or_else(|error| panic!("{damage}: {error}"));
        }
    }

    /// It would never open again.
    #[test]
    fn a_damaged_library_gets_versions_too() {
        let opens_after = |damage: &str| {
            let old = Old::new();
            drop(Store::open_with(&old.path, &MIGRATIONS[..12]).unwrap());
            let conn = Connection::open(&old.path).unwrap();
            conn.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO article (id, first_seen, sort_date) VALUES (x'01', '', ''), (x'02', '', '');
                 INSERT INTO article_content (article_id, source, feed_version, metadata,
                         block_format, blocks, text)
                     VALUES (x'01', 'feed', 0, '{}', 1, '[]', ''),
                         (x'02', 'feed', 0, '{}', 1, '[]', ''),
                         (x'03', 'feed', 0, '{}', 1, '[]', '');
                 INSERT INTO item_state (id, article_id, read_at, updated_at, device_id)
                     VALUES (x'01', x'01', 'read', '', x'03'), (x'02', x'02', 'read', '', x'03');",
            )
            .unwrap();
            conn.execute_batch(damage).unwrap();
            drop(conn);
            Store::open(&old.path).unwrap_or_else(|error| panic!("{damage}: {error}"));
        };
        // Two stories show the same article.
        opens_after("UPDATE article SET shown_id = x'01' WHERE id = x'02'");
        // One shows an article that is gone, but whose text is not.
        opens_after("UPDATE article SET shown_id = x'03' WHERE id = x'02'");
        opens_after("UPDATE item_state SET article_id = x'09' WHERE id = x'02'");
        opens_after("DELETE FROM article_content");
    }

    #[test]
    fn an_unusable_backup_never_keeps_the_app_from_opening() {
        let junk = "junk. ".repeat(1000);
        for name in ["test.db.v1.backup", "test.db.v1.backup.partial"] {
            let old = Old::new();
            fs::write(old.folder.join(name), &junk).unwrap();
            old.open_with(ADDS_COLUMN).unwrap();
            assert_eq!(old.backups(), [old.folder.join("test.db.v1.backup")]);
            let backup = Store::open_with(&old.backups()[0], &MIGRATIONS[..1]).unwrap();
            assert_eq!(add_feed(&backup), old.feed);
        }
        // A folder that is in the way is not ours to delete.
        let old = Old::new();
        fs::create_dir(old.folder.join("test.db.v1.backup")).unwrap();
        old.open_with(ADDS_COLUMN).unwrap();
        let partial = old.folder.join("test.db.v1.backup.partial");
        let backup = Store::open_with(&partial, &MIGRATIONS[..1]).unwrap();
        assert_eq!(add_feed(&backup), old.feed);
    }

    #[test]
    fn nothing_is_migrated_without_a_backup() {
        let old = Old::new();
        fs::create_dir(old.folder.join("test.db.v1.backup.partial")).unwrap();
        let result = old.open_with(ADDS_COLUMN);
        assert!(matches!(result, Err(StoreError::Database(_))));
        let store = Store::open_with(&old.path, &MIGRATIONS[..1]).unwrap();
        assert_eq!(version(&store.conn()).unwrap(), 1);
    }

    #[test]
    fn a_migration_that_breaks_a_reference_changes_nothing() {
        let old = Old::new();
        let result = old.open_with("DELETE FROM feed;");
        assert!(matches!(result, Err(StoreError::Database(_))));
        let store = Store::open_with(&old.path, &MIGRATIONS[..1]).unwrap();
        assert_eq!(add_feed(&store), old.feed);
    }

    #[test]
    fn an_old_broken_reference_does_not_stop_a_migration() {
        let old = Old::new();
        let conn = Connection::open(&old.path).unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO article_tag VALUES (x'01', 'feed', 0, 'Lost', 'lost');
             INSERT INTO fetch_state (feed_id, failures) VALUES (x'01', 0);",
        )
        .unwrap();
        drop(conn);
        let one_more = "INSERT INTO fetch_state (feed_id, failures) VALUES (x'02', 0);";
        let another_kind = "DELETE FROM fetch_state; DELETE FROM feed;";
        for breaks in [one_more, another_kind] {
            let result = old.open_with(breaks);
            assert!(matches!(result, Err(StoreError::Database(_))), "{breaks}");
        }
        let store = old.open_with(ADDS_COLUMN).unwrap();
        assert_eq!(version(&store.conn()).unwrap(), 2);
    }

    #[test]
    fn the_backup_just_made_and_the_highest_other_one_are_kept() {
        let old = Old::new();
        let names = |old: &Old| {
            let mut names: Vec<_> = fs::read_dir(&*old.folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.contains("backup"))
                .collect();
            names.sort();
            names
        };
        for version in [2, 9, 10] {
            fs::write(backup_path(&old.path, version), "a backup").unwrap();
        }
        assert!(old.open_with(FAILS_LATE).is_err());
        let all = [1, 10, 2, 9].map(|version| format!("test.db.v{version}.backup"));
        assert_eq!(names(&old), all);
        old.open_with(ADDS_COLUMN).unwrap();
        // Also when higher ones are there, from before the user went back to an older copy.
        assert_eq!(names(&old), ["test.db.v1.backup", "test.db.v10.backup"]);
    }

    #[test]
    fn only_our_own_backups_are_deleted() {
        let old = Old::new();
        let others = [
            "test.db.v5.backup.old",
            "other.db.v5.backup",
            "test.db.v05.backup",
            "test.db.v0.backup",
            "test.db.v+5.backup",
            "test.db.v.backup",
            "test.db.v5.backup.partial",
            "test.db.v99999999999999999999999.backup",
        ];
        for name in others {
            fs::write(old.folder.join(name), "not ours").unwrap();
        }
        fs::create_dir(old.folder.join("test.db.v6.backup")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            old.folder.join("other.db.v5.backup"),
            old.folder.join("test.db.v7.backup"),
        )
        .unwrap();
        for version in [20, 21] {
            fs::write(backup_path(&old.path, version), "a backup").unwrap();
        }
        old.open_with(ADDS_COLUMN).unwrap();
        for name in others {
            assert!(old.folder.join(name).is_file(), "{name}");
        }
        assert!(old.folder.join("test.db.v6.backup").is_dir());
        #[cfg(unix)]
        assert!(old.folder.join("test.db.v7.backup").is_symlink());
        assert!(!backup_path(&old.path, 20).exists());
        assert!(backup_path(&old.path, 21).exists());
    }

    /// Where a backup cannot be deleted. The folder may not be read at all.
    #[cfg(unix)]
    #[test]
    fn a_backup_that_stays_does_not_keep_the_app_from_opening() {
        use std::os::unix::fs::PermissionsExt;

        let old = Old::new();
        for version in [20, 21, 22] {
            fs::write(backup_path(&old.path, version), "a backup").unwrap();
        }
        let set_mode = |mode| {
            fs::set_permissions(&*old.folder, fs::Permissions::from_mode(mode)).unwrap();
        };
        for mode in [0o500, 0o300] {
            set_mode(mode);
            remove_old_backups(&old.path, 0);
            set_mode(0o700);
            assert!(backup_path(&old.path, 20).exists(), "{mode:o}");
        }
        old.open_with(ADDS_COLUMN).unwrap();
        assert!(!backup_path(&old.path, 20).exists());
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_a_backup() {
        use std::os::unix::fs::PermissionsExt;

        let old = Old::new();
        old.open_with(ADDS_COLUMN).unwrap();
        let backup = fs::metadata(&old.backups()[0]).unwrap();
        assert_eq!(backup.permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_database_from_a_newer_app_is_refused() {
        let old = Old::new();
        drop(old.open_with(ADDS_COLUMN).unwrap());
        let result = Store::open_with(&old.path, &MIGRATIONS[..1]);
        assert!(matches!(result, Err(StoreError::TooNew)));
    }

    #[test]
    fn connections_are_hardened() {
        let old = Old::new();
        let store = Store::open(&old.path).unwrap();
        let conn = store.conn();
        let setting = |name| conn.db_config(name).unwrap();
        assert!(setting(DbConfig::SQLITE_DBCONFIG_DEFENSIVE));
        assert!(!setting(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA));
        assert!(setting(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY));
        let mode: String = conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        let extension = conn.query_row("SELECT load_extension('x')", [], |_| Ok(()));
        assert!(
            extension
                .unwrap_err()
                .to_string()
                .contains("not authorized")
        );
    }

    #[test]
    fn a_device_keeps_its_id() {
        let old = Old::new();
        let id = || {
            let store = Store::open(&old.path).unwrap();
            let conn = store.conn();
            conn.query_row("SELECT id FROM device", [], |row| row.get::<_, [u8; 16]>(0))
                .unwrap()
        };
        assert_eq!(id(), id());
    }
}
