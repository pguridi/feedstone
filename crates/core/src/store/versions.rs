//! The texts of an article that are not shown: earlier ones, and newer ones that did not take their place.
//!
//! What is written here happens in the transaction that replaces a text, so there is never one without
//! the other.

use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use jiff::{SignedDuration, Timestamp};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::{Builder, Uuid};

use super::articles::{ContentSource, Version, feed_of, shows_page, stored_version};
use super::merge::{self, Shown, Use};
use super::{
    Id, Json, Link, Store, StoreError, Time, collect_readable, or_missing, readable, to_sql_error,
};
use crate::blocks::Block;
use crate::changes::{Words, is_new_version};
use crate::extract::metadata::{Metadata, site_of, value};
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
    let content = content.ok_or_else(|| {
        // Without its text, which nobody may log.
        rusqlite::Error::FromSqlConversionFailure(4, Type::Blob, "a damaged version".into())
    })?;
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
    // A mixture is no new text, and `keep_cut` kept both that it is made of.
    if new.text_of.is_some() {
        return Ok(seen_at);
    }
    let is_new = says_more(old, new);
    if is_new || (has_saved_mark(tx, article, source)? && hash(old)? != hash(new)?) {
        keep_shown(tx, article, source, old, seen_at)?;
    }
    Ok(if is_new { Timestamp::now() } else { seen_at })
}

/// Keeps a much shorter text, and the longer one whose words go on being shown under its title. Gives the
/// version with these words.
pub(super) fn keep_cut(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
    shown: &Version,
    cut: &Version,
) -> Result<Uuid, StoreError> {
    let seen_at = seen_at(tx, article, source)?;
    let text = keep_shown(tx, article, source, shown, seen_at)?;
    insert(tx, article, source, cut, Timestamp::now(), false)?;
    Ok(text)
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

/// Makes a version of the text that is shown, with what the user did. Gives the version.
fn keep_shown(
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
        // Behind a saved page it only waited.
        !shown.is_covered
    ])?;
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
                 -- One that waits stood until the next one came.
                 stood = max(stood, ifnull(
                     unixepoch((
                         SELECT min(next.last_seen_at) FROM article_version AS next
                         WHERE next.article_id = ?2 AND next.source = ?3
                             AND next.last_seen_at > article_version.last_seen_at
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

/// Where a text is from, also when only its feed or its entry tells that: both can lead elsewhere later.
fn origin(
    conn: &Connection,
    article: Uuid,
    source: ContentSource,
    version: &Version,
) -> rusqlite::Result<Option<Url>> {
    if version.origin.is_some() {
        return Ok(version.origin.clone());
    }
    match source {
        ContentSource::Page => merge::page_origin(conn, article),
        ContentSource::Feed => {
            let Some(feed) = feed_of(conn, article)? else {
                return Ok(None);
            };
            // The rest of its address may be secret.
            let address = merge::origin_or_own(conn, feed, None)?;
            Ok(address.as_ref().and_then(site_of))
        }
    }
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
        if how == Use::PageAlone || shows_page(tx, article)? {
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
