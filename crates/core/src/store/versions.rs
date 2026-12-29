//! The texts of an article that are not shown: earlier ones, and newer ones that did not take their place.
//!
//! What is written here happens in the transaction that replaces a text, so there is never one without
//! the other.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use jiff::{SignedDuration, Timestamp};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::{Builder, Uuid};

use super::articles::{
    Article, ContentSource, Version, feed_of, feed_version, is_behind, is_from_old_owner,
    is_much_shorter, is_same_host, keep_page, note_newest_entry, put_misplaced_page_away,
    read_shown, stored_version, update_lists, write_version,
};
use super::merge::{self, Shown, Use};
use super::stopped::had_one_owner;
use super::{
    Id, Json, Link, Store, StoreError, Time, collect_readable, or_missing, pictures, readable,
    search, to_sql_error,
};
use crate::blocks::{Block, plain_text};
use crate::changes::{Words, is_new_version};
use crate::extract::choose::Extracted;
use crate::extract::metadata::{Metadata, page_key, same_page, site_of, value};
use crate::extract::tags::PublisherTag;

/// How many versions of one source an article may have, and how many bytes they may take, without those
/// that always stay: see `thin`. A feed could otherwise fill the disk with a new text at each refresh.
const MAX_VERSIONS: usize = 30;
const MAX_BYTES: u64 = 3_000_000;
/// The most that is unpacked of one version, whatever its row says. More than any text can have.
const MAX_UNPACKED: u64 = 200_000_000;

/// One text of an article that is kept beside the one that is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptVersion {
    pub id: Uuid,
    pub source: ContentSource,
    /// When this device first saw it.
    pub seen_at: Timestamp,
    /// The same until the text comes back, and then when it did.
    pub last_seen_at: Timestamp,
    pub metadata: Metadata,
    pub tags: Vec<PublisherTag>,
    pub blocks: Vec<Block>,
    /// The site that answered with the feed, or the address of the page. It can be another one than that
    /// of the text that is shown.
    pub origin: Option<Url>,
    pub is_excerpt: bool,
    /// Whether it is the first text of this source.
    pub is_first: bool,
    /// Whether the reader could show it once. Otherwise it only waited.
    pub was_shown: bool,
    pub is_read: bool,
    pub is_saved: bool,
}

/// One text in the history of an article.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionInfo {
    /// `None` for the one that is shown.
    pub id: Option<Uuid>,
    /// When it came, or came back.
    pub seen_at: Timestamp,
    pub source: ContentSource,
    /// The one that the reader calls newest: see `History::waiting`.
    pub is_newest: bool,
    /// The first of its source that is kept.
    pub is_first: bool,
    pub is_read: bool,
    pub is_saved: bool,
}

/// What the reader tells about the versions of an article.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    /// How many there are, with the shown one. 0 when that is the only one.
    pub count: usize,
    /// When the shown text took the place of an earlier one of its source.
    pub updated_at: Option<Timestamp>,
    /// What "See what changed" compares with the shown text.
    pub compare_with: Option<Uuid>,
    pub waiting: Option<Waiting>,
}

/// A newer text that did not take the place of the shown one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub id: Uuid,
    pub seen_at: Timestamp,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The shown one is the one that the user saved.
    Saved,
    /// It has less than half of the text.
    Short,
}

/// A text as its own source gave it. The reader may show it under a title that is from elsewhere.
#[derive(Clone, Debug, PartialEq)]
pub struct ComparedText {
    pub title: Option<String>,
    pub blocks: Vec<Block>,
}

impl ComparedText {
    pub fn words(&self) -> Words<'_> {
        Words {
            title: self.title.as_deref(),
            blocks: &self.blocks,
        }
    }
}

/// What is compressed of a version.
#[derive(Serialize)]
struct Content<'a> {
    blocks: &'a [Block],
    tags: &'a [PublisherTag],
}

#[derive(Deserialize)]
struct Unpacked {
    blocks: Vec<Block>,
    tags: Vec<PublisherTag>,
}

impl Store {
    /// The history of what an article shows, the newest first. Empty when there is only one text. Without
    /// texts of another site or of another owner of the feed.
    pub fn versions(&self, article: Uuid) -> Result<Vec<VersionInfo>, StoreError> {
        let (article, texts) = read_with_texts(&self.conn(), article)?;
        Ok(texts.map_or(vec![], |texts| texts.infos(&article)))
    }

    /// One text from the history of an article, as it was. `NotFound` for any other, whether or not it exists.
    /// What belongs to the story, such as "saved" and its feeds, is that of now. It has no sound and no comment.
    pub fn version(&self, article: Uuid, version: Uuid) -> Result<Article, StoreError> {
        let conn = self.conn();
        let (shown, texts) = read_with_texts(&conn, article)?;
        let texts = texts.ok_or(StoreError::NotFound)?;
        let (source, found) = texts.read(&conn, &shown, version)?;
        super::articles::as_article(&conn, shown, texts.article, source, found)
    }

    /// Two texts from the history of an article. `None` is the shown one. `NotFound` as in `version`, and for an
    /// article that has only one text.
    pub fn texts_to_compare(
        &self,
        article: Uuid,
        versions: [Option<Uuid>; 2],
    ) -> Result<[ComparedText; 2], StoreError> {
        let conn = self.conn();
        let (shown, texts) = read_with_texts(&conn, article)?;
        let texts = texts.ok_or(StoreError::NotFound)?;
        let read = |version| -> Result<ComparedText, StoreError> {
            let found = match version {
                Some(version) => texts.read(&conn, &shown, version)?.1,
                None => readable(stored_version(&conn, texts.article, shown.text_source))?
                    .flatten()
                    .ok_or(StoreError::NotFound)?,
            };
            Ok(ComparedText {
                title: found.metadata.title.map(|title| title.value),
                blocks: found.content.blocks,
            })
        };
        let [from, to] = versions;
        Ok([read(from)?, read(to)?])
    }

    /// Notes that the user read one text from the history of an article, which says nothing about the article
    /// itself. `NotFound` as in `version`.
    pub fn mark_version_read(&self, article: Uuid, version: Uuid) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (shown, texts) = read_with_texts(&tx, article)?;
        if !texts.is_some_and(|texts| texts.has(&shown, version)) {
            return Err(StoreError::NotFound);
        }
        tx.prepare_cached(
            "INSERT INTO article_version_state (id, version_id, read_at, updated_at, device_id)
             VALUES (?1, ?2, ?3, ?3, (SELECT id FROM device))
             ON CONFLICT (version_id) DO UPDATE SET
                 read_at = excluded.read_at,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL",
        )?
        .execute(params![
            Id(Uuid::now_v7()),
            Id(version),
            Time(Timestamp::now())
        ])?;
        tx.commit()?;
        Ok(())
    }

    /// Lets the newest text take the place of the shown one, which stays as a version. Of a saved article, that
    /// is the saved one from now on. Does nothing when none waits.
    pub fn show_newest(&self, article: Uuid) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (shown, texts) = read_with_texts(&tx, article)?;
        let Some(texts) = texts else {
            return Ok(());
        };
        let Some(told) = texts.told(&shown).map(|one| one.source) else {
            return Ok(());
        };
        let keeps_page =
            told == ContentSource::Page && Shown::alone(&tx, texts.article)?.shows_page(&tx)?;
        for source in [ContentSource::Feed, ContentSource::Page] {
            if let Some(newest) = texts.newest(&shown, source)
                && let Some((_, new)) = readable(by_id(&tx, newest.id))?.flatten()
            {
                take(&tx, texts.article, source, new, newest.last_seen_at)?;
            }
        }
        settle(&tx, texts.article, keeps_page)?;
        let changed = BTreeSet::from([shown.id, texts.article]);
        update_lists(&tx, &changed)?;
        search::index_all(&tx, &changed)?;
        tx.commit()?;
        Ok(())
    }

    /// All texts that are kept of one article, whichever stands for its story, oldest first. Also those of
    /// other sites, which the reader must not show in the history of this one. Damaged ones are left out.
    pub fn kept_versions(&self, article: Uuid) -> Result<Vec<KeptVersion>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare_cached(
            "SELECT article_version.id, source, seen_at, last_seen_at, metadata, content, size, origin, is_excerpt,
                 is_first, was_shown, read_at IS NOT NULL AS is_read, saved_at IS NOT NULL AS is_saved
             FROM article_version
             LEFT JOIN article_version_state
                 ON version_id = article_version.id AND deleted_at IS NULL
             WHERE article_id = ?1
             ORDER BY seen_at, article_version.id",
        )?;
        let versions = statement.query_map([Id(article)], kept)?;
        Ok(collect_readable(versions)?.0)
    }
}

fn kept(row: &Row) -> rusqlite::Result<KeptVersion> {
    let content = unpack(row.get_ref("content")?.as_blob()?, row.get("size")?);
    let content = content.ok_or_else(damaged)?;
    let Json(metadata) = row.get("metadata")?;
    Ok(KeptVersion {
        id: row.get::<_, Id>("id")?.0,
        source: row.get("source")?,
        seen_at: row.get::<_, Time>("seen_at")?.0,
        last_seen_at: row.get::<_, Time>("last_seen_at")?.0,
        metadata,
        tags: content.tags,
        blocks: content.blocks,
        origin: or_missing(row, "origin")?.map(|Link(origin)| origin),
        is_excerpt: row.get("is_excerpt")?,
        is_first: row.get("is_first")?,
        was_shown: row.get("was_shown")?,
        is_read: row.get("is_read")?,
        is_saved: row.get("is_saved")?,
    })
}

/// Without the text, which nobody may log.
fn damaged() -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(4, Type::Blob, "a damaged version".into())
}

/// Keeps the text that a new one is about to replace, when that says something else. Gives the time at which
/// the new one was first seen: that of the old one when they say the same. A saved text is also kept for
/// less.
pub(super) fn replace(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
    old: &Version,
    new: &Version,
) -> Result<Timestamp, StoreError> {
    let seen_at = seen_at(tx, article, source)?;
    let is_new = says_more(old, new);
    if is_new || (has_saved_mark(tx, article, source)? && hash(old)? != hash(new)?) {
        keep_shown(tx, article, source, old, seen_at)?;
    }
    match is_new {
        true => Ok(Timestamp::now()),
        false => came_back(tx, article, source, old, seen_at),
    }
}

/// When the shown text was seen, once the site gives it again: now, if others came after it, so that none of
/// them waits any more. It then has a version that knows how long it stood before.
fn came_back(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
    shown: &Version,
    seen_at: Timestamp,
) -> Result<Timestamp, StoreError> {
    if waiting(tx, article, source)?.is_empty() {
        return Ok(seen_at);
    }
    insert_shown(tx, article, source, shown, seen_at)?;
    Ok(Timestamp::now())
}

/// What becomes of a new text beside the shown one of the same source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The shown one becomes a version.
    Takes,
    /// It becomes a version, and the reader says so.
    Waits,
    /// It says nothing new.
    Drops,
}

/// What `place` has to know beside the two texts.
#[derive(Clone, Copy)]
pub(super) struct Standing {
    /// Whether a saved story shows the text.
    pub is_saved: bool,
    /// Whether the reader has no whole text now.
    pub is_excerpt: bool,
    /// Whether both are of one story, one site and one owner. Otherwise the length says nothing.
    pub is_kin: bool,
}

/// The one rule for feeds and pages.
pub(super) fn place(shown: &Version, new: &Version, standing: Standing) -> Outcome {
    let is_short = is_much_shorter(new.content.length(), shown.content.length());
    let completes = standing.is_excerpt && !new.is_excerpt && standing.is_kin && !is_short;
    match standing.is_saved {
        true if completes => Outcome::Takes,
        true if says_more(shown, new) => Outcome::Waits,
        true => Outcome::Drops,
        false if is_short && standing.is_kin => Outcome::Waits,
        false => Outcome::Takes,
    }
}

/// Notes that the site gives the text again that a saved article shows. The text itself stays as it is.
pub(super) fn note_return(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
    shown: &Version,
) -> Result<(), StoreError> {
    let before = seen_at(tx, article, source)?;
    let at = came_back(tx, article, source, shown, before)?;
    if at != before {
        tx.prepare_cached(
            "UPDATE article_content SET seen_at = ?3 WHERE article_id = ?1 AND source = ?2",
        )?
        .execute(params![Id(article), source, Time(at)])?;
    }
    Ok(())
}

/// Keeps a text that does not take the place of the shown one.
pub(super) fn keep_refused(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
    refused: &mut Version,
) -> Result<(), StoreError> {
    refused.remove_forced_direction();
    let shown = readable(stored_version(tx, article, source))?.flatten();
    if shown.is_none_or(|shown| says_more(&shown, refused)) {
        insert(tx, article, source, refused, Timestamp::now(), false)?;
        thin(tx, article, source)?;
    }
    Ok(())
}

fn says_more(old: &Version, new: &Version) -> bool {
    is_new_version(words(old), words(new))
}

fn words(version: &Version) -> Words<'_> {
    Words {
        title: value(&version.metadata.title).map(String::as_str),
        blocks: &version.content.blocks,
    }
}

/// Makes a version of the text that is shown, with what the user did.
fn keep_shown(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
    shown: &Version,
    seen_at: Timestamp,
) -> Result<(), StoreError> {
    let version = insert_shown(tx, article, source, shown, seen_at)?;
    tx.prepare_cached(
        "INSERT INTO article_version_state (id, version_id, read_at, saved_at, updated_at, device_id)
         SELECT ?1, ?2, read_at, saved_at, ?5, (SELECT id FROM device)
         FROM article_content_state
         WHERE article_id = ?3 AND source = ?4 AND deleted_at IS NULL
             AND (read_at IS NOT NULL OR saved_at IS NOT NULL)
         ON CONFLICT (version_id) DO UPDATE SET
             read_at = ifnull(excluded.read_at, read_at),
             saved_at = ifnull(excluded.saved_at, saved_at),
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             deleted_at = NULL",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        Id(version),
        Id(article),
        source,
        Time(Timestamp::now())
    ])?;
    tx.prepare_cached(
        "UPDATE article_content_state SET
             read_at = NULL, saved_at = NULL, updated_at = ?3, device_id = (SELECT id FROM device)
         WHERE article_id = ?1 AND source = ?2",
    )?
    .execute(params![Id(article), source, Time(Timestamp::now())])?;
    Ok(())
}

/// The same without what the user did, which stays with the shown text.
fn insert_shown(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
    shown: &Version,
    seen_at: Timestamp,
) -> Result<Uuid, StoreError> {
    let version = match shown.text_of {
        Some(text) if exists(tx, text)? => text,
        _ => insert(tx, article, source, shown, seen_at, true)?,
    };
    tx.prepare_cached(
        "UPDATE article_version SET stood = max(stood, ?2), was_shown = max(was_shown, ?3)
         WHERE id = ?1",
    )?
    .execute(params![
        Id(version),
        Timestamp::now().duration_since(seen_at).as_secs(),
        // Behind a saved page it only waited, in older versions of the app.
        !shown.is_covered
    ])?;
    Ok(version)
}

fn exists(conn: &Connection, version: Uuid) -> rusqlite::Result<bool> {
    conn.prepare_cached("SELECT 1 FROM article_version WHERE id = ?1")?
        .exists([Id(version)])
}

/// Stores a version, or notes that the one with the same text came back. `may_be_first` is whether nothing came before it
/// that is not kept.
fn insert(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
    version: &Version,
    seen_at: Timestamp,
    may_be_first: bool,
) -> Result<Uuid, StoreError> {
    let (content, size) = pack(version)?;
    let origin = origin(tx, article, source, version)?;
    let id = tx
        .prepare_cached(
            "INSERT INTO article_version (
                 id, article_id, source, feed_version, entry, origin, metadata, block_format,
                 is_excerpt, lacks_pictures, content, size, text_length, hash, seen_at, is_first, last_seen_at
             ) VALUES (
                 ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                 ?16 AND NOT EXISTS (
                     SELECT 1 FROM article_version
                     WHERE article_id = ?2 AND source = ?3 AND is_first
                 ), ?15
             )
             ON CONFLICT (article_id, source, hash) DO UPDATE SET
                 is_first = max(is_first, excluded.is_first),
                 -- The entry that it came with last, unless another site says the same.
                 feed_version = iif(origin IS excluded.origin, excluded.feed_version, feed_version),
                 entry = iif(origin IS excluded.origin, excluded.entry, entry),
                 is_excerpt = iif(origin IS excluded.origin, excluded.is_excerpt, is_excerpt),
                 -- One that waits stood until the next one came.
                 stood = max(stood, ifnull(
                     unixepoch((
                         -- Also the shown one, which may have come after it.
                         SELECT min(came_at) FROM (
                             SELECT last_seen_at AS came_at FROM article_version
                             WHERE article_id = ?2 AND source = ?3
                             UNION ALL
                             SELECT seen_at FROM article_content
                             WHERE article_id = ?2 AND source = ?3
                         ) WHERE came_at > article_version.last_seen_at
                     )) - unixepoch(last_seen_at),
                     0
                 )),
                 last_seen_at = max(last_seen_at, excluded.last_seen_at)
             RETURNING id",
        )?
        .query_row(
            params![
                Id(Uuid::now_v7()),
                Id(article),
                source,
                version.entry.fingerprint,
                version.entry.story.as_ref().map(Json),
                origin.as_ref().map(Url::as_str),
                Json(&version.metadata),
                version.block_format,
                version.is_excerpt && !version.is_covered,
                version.lacks_pictures,
                content,
                size as i64,
                version.content.text.len() as i64,
                hash(version)?,
                Time(seen_at),
                may_be_first
            ],
            |row| Ok(row.get::<_, Id>(0)?.0),
        )?;
    Ok(id)
}

/// Where a text is from, as it is stored with a version.
fn origin(
    conn: &Connection,
    article: Uuid,
    source: ContentSource,
    version: &Version,
) -> rusqlite::Result<Option<Url>> {
    let site = site_of_text(conn, article, source, version)?;
    Ok(
        match version.origin.is_none() && source == ContentSource::Feed {
            // The rest of the address of a feed may be secret.
            true => site.as_ref().and_then(site_of),
            false => site,
        },
    )
}

fn hash(version: &Version) -> rusqlite::Result<[u8; 32]> {
    let Metadata { title, authors, .. } = &version.metadata;
    let text = (value(title), value(authors), &version.content.blocks);
    let json = serde_json::to_vec(&text).map_err(to_sql_error)?;
    Ok(Sha256::digest(json).into())
}

/// Gives the compressed content, and its size before that.
fn pack(version: &Version) -> rusqlite::Result<(Vec<u8>, usize)> {
    let content = Content {
        blocks: &version.content.blocks,
        tags: &version.tags,
    };
    let json = serde_json::to_vec(&content).map_err(to_sql_error)?;
    let mut packed = ZlibEncoder::new(vec![], Compression::default());
    let packed = packed.write_all(&json).and_then(|()| packed.finish());
    let packed = packed.map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
    Ok((packed, json.len()))
}

/// `None` when it is damaged. Never reads further than `size`, so a few bytes cannot fill the memory.
fn unpack(content: &[u8], size: i64) -> Option<Unpacked> {
    let size = u64::try_from(size).ok()?.min(MAX_UNPACKED);
    let mut json = vec![];
    let mut content = ZlibDecoder::new(content).take(size + 1);
    content.read_to_end(&mut json).ok()?;
    (json.len() as u64 == size).then(|| serde_json::from_slice(&json).ok())?
}

/// A row of `article_version`, for deciding which ones go.
struct Kept {
    id: Uuid,
    last_seen_at: Timestamp,
    stood: SignedDuration,
    bytes: u64,
    stays: bool,
}

/// The versions of one source, in the order in which the site gave them. These always stay: the first one,
/// those that the user read or saved, the one whose text is shown, and the newest, because it may be a text
/// that nothing else has any more. When the clock was set back, that is the one that was written last.
fn kept_of(conn: &Connection, article: Uuid, source: ContentSource) -> rusqlite::Result<Vec<Kept>> {
    let mut statement = conn.prepare_cached(
        "SELECT version.id, last_seen_at, stood,
             octet_length(content) + octet_length(metadata) + ifnull(octet_length(entry), 0),
             is_first
                 OR version.rowid = (
                     SELECT max(rowid) FROM article_version WHERE article_id = ?1 AND source = ?2
                 )
                 OR version.id IS (
                     SELECT text_of FROM article_content WHERE article_id = ?1 AND source = ?2
                 )
                 OR EXISTS (
                     SELECT 1 FROM article_version_state
                     WHERE version_id = version.id AND deleted_at IS NULL
                         AND (read_at IS NOT NULL OR saved_at IS NOT NULL)
                 )
         FROM article_version AS version
         WHERE article_id = ?1 AND source = ?2
         ORDER BY last_seen_at, version.id",
    )?;
    let kept = statement.query_map(params![Id(article), source], |row| {
        Ok(Kept {
            id: row.get::<_, Id>(0)?.0,
            // A damaged one is no reason to keep the feed from being saved.
            last_seen_at: or_missing(row, 1)?.map_or(Timestamp::MIN, |Time(time)| time),
            stood: SignedDuration::from_secs(row.get(2)?),
            bytes: row.get::<_, i64>(3)?.unsigned_abs(),
            stays: row.get(4)?,
        })
    })?;
    let mut kept = kept.collect::<rusqlite::Result<Vec<_>>>()?;
    if let Some(newest) = kept.last_mut() {
        newest.stays = true;
    }
    Ok(kept)
}

/// Drops versions of one source until those that may go are within the limits.
pub(super) fn thin(tx: &Transaction, article: Uuid, source: ContentSource) -> rusqlite::Result<()> {
    let mut kept = kept_of(tx, article, source)?;
    // Nothing else has to go for one that is too large by itself.
    for huge in kept.extract_if(.., |one| !one.stays && one.bytes > MAX_BYTES) {
        delete(tx, huge.id)?;
    }
    loop {
        let loose = || kept.iter().filter(|one| !one.stays);
        let bytes: u64 = loose().map(|one| one.bytes).sum();
        if loose().count() <= MAX_VERSIONS && bytes <= MAX_BYTES {
            return Ok(());
        }
        if drop_shortest(tx, &mut kept, |_| true)?.is_none() {
            return Ok(());
        }
    }
}

/// Of the versions that may go, drops the one that stood for the shortest time, and gives its size. So a feed
/// that changes its text all the time drops its own changes, and not a text that stood for a week. Its longest
/// time counts: a feed could otherwise bring that text back for a minute, to push it out.
fn drop_shortest(
    tx: &Transaction,
    kept: &mut Vec<Kept>,
    may_go: impl Fn(&Kept) -> bool,
) -> rusqlite::Result<Option<u64>> {
    // The newest one stays, so each that may go has a next one.
    let shortest = kept
        .array_windows()
        .enumerate()
        .filter(|(_, [one, _])| !one.stays && may_go(one))
        .min_by_key(|(_, [one, next])| {
            let until_next = next.last_seen_at.duration_since(one.last_seen_at);
            one.stood.max(until_next)
        });
    let Some((shortest, _)) = shortest else {
        return Ok(None);
    };
    let gone = kept.remove(shortest);
    delete(tx, gone.id)?;
    Ok(Some(gone.bytes))
}

fn delete(tx: &Transaction, version: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached("DELETE FROM article_version WHERE id = ?1")?
        .execute([Id(version)])?;
    Ok(())
}

/// Whether a version was written since `start`, so that it counts in the limit of a day. One from the future
/// comes from a wrong clock, and would count for too long.
fn is_since(start: Timestamp) -> impl Fn(&Kept) -> bool {
    let recent = first_id_at(start)..first_id_at(Timestamp::now() + SignedDuration::from_secs(1));
    move |one| recent.contains(&one.id)
}

/// Notes what the versions of an article take that were written since `start`: those that always stay, and
/// those that may go. `recent_content` must have a row for it already.
pub(super) fn count(
    tx: &Transaction,
    feed: &Id,
    article: Uuid,
    start: Timestamp,
) -> rusqlite::Result<()> {
    let (mut stay, mut loose) = (0, 0);
    for source in [ContentSource::Feed, ContentSource::Page] {
        for one in kept_of(tx, article, source)?
            .into_iter()
            .filter(is_since(start))
        {
            *(if one.stays { &mut stay } else { &mut loose }) += one.bytes as i64;
        }
    }
    tx.prepare_cached(
        "UPDATE recent_content SET kept_bytes = ?3, loose_bytes = ?4
         WHERE feed_id = ?1 AND article_id = ?2",
    )?
    .execute(params![feed, Id(article), stay, loose])?;
    Ok(())
}

/// Drops versions of a feed that were written since `start`, until those that may go take no more than
/// `room`. The article with the most of them is first. Each round drops one at least, or finds that the
/// article has none any more, so all rounds together take no longer than writing them did.
pub(super) fn give_up(
    tx: &Transaction,
    feed: &Id,
    start: Timestamp,
    mut loose: u64,
    room: u64,
) -> rusqlite::Result<()> {
    while loose > room {
        let most = tx
            .prepare_cached(
                "SELECT article_id, loose_bytes FROM recent_content
                 WHERE feed_id = ?1 AND loose_bytes > 0
                 ORDER BY loose_bytes DESC LIMIT 1",
            )?
            .query_row([feed], |row| {
                Ok((row.get::<_, Id>(0)?.0, row.get::<_, i64>(1)?.unsigned_abs()))
            })
            .optional()?;
        let Some((article, counted)) = most else {
            return Ok(());
        };
        let too_much = loose - room;
        let mut freed = 0;
        for source in [ContentSource::Feed, ContentSource::Page] {
            let mut kept = kept_of(tx, article, source)?;
            while freed < too_much
                && let Some(bytes) = drop_shortest(tx, &mut kept, is_since(start))?
            {
                freed += bytes;
            }
        }
        // The user may have read one meanwhile, and `thin` may have dropped others.
        count(tx, feed, article, start)?;
        loose = loose.saturating_sub(if freed == 0 { counted } else { freed });
    }
    Ok(())
}

/// When this device first saw the text that is shown. Only this and the view `entry_icon` read the
/// column, because it is empty for a text from before there were versions.
pub(super) fn seen_at(
    conn: &Connection,
    article: Uuid,
    source: ContentSource,
) -> rusqlite::Result<Timestamp> {
    let seen_at = conn
        .prepare_cached(
            "SELECT ifnull(seen_at, first_seen)
             FROM article_content JOIN article ON article.id = article_id
             WHERE article_id = ?1 AND source = ?2",
        )?
        .query_row(params![Id(article), source], |row| or_missing(row, 0))
        .optional()?;
    Ok(seen_at
        .flatten()
        .map_or_else(Timestamp::now, |Time(time)| time))
}

fn has_saved_mark(
    conn: &Connection,
    article: Uuid,
    source: ContentSource,
) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT 1 FROM article_content_state
         WHERE article_id = ?1 AND source = ?2 AND saved_at IS NOT NULL AND deleted_at IS NULL",
    )?
    .exists(params![Id(article), source])
}

/// A version that is newer than the shown text of its source.
struct Newer {
    id: Uuid,
    /// The first time.
    seen_at: Timestamp,
    last_seen_at: Timestamp,
}

/// Those of one source, the oldest first. Most articles have none, and then only an index is read.
fn waiting(
    conn: &Connection,
    article: Uuid,
    source: ContentSource,
) -> Result<Vec<Newer>, StoreError> {
    if !has_versions(conn, article)? {
        return Ok(vec![]);
    }
    let shown = seen_at(conn, article, source)?;
    let mut newer = conn.prepare_cached(
        "SELECT id, seen_at, last_seen_at FROM article_version
         WHERE article_id = ?1 AND source = ?2 AND last_seen_at > ?3
         ORDER BY last_seen_at, rowid",
    )?;
    let newer = newer.query_map(params![Id(article), source, Time(shown)], |row| {
        Ok(Newer {
            id: row.get::<_, Id>(0)?.0,
            seen_at: row.get::<_, Time>(1)?.0,
            last_seen_at: row.get::<_, Time>(2)?.0,
        })
    })?;
    Ok(collect_readable(newer)?.0)
}

fn has_versions(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    conn.prepare_cached("SELECT 1 FROM article_version WHERE article_id = ?1")?
        .exists([Id(article)])
}

/// A version as it was stored, with its source.
fn by_id(conn: &Connection, id: Uuid) -> rusqlite::Result<Option<(ContentSource, Version)>> {
    conn.prepare_cached(
        "SELECT article_id, source, feed_version, entry, metadata, content, size, block_format, is_excerpt,
             lacks_pictures, origin
         FROM article_version WHERE id = ?1",
    )?
    .query_row([Id(id)], |row| {
        let Id(article) = row.get(0)?;
        let content = unpack(row.get_ref(5)?.as_blob()?, row.get(6)?).ok_or_else(damaged)?;
        let Json(metadata) = row.get(4)?;
        let version = Version {
            entry: feed_version(row, 2, article)?,
            metadata,
            tags: content.tags,
            block_format: row.get(7)?,
            content: Extracted {
                text: plain_text(&content.blocks),
                blocks: content.blocks,
            },
            is_excerpt: row.get(8)?,
            is_covered: false,
            lacks_pictures: row.get(9)?,
            origin: or_missing(row, 10)?.map(|Link(origin)| origin),
            text_of: None,
        };
        Ok((row.get(1)?, version))
    })
    .optional()
}

/// Lets a version take the place of the shown text of its source. The lists come later.
fn take(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
    new: Version,
    came_at: Timestamp,
) -> Result<(), StoreError> {
    if let Some(old) = readable(stored_version(tx, article, source))?.flatten() {
        keep_shown(tx, article, source, &old, seen_at(tx, article, source)?)?;
        // The list shows no picture that this text does not have.
        if !pictures::names_same(&old, &new) {
            pictures::forget(tx, article, source)?;
        }
    }
    write_version(tx, article, source, &new, came_at)
}

/// Notes that what is shown belongs to the newest entry again. A page that was shown stays, however far the
/// entry went meanwhile, when `keeps_page`.
fn settle(tx: &Transaction, article: Uuid, keeps_page: bool) -> Result<(), StoreError> {
    tx.prepare_cached(
        "UPDATE article_content SET is_excerpt = 0, is_covered = 0
         WHERE article_id = ?1 AND is_covered",
    )?
    .execute([Id(article)])?;
    if !is_from_old_owner(tx, article)? {
        note_newest_entry(tx, article)?;
    }
    if keeps_page && !Shown::alone(tx, article)?.shows_page(tx)? {
        keep_page(tx, article, None)?;
    }
    Ok(())
}

/// Gives an article that no saved story shows any more what it would show if it had never been saved. Called
/// whenever that may be so, and does nothing for any other. Tells whether something changed.
pub(super) fn catch_up(tx: &Transaction, article: Uuid) -> Result<bool, StoreError> {
    let mut has_changed = is_behind(tx, article)?;
    if !has_changed && !has_versions(tx, article)? {
        return Ok(false);
    }
    if merge::is_saved_as_shown(tx, article)? {
        return Ok(false);
    }
    let Some(feed) = feed_of(tx, article)? else {
        return Ok(false);
    };
    let keeps_page = Shown::alone(tx, article)?.shows_page(tx)?;
    for source in [ContentSource::Feed, ContentSource::Page] {
        let newer = waiting(tx, article, source)?;
        if newer.is_empty() {
            continue;
        }
        let Some(mut shown) = readable(stored_version(tx, article, source))?.flatten() else {
            continue;
        };
        let shown_since = seen_at(tx, article, source)?;
        let mut newest = None;
        for one in newer {
            // Nobody is shown the words of a new owner without a word.
            if !had_one_owner(tx, feed, shown_since, one.seen_at)? {
                continue;
            }
            let Some((_, new)) = readable(by_id(tx, one.id))?.flatten() else {
                continue;
            };
            let is_kin = is_same_host(
                site_of_text(tx, article, source, &new)?,
                site_of_text(tx, article, source, &shown)?,
            );
            // Such as a login page, or the page of another link.
            if source == ContentSource::Page && !is_kin {
                continue;
            }
            let standing = Standing {
                is_saved: false,
                is_excerpt: false,
                is_kin,
            };
            if place(&shown, &new, standing) == Outcome::Takes {
                newest = Some(one);
                shown = new;
            }
        }
        if let Some(newest) = newest {
            take(tx, article, source, shown, newest.last_seen_at)?;
            has_changed = true;
        }
    }
    settle(tx, article, keeps_page)?;
    Ok(has_changed)
}

/// Where a text came from, also when only its feed or its entry tells that: both can lead elsewhere later.
pub(super) fn site_of_text(
    conn: &Connection,
    article: Uuid,
    source: ContentSource,
    version: &Version,
) -> rusqlite::Result<Option<Url>> {
    if version.origin.is_some() {
        return Ok(version.origin.clone());
    }
    match (source, feed_of(conn, article)?) {
        (ContentSource::Page, _) => merge::page_origin(conn, article),
        (ContentSource::Feed, Some(feed)) => merge::origin_or_own(conn, feed, None),
        (ContentSource::Feed, None) => Ok(None),
    }
}

/// The texts of the article that a story shows which may stand in its history, and what is known about the
/// shown ones. Read without any text.
pub(super) struct Texts {
    /// Not that which stands for the story.
    article: Uuid,
    texts: Vec<Text>,
    feed: Option<Stored>,
    page: Option<Stored>,
}

/// The row of a version.
struct Text {
    id: Uuid,
    source: ContentSource,
    last_seen_at: Timestamp,
    is_first: bool,
    is_excerpt: bool,
    /// Whether it is newer than the shown one of its source.
    waits: bool,
    read_at: Option<Timestamp>,
    saved_at: Option<Timestamp>,
}

impl Text {
    fn known_at(&self) -> Option<Timestamp> {
        self.read_at.max(self.saved_at)
    }
}

/// What stands in `article_content`.
struct Stored {
    seen_at: Timestamp,
    /// Unless a version is.
    is_first: bool,
    is_read: bool,
    is_saved: bool,
}

/// An article as the reader shows it, but for the comment, and its texts when it has more than one.
fn read_with_texts(
    conn: &Connection,
    article: Uuid,
) -> Result<(Article, Option<Texts>), StoreError> {
    let (article, shown) = read_shown(conn, article)?.ok_or(StoreError::NotFound)?;
    let texts = Texts::of(conn, &shown, article.sources.len() == 1)?;
    Ok((article, texts))
}

impl Texts {
    /// `None` for an article that has only what is shown. `is_alone` is whether no other feed has the story.
    ///
    /// A text of a feed counts when it came from the host of the shown one. A blog that moved keeps its texts
    /// from before, but not in a story of several feeds: there, a hostile one could send us on to the feed of a
    /// newspaper, and its own words would stand in the history of that. A page counts when it is on the site
    /// of the feed, or is the very page of another site that is shown alone.
    pub fn of(
        conn: &Connection,
        shown: &Shown,
        is_alone: bool,
    ) -> Result<Option<Texts>, StoreError> {
        let article = shown.article;
        if !has_versions(conn, article)? {
            return Ok(None);
        }
        let Some(feed) = feed_of(conn, article)? else {
            return Ok(None);
        };
        let mut rows = conn.prepare_cached(
            "SELECT article_version.id, source, seen_at, last_seen_at, is_first, was_shown, is_excerpt, origin,
                 hash, read_at, saved_at
             FROM article_version
             LEFT JOIN article_version_state
                 ON version_id = article_version.id AND deleted_at IS NULL
             WHERE article_id = ?1
             ORDER BY last_seen_at, article_version.rowid",
        )?;
        struct Beside {
            version: Version,
            site: Option<Url>,
            hash: [u8; 32],
            stored: Stored,
        }
        let beside = |source| -> Result<Option<Beside>, StoreError> {
            let is_shown = match source {
                ContentSource::Feed => shown.how.has_feed(),
                ContentSource::Page => shown.how.has_page(),
            };
            let version = match is_shown {
                true => readable(stored_version(conn, article, source))?.flatten(),
                false => None,
            };
            let Some(version) = version else {
                return Ok(None);
            };
            let seen_at = seen_at(conn, article, source)?;
            Ok(Some(Beside {
                site: site_of_text(conn, article, source, &version)?,
                hash: hash(&version)?,
                stored: Stored::of(conn, article, source, seen_at)?,
                version,
            }))
        };
        let mut of_feed = beside(ContentSource::Feed)?;
        let mut of_page = beside(ContentSource::Page)?;
        let mut texts = vec![];
        let rows = rows.query_map([Id(article)], |row| {
            let text = Text {
                id: row.get::<_, Id>(0)?.0,
                source: row.get(1)?,
                last_seen_at: row.get::<_, Time>(3)?.0,
                is_first: row.get(4)?,
                is_excerpt: row.get(6)?,
                waits: false,
                read_at: or_missing(row, 9)?.map(|Time(at)| at),
                saved_at: or_missing(row, 10)?.map(|Time(at)| at),
            };
            let first_seen = row.get::<_, Time>(2)?.0;
            let was_shown: bool = row.get(5)?;
            let origin = or_missing(row, 7)?.map(|Link(origin)| origin);
            let hash: [u8; 32] = row.get(8)?;
            Ok((text, first_seen, was_shown, origin, hash))
        })?;
        for (mut text, first_seen, was_shown, origin, hash) in collect_readable(rows)?.0 {
            let is_page = text.source == ContentSource::Page;
            let beside = match is_page {
                true => &mut of_page,
                false => &mut of_feed,
            };
            let Some(beside) = beside else {
                continue;
            };
            // It is there already, as the shown one.
            if hash == beside.hash || beside.version.text_of == Some(text.id) {
                beside.stored.is_read |= text.read_at.is_some();
                beside.stored.is_saved |= text.saved_at.is_some();
                continue;
            }
            beside.stored.is_first &= !text.is_first;
            text.waits = text.last_seen_at > beside.stored.seen_at;
            let is_here = match (is_page, shown.how) {
                (true, Use::PageAlone) => {
                    (origin.zip(beside.site.as_ref())).is_some_and(|(a, b)| same_page(&a, b))
                }
                (true, _) => match &origin {
                    Some(origin) => merge::is_from_site(conn, article, &page_key(origin))?,
                    None => false,
                },
                (false, _) => {
                    is_same_host(origin, beside.site.clone())
                        || is_alone && (was_shown || text.waits)
                }
            };
            // The site of a page that is shown alone has nothing to do with the owner of the feed.
            let is_same_owner = shown.how == Use::PageAlone
                || had_one_owner(conn, feed, first_seen, beside.stored.seen_at)?;
            if is_here && is_same_owner {
                texts.push(text);
            }
        }
        Ok(Some(Texts {
            article,
            texts,
            feed: of_feed.map(|one| one.stored),
            page: of_page.map(|one| one.stored),
        }))
    }

    /// What stands in the history beside the shown text. An excerpt is left out when a page has the whole
    /// text, and an earlier one when a feed has it.
    fn listed(&self, shown: &Article) -> impl Iterator<Item = &Text> {
        let is_of_page = shown.text_source == ContentSource::Page;
        let has_whole = !shown.is_excerpt || self.texts.iter().any(|one| !one.is_excerpt);
        self.texts
            .iter()
            .filter(move |one| !one.is_excerpt || !(is_of_page || has_whole && !one.waits))
    }

    fn has(&self, shown: &Article, version: Uuid) -> bool {
        self.listed(shown).any(|one| one.id == version)
    }

    /// One of `listed`, with its text. `NotFound` for any other, and for a damaged one.
    fn read(
        &self,
        conn: &Connection,
        shown: &Article,
        version: Uuid,
    ) -> Result<(ContentSource, Version), StoreError> {
        let found = match self.has(shown, version) {
            true => readable(by_id(conn, version))?.flatten(),
            false => None,
        };
        found.ok_or(StoreError::NotFound)
    }

    /// The newest text of a source that waits.
    fn newest(&self, shown: &Article, source: ContentSource) -> Option<&Text> {
        let newer = self.listed(shown);
        let newer = newer.filter(|one| one.waits && one.source == source);
        newer.max_by_key(|one| one.last_seen_at)
    }

    /// The one that the reader tells about. When a page is shown, a newer text of the feed is one only until
    /// the page was loaded again, because the page then has the last word.
    fn told(&self, shown: &Article) -> Option<&Text> {
        let of_feed = || self.newest(shown, ContentSource::Feed);
        match shown.text_source {
            ContentSource::Feed => of_feed(),
            ContentSource::Page => {
                let of_page = self.newest(shown, ContentSource::Page);
                let of_feed = of_feed().filter(|_| shown.page_outdated);
                of_page
                    .into_iter()
                    .chain(of_feed)
                    .max_by_key(|one| one.last_seen_at)
            }
        }
    }

    fn stored(&self, source: ContentSource) -> Option<&Stored> {
        match source {
            ContentSource::Feed => self.feed.as_ref(),
            ContentSource::Page => self.page.as_ref(),
        }
    }

    pub fn history(&self, shown: &Article) -> History {
        let others = self.listed(shown).count();
        let Some(stored) = self.stored(shown.text_source).filter(|_| others > 0) else {
            return History::default();
        };
        let told = self.told(shown);
        let earlier = || {
            let of_source = move |one: &&Text| one.source == shown.text_source && !one.waits;
            self.listed(shown).filter(of_source)
        };
        // What the user knows: the one that they read or saved last.
        let last_known = || {
            let known = earlier().filter(|one| one.known_at().is_some());
            known.max_by_key(|one| one.known_at())
        };
        let last = || earlier().max_by_key(|one| one.last_seen_at);
        History {
            count: others + 1,
            updated_at: last().map(|_| stored.seen_at),
            compare_with: told.or_else(last_known).or_else(last).map(|one| one.id),
            waiting: told.map(|one| Waiting {
                id: one.id,
                seen_at: one.last_seen_at,
                why: if shown.saved { Why::Saved } else { Why::Short },
            }),
        }
    }

    fn infos(&self, shown: &Article) -> Vec<VersionInfo> {
        let mut infos: Vec<_> = self
            .listed(shown)
            .map(|one| VersionInfo {
                id: Some(one.id),
                seen_at: one.last_seen_at,
                source: one.source,
                is_newest: self.told(shown).is_some_and(|told| told.id == one.id),
                is_first: one.is_first,
                is_read: one.read_at.is_some(),
                is_saved: one.saved_at.is_some(),
            })
            .collect();
        let Some(stored) = self.stored(shown.text_source).filter(|_| !infos.is_empty()) else {
            return vec![];
        };
        infos.push(VersionInfo {
            id: None,
            seen_at: stored.seen_at,
            source: shown.text_source,
            is_newest: self.told(shown).is_none(),
            is_first: stored.is_first,
            is_read: stored.is_read,
            is_saved: stored.is_saved,
        });
        infos.sort_by_key(|one| Reverse(one.seen_at));
        infos
    }
}

impl Stored {
    fn of(
        conn: &Connection,
        article: Uuid,
        source: ContentSource,
        seen_at: Timestamp,
    ) -> rusqlite::Result<Stored> {
        let marks = conn
            .prepare_cached(
                "SELECT read_at IS NOT NULL, saved_at IS NOT NULL FROM article_content_state
                 WHERE article_id = ?1 AND source = ?2 AND deleted_at IS NULL",
            )?
            .query_row(params![Id(article), source], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let (is_read, is_saved) = marks.unwrap_or_default();
        Ok(Stored {
            seen_at,
            is_first: true,
            is_read,
            is_saved,
        })
    }
}

/// Notes that the user read or saved the text that a story shows now, with what other feeds may say beside
/// it. The page that opening the article may load counts as read when it comes, but only that one: a text that
/// changes under an open article is not read by that, or a feed could make texts that stay all night.
pub(super) fn mark_shown(
    tx: &Transaction,
    lead: Uuid,
    is_saved: bool,
    read_at: Option<Timestamp>,
    saved_at: Option<Timestamp>,
) -> rusqlite::Result<()> {
    let shown = merge::stored_choice(tx, lead, &merge::members(tx, lead)?)?;
    let mark = |article: Uuid, source: ContentSource| {
        tx.prepare_cached(
            "INSERT INTO article_content_state (
                 id, article_id, source, read_at, saved_at, updated_at, device_id
             )
             SELECT ?1, article_id, source, ?4, ?5, ?6, (SELECT id FROM device)
             FROM article_content WHERE article_id = ?2 AND source = ?3
             ON CONFLICT (article_id, source) DO UPDATE SET
                 read_at = ifnull(excluded.read_at, read_at),
                 saved_at = ifnull(excluded.saved_at, saved_at),
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL",
        )?
        .execute(params![
            Id(Uuid::now_v7()),
            Id(article),
            source,
            read_at.map(Time),
            saved_at.map(Time),
            Time(Timestamp::now())
        ])
    };
    let Shown { article, how } = shown;
    if how.has_feed() {
        mark(article, ContentSource::Feed)?;
    }
    if how.has_page() {
        // Not the page of what may be another story by now, which is not shown.
        if shown.shows_page(tx)? {
            mark(article, ContentSource::Page)?;
        }
        for (other, _) in merge::commenters(tx, lead, &shown, is_saved)? {
            mark(other, ContentSource::Feed)?;
        }
    }
    if let Some(read_at) = read_at {
        tx.prepare_cached(
            "INSERT INTO article_content_state (
                 id, article_id, source, next_read_at, updated_at, device_id
             )
             SELECT ?1, article_id, ?4, ?5, ?6, (SELECT id FROM device)
             FROM article_content AS feed
             WHERE article_id = ?2 AND source = ?3 AND NOT EXISTS (
                 SELECT 1 FROM article_content AS page
                 WHERE page.article_id = ?2 AND page.source = ?4
                     AND page.feed_version = feed.feed_version
             )
             ON CONFLICT (article_id, source) DO UPDATE SET
                 next_read_at = excluded.next_read_at,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL",
        )?
        .execute(params![
            Id(Uuid::now_v7()),
            Id(article),
            ContentSource::Feed,
            ContentSource::Page,
            Time(read_at),
            Time(Timestamp::now())
        ])?;
    }
    Ok(())
}

/// Marks what a saved story shows as saved, when that is another text than the one that was saved.
pub(super) fn note_saved(tx: &Transaction, lead: Uuid, shown: &Shown) -> Result<(), StoreError> {
    let is_saved = tx
        .prepare_cached(
            "SELECT 1 FROM item_state
             WHERE article_id = ?1 AND saved_at IS NOT NULL AND deleted_at IS NULL",
        )?
        .exists([Id(lead)])?;
    if !is_saved {
        return Ok(());
    }
    put_misplaced_page_away(tx, shown)?;
    let lacks = |source| Ok::<_, StoreError>(!has_saved_mark(tx, shown.article, source)?);
    if (shown.how.has_feed() && lacks(ContentSource::Feed)?)
        || (shown.shows_page(tx)? && lacks(ContentSource::Page)?)
    {
        mark_shown(tx, lead, true, None, Some(Timestamp::now()))?;
    }
    Ok(())
}

/// Keeps a page that nobody is shown only as a version.
pub(super) fn put_page_away(
    tx: &Transaction,
    article: Uuid,
    page: &Version,
) -> Result<(), StoreError> {
    let source = ContentSource::Page;
    keep_shown(tx, article, source, page, seen_at(tx, article, source)?)?;
    tx.prepare_cached("DELETE FROM article_content WHERE article_id = ?1 AND source = ?2")?
        .execute(params![Id(article), source])?;
    pictures::forget(tx, article, source)?;
    Ok(())
}

/// Marks a page that was just stored as read, when the user opened the article for it.
pub(super) fn page_came(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE article_content_state SET
             read_at = next_read_at, next_read_at = NULL, updated_at = ?3,
             device_id = (SELECT id FROM device)
         WHERE article_id = ?1 AND source = ?2 AND next_read_at IS NOT NULL",
    )?
    .execute(params![
        Id(article),
        ContentSource::Page,
        Time(Timestamp::now())
    ])?;
    Ok(())
}

/// The lowest ID that a row written at this moment can have.
pub(super) fn first_id_at(at: Timestamp) -> Uuid {
    let millis = u64::try_from(at.as_millisecond()).unwrap_or_default();
    Builder::from_unix_timestamp_millis(millis, &[0; 10]).into_uuid()
}

#[cfg(test)]
mod tests {
    use super::super::{NewItem, TestStore};
    use super::*;
    use crate::blocks::{BlockKind, Inline};

    /// Without waiting for the disk, which takes long for so many.
    #[test]
    fn a_feed_that_changes_each_time_stays_within_its_limits() {
        let store = TestStore::new();
        store
            .conn()
            .pragma_update(None, "synchronous", false)
            .unwrap();
        let feed = Url::parse("https://a.example/feed").unwrap();
        let feed = store.add_feed(&feed, "A", None).unwrap();
        for n in 0..2_000 {
            let text = format!("The council counted {n} lamps in the harbour.");
            let text = vec![Inline::Text(text)];
            let kind = BlockKind::Paragraph { text };
            let item = NewItem {
                feed_id: feed,
                item_key: "one".into(),
                link: None,
                metadata: Metadata::default(),
                tags: vec![],
                text: String::new(),
                blocks: vec![Block { id: 0, kind }],
                is_excerpt: false,
                lacks_pictures: false,
                discussion: None,
                points: None,
                audio: None,
                origin: None,
            };
            store.save_item(item).unwrap();
        }
        let conn = store.conn();
        let sql = "SELECT count(*), sum(octet_length(content)) FROM article_version";
        let (count, bytes): (u32, i64) = conn
            .query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        assert_eq!(
            count as usize,
            MAX_VERSIONS + 2,
            "with the first and the newest"
        );
        assert!(bytes < 10_000, "{bytes}");
    }

    #[test]
    fn unpacking_stops_at_the_size_of_the_row() {
        let pack = |json: &[u8]| {
            let mut packed = ZlibEncoder::new(vec![], Compression::best());
            packed.write_all(json).unwrap();
            packed.finish().unwrap()
        };
        let json = br#"{"blocks":[],"tags":[]}"#;
        let size = json.len() as i64;
        assert!(unpack(&pack(json), size).is_some());
        for wrong in [size - 1, size + 1, 0, -1, i64::MAX, i64::MIN] {
            assert!(unpack(&pack(json), wrong).is_none(), "{wrong}");
        }
        // Valid JSON, but far more than its row says.
        let bomb = [&json[..], &vec![b' '; 5_000_000]].concat();
        assert!(unpack(&pack(&bomb), size).is_none());
        assert!(unpack(b"", size).is_none());
    }

    #[test]
    fn the_first_id_of_a_moment_is_below_all_of_it() {
        let before = first_id_at(Timestamp::now());
        let id = Uuid::now_v7();
        let after = first_id_at(Timestamp::now() + SignedDuration::from_secs(1));
        assert!(before <= id && id < after);
    }
}
