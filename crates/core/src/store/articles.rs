//! Queries for articles, their content and their read state.

use std::collections::HashSet;
use std::collections::hash_map::{Entry, HashMap};

use jiff::Timestamp;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Params, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;
use uuid::Uuid;

use super::{Id, Link, Store, StoreError, Time, not_found};
use crate::blocks::{BLOCK_FORMAT, Block};
use crate::extract::choose::{Extracted, more_complete};
use crate::extract::metadata::{
    Metadata, Sourced, count_words, merge, sort_date, without_tracking,
};
use crate::extract::tags::{PublisherTag, clean_tags};

/// A tag is site-wide when more than half of a feed's latest items have it.
const RECENT_ITEMS: u32 = 50;
/// With fewer items than this, no tag is site-wide.
const MIN_ITEMS: u32 = 10;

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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeedVersion(i64);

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
    /// Saves an item. The article is found by the item's ID or, when a feed changed that, by its
    /// link and title together, because all entries of a podcast may link to one page. Other feeds
    /// are never matched, so none can replace another's article.
    ///
    /// Only what the feed says is replaced. When it changed, the article's page becomes outdated.
    pub fn save_item(&self, item: NewItem) -> Result<Saved, StoreError> {
        let normalized_link = item.link.as_ref().map(normalize_link);
        let fingerprint = fingerprint(&item, normalized_link.as_deref())?;
        let title_key = value(&item.metadata.title).and_then(|title| title_key(title));

        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Two queries, because with `OR` SQLite reads every item of the feed.
        let by_key = find_item(
            &tx,
            "SELECT article_id, fingerprint FROM item
             WHERE feed_id = ?1 AND item_key = ?2",
            params![Id(item.feed_id), item.item_key],
        )?;
        let known = match by_key {
            Some(known) => Some(known),
            // The newest item, because older ones may hold what the feed said long ago.
            None => find_item(
                &tx,
                "SELECT article_id, fingerprint FROM item
                 WHERE feed_id = ?1 AND normalized_link = ?2 AND title_key = ?3
                 ORDER BY id DESC
                 LIMIT 1",
                params![Id(item.feed_id), normalized_link, title_key],
            )?,
        };

        let saved = match known {
            None => Saved::Created(Uuid::now_v7()),
            Some(known) if known.fingerprint == fingerprint => Saved::Unchanged(known.article),
            Some(known) => Saved::Updated(known.article),
        };
        let (Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id)) = saved;

        if let Saved::Created(_) = saved {
            tx.prepare_cached(
                "INSERT INTO article (id, first_seen, sort_date) VALUES (?1, ?2, ?2)",
            )?
            .execute(params![Id(id), Time(Timestamp::now())])?;
        }
        if !matches!(saved, Saved::Unchanged(_)) {
            let version = Version {
                feed_version: FeedVersion(fingerprint),
                metadata: item.metadata,
                tags: item.tags,
                content: Extracted {
                    blocks: item.blocks,
                    text: item.text,
                },
            };
            save_version(&tx, id, ContentSource::Feed, &version)?;
        }
        tx.prepare_cached(
            "INSERT INTO item (
                 feed_id, item_key, article_id, link, normalized_link, title_key, fingerprint
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (feed_id, item_key) DO UPDATE SET
                 link = excluded.link,
                 normalized_link = excluded.normalized_link,
                 title_key = excluded.title_key,
                 fingerprint = excluded.fingerprint
             WHERE fingerprint <> excluded.fingerprint",
        )?
        .execute(params![
            Id(item.feed_id),
            item.item_key,
            Id(id),
            item.link.as_ref().map(Url::as_str),
            normalized_link,
            title_key,
            fingerprint
        ])
        .map_err(not_found)?;
        tx.commit()?;
        Ok(saved)
    }

    /// Saves what an article's page says, as it is: the feed's version is kept beside it.
    /// `loaded_for` is from the `Article` that the page was loaded for. If the feed changed since,
    /// the page is outdated from the start.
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
        let version = Version {
            feed_version: loaded_for,
            metadata,
            tags,
            content: Extracted { blocks, text },
        };
        save_version(&tx, article, ContentSource::Page, &version)?;
        tx.commit()?;
        Ok(())
    }

    /// An article, combined from what its feed and its page say.
    pub fn article(&self, id: Uuid) -> Result<Option<Article>, StoreError> {
        let conn = self.conn();
        let Some(feed) = version(&conn, id, ContentSource::Feed)? else {
            return Ok(None);
        };
        let page = version(&conn, id, ContentSource::Page)?;
        let tags = shown_tags(&conn, id, &mut HashMap::new())?;
        let feed_version = feed.feed_version;
        let content_source = match page {
            Some(_) => ContentSource::Page,
            None => ContentSource::Feed,
        };
        let page_outdated = page
            .as_ref()
            .is_some_and(|page| page.feed_version != feed_version);
        let (metadata, content) = match page {
            None => (feed.metadata, feed.content),
            Some(page) => {
                let mut metadata = merge(page.metadata, feed.metadata);
                let content = more_complete(page.content, feed.content);
                metadata.word_count = count_words(&content.text);
                (metadata, content)
            }
        };
        // The newest item has the ID that the feed uses now.
        let article = conn.query_row(
            "SELECT feed_id, item_key, link FROM item
             WHERE article_id = ?1
             ORDER BY id DESC
             LIMIT 1",
            [Id(id)],
            |row| {
                Ok(Article {
                    id,
                    feed_id: row.get::<_, Id>(0)?.0,
                    item_key: row.get(1)?,
                    link: row.get::<_, Option<Link>>(2)?.map(|link| link.0),
                    content_source,
                    page_outdated,
                    feed_version,
                    metadata,
                    tags,
                    blocks: content.blocks,
                })
            },
        )?;
        Ok(Some(article))
    }

    /// The newest articles, by `sort_date`.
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
        let mut latest: Vec<ArticleSummary> = rows.collect::<Result<_, _>>()?;
        let mut site_wide = HashMap::new();
        for summary in &mut latest {
            summary.tags = shown_tags(&conn, summary.id, &mut site_wide)?;
        }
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
fn fingerprint(item: &NewItem, normalized_link: Option<&str>) -> rusqlite::Result<i64> {
    let entry = (
        BLOCK_FORMAT,
        normalized_link,
        &item.metadata,
        &item.tags,
        &item.blocks,
    );
    let json = serde_json::to_vec(&entry).map_err(to_sql_error)?;
    Ok(fnv1a(&json).cast_signed())
}

/// The FNV-1a hash. It is stored, so it may never change, and Rust's own hasher may. It does not
/// resist forgery: a feed could only hide its own edits.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn to_sql_error(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(error.into())
}

/// What is stored about an item that was saved before.
struct KnownItem {
    article: Uuid,
    fingerprint: i64,
}

fn find_item(
    conn: &Connection,
    sql: &str,
    params: impl Params,
) -> rusqlite::Result<Option<KnownItem>> {
    conn.prepare_cached(sql)?
        .query_row(params, |row| {
            Ok(KnownItem {
                article: row.get::<_, Id>(0)?.0,
                fingerprint: row.get(1)?,
            })
        })
        .optional()
}

/// What a feed or a page says about an article, as it was given.
struct Version {
    feed_version: FeedVersion,
    metadata: Metadata,
    tags: Vec<PublisherTag>,
    content: Extracted,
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
        version.feed_version.0,
        Json(&version.metadata),
        BLOCK_FORMAT,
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

/// Works out again what the lists show of an article.
fn update_lists(tx: &Transaction, id: Uuid) -> Result<(), StoreError> {
    let feed = metadata(tx, id, ContentSource::Feed)?.unwrap_or_default();
    let shown = match metadata(tx, id, ContentSource::Page)? {
        Some(page) => merge(page, feed),
        None => feed,
    };
    let Time(first_seen) = tx
        .prepare_cached("SELECT first_seen FROM article WHERE id = ?1")?
        .query_row([Id(id)], |row| row.get(0))?;
    tx.prepare_cached(
        "UPDATE article SET sort_date = ?2, title = ?3, site_name = ?4 WHERE id = ?1",
    )?
    .execute(params![
        Id(id),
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

fn version(
    conn: &Connection,
    id: Uuid,
    source: ContentSource,
) -> rusqlite::Result<Option<Version>> {
    let tags = tags(conn, id, source)?;
    conn.prepare_cached(
        "SELECT feed_version, metadata, blocks, text FROM article_content
         WHERE article_id = ?1 AND source = ?2",
    )?
    .query_row(params![Id(id), source], |row| {
        let (Json(metadata), Json(blocks)) = (row.get(1)?, row.get(2)?);
        Ok(Version {
            feed_version: FeedVersion(row.get(0)?),
            metadata,
            tags,
            content: Extracted {
                blocks,
                text: row.get(3)?,
            },
        })
    })
    .optional()
}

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
        .optional()?;
    Ok(found.map(|Json(metadata)| metadata))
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

/// The tags of the feed and the page, without those that are site-wide in any of the article's
/// feeds. `known` keeps the site-wide tags of each feed between calls.
fn shown_tags(
    conn: &Connection,
    id: Uuid,
    known: &mut HashMap<Uuid, HashSet<String>>,
) -> rusqlite::Result<Vec<PublisherTag>> {
    let mut both = tags(conn, id, ContentSource::Feed)?;
    both.extend(tags(conn, id, ContentSource::Page)?);
    if both.is_empty() {
        return Ok(both);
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
        both.retain(|tag| !site_wide.contains(&tag.key));
    }
    Ok(clean_tags(both.into_iter().map(|tag| tag.display)))
}

/// The keys of the feed's site-wide tags. Only what the feed says counts. Worked out when reading, so the rule can change.
fn site_wide_tags(conn: &Connection, feed: Uuid) -> rusqlite::Result<HashSet<String>> {
    conn.prepare_cached(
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
    )?
    .query_map(
        params![Id(feed), RECENT_ITEMS, MIN_ITEMS, ContentSource::Feed],
        |row| row.get(0),
    )?
    .collect()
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

impl FromSql for ContentSource {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "feed" => Ok(ContentSource::Feed),
            "page" => Ok(ContentSource::Page),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fnv1a;

    #[test]
    fn stored_fingerprints_stay_valid() {
        // Published test values for 64-bit FNV-1a.
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
