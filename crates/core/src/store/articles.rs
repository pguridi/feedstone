//! Queries for articles, their content and their read state.

use std::collections::HashSet;
use std::collections::hash_map::{Entry, HashMap};
use std::sync::atomic::Ordering;

use jiff::{SignedDuration, Timestamp};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Params, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;
use uuid::Uuid;

use super::{Id, Link, Store, StoreError, Time, collect_readable, not_found, readable};
use crate::blocks::{BLOCK_FORMAT, Block};
use crate::extract::choose::{Extracted, more_complete};
use crate::extract::metadata::{
    Metadata, Sourced, count_words, merge, sort_date, without_tracking,
};
use crate::extract::tags::{PublisherTag, clean_tags};
use crate::hash::fnv1a;

/// A tag is site-wide when more than half of a feed's latest items have it.
const RECENT_ITEMS: u32 = 50;
/// With fewer items than this, no tag is site-wide.
const MIN_ITEMS: u32 = 10;

/// How much new content one feed may add in `CONTENT_WINDOW`, in bytes of stored blocks and text.
/// Text is kept forever, so a hostile feed could otherwise fill the disk.
const MAX_NEW_CONTENT: u64 = 50_000_000;
const CONTENT_WINDOW: SignedDuration = SignedDuration::from_hours(24);

/// One entry of a feed, ready to be saved. `text` is the plain text of `blocks`.
pub struct NewItem {
    pub feed_id: Uuid,
    /// The entry's ID within its feed.
    pub item_key: String,
    pub link: Option<Url>,
    pub metadata: Metadata,
    pub tags: Vec<PublisherTag>,
    pub blocks: Vec<Block>,
    pub text: String,
}

/// What happened to the article of a saved item, with the article's ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    Created(Uuid),
    Updated(Uuid),
    Unchanged(Uuid),
    /// Nothing was saved, because the feed brought too much new content in the last day. The item
    /// can be saved later.
    LeftOut,
}

/// What is known about an article.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentSource {
    /// Only what the feed says.
    Feed,
    /// Also what the article's own page says. The text is that of the more complete one.
    Page,
}

/// What the feed said about an article at some moment. Two are equal when it said the same.
/// The default is that of no article.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeedVersion {
    fingerprint: i64,
    /// The hash of the normalized link.
    link: Option<u64>,
}

impl FeedVersion {
    fn new(fingerprint: i64, normalized_link: Option<&str>) -> Self {
        let link = normalized_link.map(|link| fnv1a(link.as_bytes()));
        FeedVersion { fingerprint, link }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Article {
    pub id: Uuid,
    pub feed_id: Uuid,
    /// The entry's ID within its feed.
    pub item_key: String,
    pub link: Option<Url>,
    pub content_source: ContentSource,
    /// The feed's entry is not the one the page was loaded for, so load the page again.
    pub page_outdated: bool,
    /// Give it back to `save_page` with the page that was loaded for it.
    pub feed_version: FeedVersion,
    pub metadata: Metadata,
    /// Without site-wide tags.
    pub tags: Vec<PublisherTag>,
    pub blocks: Vec<Block>,
}

/// An article as shown in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArticleSummary {
    pub id: Uuid,
    pub title: Option<String>,
    pub site_name: Option<String>,
    pub sort_date: Timestamp,
    pub read: bool,
    /// Without site-wide tags.
    pub tags: Vec<PublisherTag>,
}

/// The form of a link by which items are matched to an article.
pub fn normalize_link(url: &Url) -> String {
    without_tracking(url).into()
}

impl Store {
    /// Saves an item. Its article is the one of an item of the same feed that has
    /// - the same ID, unless the link, title and date all differ: then the feed used the ID again
    ///   for another story;
    /// - or the same link and title, because feeds change IDs. Not when the dates differ, because
    ///   all episodes of a podcast may have one link and one title.
    ///
    /// Other feeds are never matched, so none can replace another's article.
    ///
    /// Only what the feed says is replaced. When it changed, the article's page becomes outdated.
    /// Text that shrinks to less than half is kept, because the feed probably cut it. When the link
    /// changed, the entry is about something else, so its old text and its page are dropped.
    pub fn save_item(&self, item: NewItem) -> Result<Saved, StoreError> {
        let feed = Id(item.feed_id);
        let link = item.link.as_ref().map(Url::as_str);
        let normalized_link = item.link.as_ref().map(normalize_link);
        let title_key = value(&item.metadata.title).and_then(|title| title_key(title));
        let published = value(&item.metadata.published).map(|date| Time(date.at));
        let fingerprint = fingerprint(BLOCK_FORMAT, &item, normalized_link.as_deref())?;

        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Always the newest item, because older ones may hold what the feed said long ago.
        let same_key = find_item(
            &tx,
            "SELECT id, article_id, fingerprint, normalized_link FROM item
             WHERE feed_id = ?1 AND item_key = ?2
                 AND NOT ifnull(normalized_link <> ?3 AND title_key <> ?4 AND published <> ?5, 0)
             ORDER BY id DESC
             LIMIT 1",
            params![feed, item.item_key, normalized_link, title_key, published],
        )?;
        let own_row = same_key.as_ref().map(|known| known.row);
        let known = match same_key {
            Some(known) => Some(known),
            None => find_by_link(
                &tx,
                &feed,
                normalized_link.as_deref(),
                title_key.as_deref(),
                &published,
            )?,
        };

        let saved = match &known {
            None => Saved::Created(Uuid::now_v7()),
            Some(known) if known.fingerprint == fingerprint => Saved::Unchanged(known.article),
            Some(known) => Saved::Updated(known.article),
        };
        let (Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id)) = saved else {
            return Ok(saved);
        };

        if let Saved::Created(_) = saved {
            tx.prepare_cached(
                "INSERT INTO article (id, first_seen, sort_date) VALUES (?1, ?2, ?2)",
            )?
            .execute(params![Id(id), Time(Timestamp::now())])?;
        }
        let stored = match &known {
            Some(_) => readable(version(&tx, id, ContentSource::Feed))?.flatten(),
            None => None,
        };
        let is_unchanged = matches!(saved, Saved::Unchanged(_));
        let link_changed = known.is_some_and(|known| known.link != normalized_link);
        if link_changed {
            delete_page(&tx, id)?;
        }
        // An article that is damaged is saved again.
        if !is_unchanged || stored.is_none() || !lists_are_readable(&tx, id)? {
            let mut version = Version {
                fingerprint,
                metadata: item.metadata,
                tags: item.tags,
                block_format: BLOCK_FORMAT,
                content: Extracted {
                    blocks: item.blocks,
                    text: item.text,
                },
            };
            if let Some(stored) = stored.filter(|_| !link_changed) {
                version.keep_longer_text(stored);
            }
            save_version(&tx, id, ContentSource::Feed, &version)?;
            let new_content = count_new_content(&tx, &feed, id)?;
            if !is_unchanged && new_content > MAX_NEW_CONTENT {
                return Ok(Saved::LeftOut); // and the transaction rolls back
            }
        }

        // The link may differ even in an unchanged entry, in what `normalize_link` removes.
        tx.prepare_cached(
            "INSERT INTO item (
                 id, feed_id, item_key, article_id, link, normalized_link, title_key, published,
                 fingerprint
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (id) DO UPDATE SET
                 link = excluded.link,
                 normalized_link = excluded.normalized_link,
                 title_key = excluded.title_key,
                 published = excluded.published,
                 fingerprint = excluded.fingerprint
             WHERE fingerprint <> excluded.fingerprint OR link IS NOT excluded.link",
        )?
        .execute(params![
            own_row,
            feed,
            item.item_key,
            Id(id),
            link,
            normalized_link,
            title_key,
            published,
            fingerprint
        ])
        .map_err(not_found)?;
        tx.commit()?;
        Ok(saved)
    }

    /// Saves what an article's page says, as it is: the feed's version is kept beside it.
    /// `loaded_for` is from the `Article` that the page was loaded for. If the feed changed since,
    /// the page is outdated from the start. If the feed changed the link, the page belongs to
    /// something else, and nothing is saved.
    pub fn save_page(
        &self,
        article: Uuid,
        loaded_for: FeedVersion,
        metadata: Metadata,
        tags: Vec<PublisherTag>,
        blocks: Vec<Block>,
        text: String,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let link = tx
            .prepare_cached(
                "SELECT normalized_link FROM item WHERE article_id = ?1 ORDER BY id DESC LIMIT 1",
            )?
            .query_row([Id(article)], |row| row.get::<_, Option<String>>(0))
            .optional()?
            .ok_or(StoreError::NotFound)?;
        if FeedVersion::new(0, link.as_deref()).link != loaded_for.link {
            return Ok(());
        }
        let version = Version {
            fingerprint: loaded_for.fingerprint,
            metadata,
            tags,
            block_format: BLOCK_FORMAT,
            content: Extracted { blocks, text },
        };
        save_version(&tx, article, ContentSource::Page, &version)?;
        tx.commit()?;
        Ok(())
    }

    /// An article, combined from what its feed and its page say. A damaged page counts as not
    /// loaded, so that it is loaded again.
    pub fn article(&self, id: Uuid) -> Result<Option<Article>, StoreError> {
        let conn = self.conn();
        let Some(feed) = version(&conn, id, ContentSource::Feed)? else {
            return Ok(None);
        };
        let page = readable(version(&conn, id, ContentSource::Page))?.flatten();
        let mut tags = feed.tags;
        if let Some(page) = &page {
            tags.extend_from_slice(&page.tags);
        }
        let tags = without_site_wide(&conn, id, tags, &mut HashMap::new())?;
        // The newest item has the ID that the feed uses now.
        let (Id(feed_id), item_key, link) = conn.query_row(
            "SELECT feed_id, item_key, link FROM item
             WHERE article_id = ?1
             ORDER BY id DESC
             LIMIT 1",
            [Id(id)],
            |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, Option<Link>>(2)?)),
        )?;
        // Comparing two long texts takes a while.
        drop(conn);

        let link = link.map(|link| link.0);
        let normalized_link = link.as_ref().map(normalize_link);
        let feed_version = FeedVersion::new(feed.fingerprint, normalized_link.as_deref());
        let (content_source, page_outdated, metadata, content) = match page {
            None => (ContentSource::Feed, false, feed.metadata, feed.content),
            Some(page) => {
                let page_outdated = page.fingerprint != feed.fingerprint;
                let mut metadata = merge(page.metadata, feed.metadata);
                let content = more_complete(page.content, feed.content);
                metadata.word_count = count_words(&content.text);
                (ContentSource::Page, page_outdated, metadata, content)
            }
        };
        Ok(Some(Article {
            id,
            feed_id,
            item_key,
            link,
            content_source,
            page_outdated,
            feed_version,
            metadata,
            tags,
            blocks: content.blocks,
        }))
    }

    /// The newest articles, by `sort_date`. Damaged ones are left out: see `skipped`.
    pub fn latest(&self, limit: u32) -> Result<Vec<ArticleSummary>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare_cached(
            "SELECT article.id, title, site_name, sort_date, read_at IS NOT NULL
             FROM article
             LEFT JOIN item_state ON article_id = article.id AND deleted_at IS NULL
             ORDER BY sort_date DESC, article.id DESC
             LIMIT ?1",
        )?;
        let rows = statement.query_map([limit], |row| {
            Ok(ArticleSummary {
                id: row.get::<_, Id>(0)?.0,
                title: row.get(1)?,
                site_name: row.get(2)?,
                sort_date: row.get::<_, Time>(3)?.0,
                read: row.get(4)?,
                tags: vec![],
            })
        })?;
        let mut site_wide = HashMap::new();
        let summaries = rows.map(|row| {
            let mut summary = row?;
            let mut tags = tags(&conn, summary.id, ContentSource::Feed)?;
            // Those of a damaged page come back when it is loaded again.
            let page = readable(self::tags(&conn, summary.id, ContentSource::Page))?;
            tags.extend(page.unwrap_or_default());
            summary.tags = without_site_wide(&conn, summary.id, tags, &mut site_wide)?;
            Ok(summary)
        });
        let (latest, skipped) = collect_readable(summaries)?;
        self.skipped_articles.store(skipped, Ordering::Relaxed);
        Ok(latest)
    }

    pub fn mark_read(&self, id: Uuid) -> Result<(), StoreError> {
        let saved = self.conn().execute(
            "INSERT INTO item_state (id, article_id, read_at, updated_at, device_id)
             VALUES (?1, ?2, ?3, ?3, (SELECT id FROM device))
             ON CONFLICT (article_id) DO UPDATE SET
                 read_at = excluded.read_at,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL",
            params![Id(Uuid::now_v7()), Id(id), Time(Timestamp::now())],
        );
        saved.map_err(not_found)?;
        Ok(())
    }
}

/// The title as compared between items, or `None` when nothing is left of it.
fn title_key(title: &str) -> Option<String> {
    let words: Vec<_> = title.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" ").to_lowercase())
}

/// Tells whether a feed changed an entry. A new block format counts as a change, so that old
/// blocks are replaced.
fn fingerprint(
    block_format: u32,
    item: &NewItem,
    normalized_link: Option<&str>,
) -> rusqlite::Result<i64> {
    let entry = (
        block_format,
        normalized_link,
        &item.metadata,
        &item.tags,
        &item.blocks,
    );
    let json = serde_json::to_vec(&entry).map_err(to_sql_error)?;
    Ok(fnv1a(&json).cast_signed())
}

fn to_sql_error(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(error.into())
}

/// What is stored about an item that was saved before.
struct KnownItem {
    row: i64,
    article: Uuid,
    fingerprint: i64,
    /// Normalized.
    link: Option<String>,
}

fn find_item(
    conn: &Connection,
    sql: &str,
    params: impl Params,
) -> rusqlite::Result<Option<KnownItem>> {
    conn.prepare_cached(sql)?
        .query_row(params, |row| {
            Ok(KnownItem {
                row: row.get(0)?,
                article: row.get::<_, Id>(1)?.0,
                fingerprint: row.get(2)?,
                link: row.get(3)?,
            })
        })
        .optional()
}

/// Finds the newest item with this link and title, whose date is the same or is missing on one side.
fn find_by_link(
    conn: &Connection,
    feed: &Id,
    link: Option<&str>,
    title_key: Option<&str>,
    published: &Option<Time>,
) -> rusqlite::Result<Option<KnownItem>> {
    let with_date = |date: &Option<Time>| {
        find_item(
            conn,
            "SELECT id, article_id, fingerprint, normalized_link FROM item
             WHERE feed_id = ?1 AND normalized_link = ?2 AND title_key = ?3 AND published IS ?4
             ORDER BY id DESC
             LIMIT 1",
            params![feed, link, title_key, date],
        )
    };
    let same_date = with_date(published)?;
    if same_date.is_some() {
        return Ok(same_date);
    }
    // In a query of its own, because with `OR` SQLite would read every episode of a podcast.
    match published {
        Some(_) => with_date(&None),
        None => find_item(
            conn,
            "SELECT id, article_id, fingerprint, normalized_link FROM item
             WHERE feed_id = ?1 AND normalized_link = ?2 AND title_key = ?3
             ORDER BY id DESC
             LIMIT 1",
            params![feed, link, title_key],
        ),
    }
}

/// What a feed or a page says about an article, as it was given.
struct Version {
    /// Of the feed's entry. For a page, of the entry it was loaded for.
    fingerprint: i64,
    metadata: Metadata,
    tags: Vec<PublisherTag>,
    block_format: u32,
    content: Extracted,
}

impl Version {
    /// Keeps the stored text when less than half of its words are left: the feed probably cut it.
    fn keep_longer_text(&mut self, stored: Version) {
        let words = count_words(&stored.content.text);
        if count_words(&self.content.text).saturating_mul(2) < words {
            self.metadata.word_count = words;
            self.block_format = stored.block_format;
            self.content = stored.content;
        }
    }
}

/// Saves one version of an article over the one of the same source.
fn save_version(
    tx: &Transaction,
    id: Uuid,
    source: ContentSource,
    version: &Version,
) -> Result<(), StoreError> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO article_content (
             article_id, source, feed_version, metadata, block_format, blocks, text
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        Id(id),
        source,
        version.fingerprint,
        Json(&version.metadata),
        version.block_format,
        Json(&version.content.blocks),
        version.content.text
    ])
    .map_err(not_found)?;

    tx.prepare_cached("DELETE FROM article_tag WHERE article_id = ?1 AND source = ?2")?
        .execute(params![Id(id), source])?;
    let mut add_tag = tx.prepare_cached(
        "INSERT INTO article_tag (article_id, source, position, display, key)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (n, tag) in (0_u32..).zip(&version.tags) {
        add_tag.execute(params![Id(id), source, n, tag.display, tag.key])?;
    }
    update_lists(tx, id)
}

/// Forgets what the page of an article says. Save a version next, which updates the lists.
fn delete_page(tx: &Transaction, id: Uuid) -> rusqlite::Result<()> {
    let page = params![Id(id), ContentSource::Page];
    tx.prepare_cached("DELETE FROM article_content WHERE article_id = ?1 AND source = ?2")?
        .execute(page)?;
    tx.prepare_cached("DELETE FROM article_tag WHERE article_id = ?1 AND source = ?2")?
        .execute(page)?;
    Ok(())
}

/// Records what the feed says about an article as new content, and returns how many bytes the feed
/// added within `CONTENT_WINDOW`. An article counts once, however often it changes.
fn count_new_content(tx: &Transaction, feed: &Id, article: Uuid) -> Result<u64, StoreError> {
    let now = Timestamp::now();
    // A date in the future comes from a wrong clock, and would count for too long.
    tx.prepare_cached(
        "DELETE FROM recent_content WHERE feed_id = ?1 AND NOT saved_at BETWEEN ?2 AND ?3",
    )?
    .execute(params![feed, Time(now - CONTENT_WINDOW), Time(now)])?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO recent_content (feed_id, article_id, saved_at, bytes)
         SELECT ?1, article_id, ?3, octet_length(blocks) + octet_length(text)
         FROM article_content WHERE article_id = ?2 AND source = ?4",
    )?
    .execute(params![feed, Id(article), Time(now), ContentSource::Feed])
    .map_err(not_found)?;
    let bytes: i64 = tx
        .prepare_cached("SELECT sum(bytes) FROM recent_content WHERE feed_id = ?1")?
        .query_row([feed], |row| row.get(0))?;
    Ok(bytes.unsigned_abs())
}

/// Works out again what the lists show of an article. What is damaged counts as missing.
fn update_lists(tx: &Transaction, id: Uuid) -> Result<(), StoreError> {
    let feed = metadata(tx, id, ContentSource::Feed)?.unwrap_or_default();
    let shown = match metadata(tx, id, ContentSource::Page)? {
        Some(page) => merge(page, feed),
        None => feed,
    };
    let first_seen = tx
        .prepare_cached("SELECT first_seen FROM article WHERE id = ?1")?
        .query_row([Id(id)], |row| row.get(0));
    let first_seen = readable(first_seen)?.map_or_else(Timestamp::now, |Time(time)| time);
    tx.prepare_cached(
        "UPDATE article SET first_seen = ?2, sort_date = ?3, title = ?4, site_name = ?5
         WHERE id = ?1",
    )?
    .execute(params![
        Id(id),
        Time(first_seen),
        Time(sort_date(&shown, first_seen)),
        value(&shown.title),
        value(&shown.site_name)
    ])?;

    tx.prepare_cached("DELETE FROM article_author WHERE article_id = ?1")?
        .execute([Id(id)])?;
    let mut add_author = tx.prepare_cached(
        "INSERT INTO article_author (article_id, position, name) VALUES (?1, ?2, ?3)",
    )?;
    for (n, name) in (0_u32..).zip(value(&shown.authors).into_iter().flatten()) {
        add_author.execute(params![Id(id), n, name])?;
    }
    Ok(())
}

/// Whether everything that `update_lists` writes can be read back.
fn lists_are_readable(conn: &Connection, id: Uuid) -> rusqlite::Result<bool> {
    let read = conn
        .prepare_cached(
            "SELECT first_seen, sort_date, title, site_name,
                 (SELECT group_concat(name) FROM article_author WHERE article_id = article.id)
             FROM article WHERE id = ?1",
        )?
        .query_row([Id(id)], |row| {
            let _: (Time, Time) = (row.get(0)?, row.get(1)?);
            let _: [Option<String>; 3] = [row.get(2)?, row.get(3)?, row.get(4)?];
            Ok(())
        });
    Ok(readable(read)?.is_some())
}

fn version(
    conn: &Connection,
    id: Uuid,
    source: ContentSource,
) -> rusqlite::Result<Option<Version>> {
    let tags = tags(conn, id, source)?;
    conn.prepare_cached(
        "SELECT feed_version, metadata, blocks, text, block_format FROM article_content
         WHERE article_id = ?1 AND source = ?2",
    )?
    .query_row(params![Id(id), source], |row| {
        let (Json(metadata), Json(blocks)) = (row.get(1)?, row.get(2)?);
        Ok(Version {
            fingerprint: row.get(0)?,
            metadata,
            tags,
            block_format: row.get(4)?,
            content: Extracted {
                blocks,
                text: row.get(3)?,
            },
        })
    })
    .optional()
}

/// `None` when it is missing or damaged.
fn metadata(
    conn: &Connection,
    id: Uuid,
    source: ContentSource,
) -> rusqlite::Result<Option<Metadata>> {
    let found = conn
        .prepare_cached(
            "SELECT metadata FROM article_content WHERE article_id = ?1 AND source = ?2",
        )?
        .query_row(params![Id(id), source], |row| row.get(0))
        .optional();
    Ok(readable(found)?.flatten().map(|Json(metadata)| metadata))
}

fn value<T>(field: &Option<Sourced<T>>) -> Option<&T> {
    field.as_ref().map(|field| &field.value)
}

fn tags(conn: &Connection, id: Uuid, source: ContentSource) -> rusqlite::Result<Vec<PublisherTag>> {
    conn.prepare_cached(
        "SELECT display, key FROM article_tag
         WHERE article_id = ?1 AND source = ?2
         ORDER BY position",
    )?
    .query_map(params![Id(id), source], |row| {
        Ok(PublisherTag {
            display: row.get(0)?,
            key: row.get(1)?,
        })
    })?
    .collect()
}

/// Leaves out the tags that are site-wide in any of the article's feeds, and repeated ones. `known`
/// keeps the site-wide tags of each feed between calls.
fn without_site_wide(
    conn: &Connection,
    id: Uuid,
    mut tags: Vec<PublisherTag>,
    known: &mut HashMap<Uuid, HashSet<String>>,
) -> rusqlite::Result<Vec<PublisherTag>> {
    if tags.is_empty() {
        return Ok(tags);
    }
    let mut statement =
        conn.prepare_cached("SELECT DISTINCT feed_id FROM item WHERE article_id = ?1")?;
    let feeds = statement.query_map([Id(id)], |row| row.get(0))?;
    for feed in feeds {
        let Id(feed) = feed?;
        let site_wide = match known.entry(feed) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(site_wide_tags(conn, feed)?),
        };
        tags.retain(|tag| !site_wide.contains(&tag.key));
    }
    Ok(clean_tags(tags.into_iter().map(|tag| tag.display)))
}

/// The keys of the feed's site-wide tags. Only what the feed says counts. Worked out when reading,
/// so the rule can change.
fn site_wide_tags(conn: &Connection, feed: Uuid) -> rusqlite::Result<HashSet<String>> {
    let mut statement = conn.prepare_cached(
        "WITH recent AS (
             SELECT DISTINCT article_id, sort_date FROM item JOIN article ON article.id = article_id
             WHERE feed_id = ?1
             ORDER BY sort_date DESC, article_id DESC
             LIMIT ?2
         )
         SELECT key FROM article_tag JOIN recent USING (article_id)
         WHERE source = ?4
         GROUP BY key
         HAVING (SELECT count(*) FROM recent) >= ?3
             AND count(DISTINCT article_id) * 2 > (SELECT count(*) FROM recent)",
    )?;
    let keys = statement.query_map(
        params![Id(feed), RECENT_ITEMS, MIN_ITEMS, ContentSource::Feed],
        |row| row.get(0),
    )?;
    // A damaged key must not hide the feed's other articles.
    Ok(collect_readable(keys)?.0.into_iter().collect())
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

impl ToSql for ContentSource {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            ContentSource::Feed => "feed",
            ContentSource::Page => "page",
        };
        name.to_sql(to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_block_format_changes_every_fingerprint() {
        let item = NewItem {
            feed_id: Uuid::nil(),
            item_key: String::new(),
            link: None,
            metadata: Metadata::default(),
            tags: vec![],
            blocks: vec![],
            text: String::new(),
        };
        let of = |format| fingerprint(format, &item, None).unwrap();
        assert_ne!(of(1), of(2));
    }
}
