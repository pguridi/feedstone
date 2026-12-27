//! Queries for articles, their content and their read state.

use std::collections::HashSet;
use std::collections::hash_map::{Entry, HashMap};

use jiff::Timestamp;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{
    Connection, OptionalExtension, Params, Row, Transaction, TransactionBehavior, named_params,
    params,
};
use serde::de::DeserializeOwned;
use url::Url;
use uuid::Uuid;

use super::{Id, Link, Store, StoreError, Time, not_found};
use crate::blocks::{BLOCK_FORMAT, Block};
use crate::extract::metadata::{
    ArticleDate, Metadata, Origin, Sourced, sort_date, without_tracking,
};
use crate::extract::tags::PublisherTag;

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

/// Where an article's content and metadata came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentSource {
    Feed,
    /// The article's own page, which holds the full text.
    Page,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Article {
    pub id: Uuid,
    pub feed_id: Uuid,
    /// The entry's ID within its feed.
    pub item_key: String,
    pub link: Option<Url>,
    pub content_source: ContentSource,
    /// The feed's entry changed after the page was saved, so the page should be loaded again.
    pub page_outdated: bool,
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
    /// An article that holds its page keeps it. If the item changed, the page becomes outdated.
    pub fn save_item(&self, item: NewItem) -> Result<Saved, StoreError> {
        let fingerprint = fingerprint(&item)?;
        let normalized_link = item.link.as_ref().map(normalize_link);
        let title_key = value(&item.metadata.title).and_then(|title| title_key(title));

        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Two queries, because with `OR` SQLite reads every item of the feed.
        let by_key = find_item(
            &tx,
            "SELECT article_id, normalized_link, fingerprint FROM item
             WHERE feed_id = ?1 AND item_key = ?2",
            params![Id(item.feed_id), item.item_key],
        )?;
        let known = match by_key {
            Some(known) => Some(known),
            // The newest item, because older ones may hold what the feed said long ago.
            None => find_item(
                &tx,
                "SELECT article_id, normalized_link, fingerprint FROM item
                 WHERE feed_id = ?1 AND normalized_link = ?2 AND title_key = ?3
                 ORDER BY rowid DESC
                 LIMIT 1",
                params![Id(item.feed_id), normalized_link, title_key],
            )?,
        };

        let saved = match known {
            None => Saved::Created(Uuid::now_v7()),
            Some(known)
                if known.fingerprint == fingerprint && known.normalized_link == normalized_link =>
            {
                Saved::Unchanged(known.article)
            }
            Some(known) => Saved::Updated(known.article),
        };
        let (Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id)) = saved;

        let keeps_content = match saved {
            Saved::Created(_) => false,
            Saved::Updated(_) => mark_page_outdated(&tx, id)?,
            Saved::Unchanged(_) => true,
        };
        if !keeps_content {
            let content = Content {
                source: ContentSource::Feed,
                metadata: &item.metadata,
                tags: &item.tags,
                blocks: &item.blocks,
                text: &item.text,
            };
            save_content(&tx, id, &content)?;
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
             WHERE fingerprint <> excluded.fingerprint
                 OR normalized_link IS NOT excluded.normalized_link",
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

    /// Replaces an article's content, metadata and tags with those of its page. Later changes in
    /// the feed keep them.
    pub fn save_page(
        &self,
        article: Uuid,
        metadata: Metadata,
        tags: Vec<PublisherTag>,
        blocks: Vec<Block>,
        text: String,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if first_seen(&tx, article)?.is_none() {
            return Err(StoreError::NotFound);
        }
        let content = Content {
            source: ContentSource::Page,
            metadata: &metadata,
            tags: &tags,
            blocks: &blocks,
            text: &text,
        };
        save_content(&tx, article, &content)?;
        tx.commit()?;
        Ok(())
    }

    pub fn article(&self, id: Uuid) -> Result<Option<Article>, StoreError> {
        let conn = self.conn();
        let Some(metadata) = metadata(&conn, id)? else {
            return Ok(None);
        };
        let tags = shown_tags(&conn, id, &mut HashMap::new())?;
        // The newest item has the ID that the feed uses now.
        let article = conn.query_row(
            "SELECT feed_id, item_key, link, source, page_outdated, blocks
             FROM article_content JOIN item USING (article_id)
             WHERE article_id = ?1
             ORDER BY item.rowid DESC
             LIMIT 1",
            [Id(id)],
            |row| {
                Ok(Article {
                    id,
                    feed_id: row.get::<_, Id>(0)?.0,
                    item_key: row.get(1)?,
                    link: row.get::<_, Option<Link>>(2)?.map(|link| link.0),
                    content_source: row.get(3)?,
                    page_outdated: row.get(4)?,
                    metadata,
                    tags,
                    blocks: row.get::<_, Json<_>>(5)?.0,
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
fn fingerprint(item: &NewItem) -> rusqlite::Result<i64> {
    let entry = (BLOCK_FORMAT, &item.metadata, &item.tags, &item.blocks);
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
    normalized_link: Option<String>,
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
                normalized_link: row.get(1)?,
                fingerprint: row.get(2)?,
            })
        })
        .optional()
}

/// Marks the article's page as outdated. Returns false when the article does not hold its page.
fn mark_page_outdated(tx: &Transaction, id: Uuid) -> rusqlite::Result<bool> {
    let changed = tx
        .prepare_cached(
            "UPDATE article_content SET page_outdated = 1 WHERE article_id = ?1 AND source = ?2",
        )?
        .execute(params![Id(id), ContentSource::Page])?;
    Ok(changed > 0)
}

fn first_seen(conn: &Connection, id: Uuid) -> rusqlite::Result<Option<Timestamp>> {
    conn.prepare_cached("SELECT first_seen FROM article WHERE id = ?1")?
        .query_row([Id(id)], |row| row.get(0))
        .optional()
        .map(|found| found.map(|Time(at)| at))
}

/// Everything about an article that its feed or its page can say.
struct Content<'a> {
    source: ContentSource,
    metadata: &'a Metadata,
    tags: &'a [PublisherTag],
    blocks: &'a [Block],
    text: &'a str,
}

/// Writes an article over what was there, or a new one.
fn save_content(tx: &Transaction, id: Uuid, content: &Content) -> rusqlite::Result<()> {
    let m = content.metadata;
    let blocks = serde_json::to_string(content.blocks).map_err(to_sql_error)?;
    let first_seen = first_seen(tx, id)?.unwrap_or_else(Timestamp::now);
    tx.prepare_cached(
        "INSERT INTO article (id, first_seen, sort_date, word_count) VALUES (?1, ?2, ?2, 0)
         ON CONFLICT (id) DO NOTHING",
    )?
    .execute(params![Id(id), Time(first_seen)])?;
    tx.prepare_cached(
        "UPDATE article SET
             sort_date = :sort_date,
             title = :title,
             title_origin = :title_origin,
             authors_origin = :authors_origin,
             published = :published,
             published_exact = :published_exact,
             published_origin = :published_origin,
             updated = :updated,
             updated_exact = :updated_exact,
             updated_origin = :updated_origin,
             description = :description,
             description_origin = :description_origin,
             image = :image,
             image_origin = :image_origin,
             language = :language,
             language_origin = :language_origin,
             site_name = :site_name,
             site_name_origin = :site_name_origin,
             section = :section,
             section_origin = :section_origin,
             kind = :kind,
             kind_origin = :kind_origin,
             canonical = :canonical,
             canonical_origin = :canonical_origin,
             word_count = :word_count
         WHERE id = :id",
    )?
    .execute(named_params! {
        ":id": Id(id),
        ":sort_date": Time(sort_date(m, first_seen)),
        ":title": value(&m.title),
        ":title_origin": origin(&m.title),
        ":authors_origin": origin(&m.authors),
        ":published": value(&m.published).map(|date| Time(date.at)),
        ":published_exact": value(&m.published).map(|date| date.exact),
        ":published_origin": origin(&m.published),
        ":updated": value(&m.updated).map(|date| Time(date.at)),
        ":updated_exact": value(&m.updated).map(|date| date.exact),
        ":updated_origin": origin(&m.updated),
        ":description": value(&m.description),
        ":description_origin": origin(&m.description),
        ":image": value(&m.image).map(Url::as_str),
        ":image_origin": origin(&m.image),
        ":language": value(&m.language),
        ":language_origin": origin(&m.language),
        ":site_name": value(&m.site_name),
        ":site_name_origin": origin(&m.site_name),
        ":section": value(&m.section),
        ":section_origin": origin(&m.section),
        ":kind": value(&m.kind),
        ":kind_origin": origin(&m.kind),
        ":canonical": value(&m.canonical).map(Url::as_str),
        ":canonical_origin": origin(&m.canonical),
        ":word_count": m.word_count,
    })?;

    tx.prepare_cached(
        "INSERT OR REPLACE INTO article_content (article_id, source, block_format, blocks, text)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute(params![
        Id(id),
        content.source,
        BLOCK_FORMAT,
        blocks,
        content.text
    ])?;

    tx.prepare_cached("DELETE FROM article_author WHERE article_id = ?1")?
        .execute([Id(id)])?;
    let mut add_author = tx.prepare_cached(
        "INSERT INTO article_author (article_id, position, name) VALUES (?1, ?2, ?3)",
    )?;
    for (n, name) in (0_u32..).zip(value(&m.authors).into_iter().flatten()) {
        add_author.execute(params![Id(id), n, name])?;
    }

    tx.prepare_cached("DELETE FROM article_tag WHERE article_id = ?1")?
        .execute([Id(id)])?;
    let mut add_tag = tx.prepare_cached(
        "INSERT INTO article_tag (article_id, position, display, key) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (n, tag) in (0_u32..).zip(content.tags) {
        add_tag.execute(params![Id(id), n, tag.display, tag.key])?;
    }
    Ok(())
}

fn metadata(conn: &Connection, id: Uuid) -> rusqlite::Result<Option<Metadata>> {
    conn.prepare_cached("SELECT * FROM article WHERE id = ?1")?
        .query_row([Id(id)], |row| {
            let date = |value, exact, origin| {
                sourced(row, value, origin, |Time(at)| {
                    let exact = row.get(exact)?;
                    Ok(ArticleDate { at, exact })
                })
            };
            let text = |value, origin| sourced(row, value, origin, Ok::<String, _>);
            let link = |value, origin| sourced(row, value, origin, |Link(url)| Ok(url));
            let authors = row
                .get::<_, Option<Origin>>("authors_origin")?
                .map(|origin| {
                    let value = authors(conn, id)?;
                    Ok::<_, rusqlite::Error>(Sourced { value, origin })
                });
            Ok(Metadata {
                title: text("title", "title_origin")?,
                authors: authors.transpose()?,
                published: date("published", "published_exact", "published_origin")?,
                updated: date("updated", "updated_exact", "updated_origin")?,
                description: text("description", "description_origin")?,
                image: link("image", "image_origin")?,
                language: text("language", "language_origin")?,
                site_name: text("site_name", "site_name_origin")?,
                section: text("section", "section_origin")?,
                kind: text("kind", "kind_origin")?,
                canonical: link("canonical", "canonical_origin")?,
                word_count: row.get("word_count")?,
            })
        })
        .optional()
}

fn authors(conn: &Connection, id: Uuid) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached("SELECT name FROM article_author WHERE article_id = ?1 ORDER BY position")?
        .query_map([Id(id)], |row| row.get(0))?
        .collect()
}

/// Reads one field of the metadata from the columns of its value and its origin.
fn sourced<S: FromSql, T>(
    row: &Row,
    value: &str,
    origin: &str,
    convert: impl Fn(S) -> rusqlite::Result<T>,
) -> rusqlite::Result<Option<Sourced<T>>> {
    let Some(origin) = row.get(origin)? else {
        return Ok(None);
    };
    let value = convert(row.get(value)?)?;
    Ok(Some(Sourced { value, origin }))
}

fn value<T>(field: &Option<Sourced<T>>) -> Option<&T> {
    field.as_ref().map(|field| &field.value)
}

fn origin<T>(field: &Option<Sourced<T>>) -> Option<Origin> {
    field.as_ref().map(|field| field.origin)
}

fn all_tags(conn: &Connection, id: Uuid) -> rusqlite::Result<Vec<PublisherTag>> {
    conn.prepare_cached(
        "SELECT display, key FROM article_tag WHERE article_id = ?1 ORDER BY position",
    )?
    .query_map([Id(id)], |row| {
        Ok(PublisherTag {
            display: row.get(0)?,
            key: row.get(1)?,
        })
    })?
    .collect()
}

/// The article's tags that are not site-wide in any of its feeds. `known` keeps the site-wide tags
/// of each feed between calls.
fn shown_tags(
    conn: &Connection,
    id: Uuid,
    known: &mut HashMap<Uuid, HashSet<String>>,
) -> rusqlite::Result<Vec<PublisherTag>> {
    let mut tags = all_tags(conn, id)?;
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
    Ok(tags)
}

/// The keys of the feed's site-wide tags. Worked out when reading, so the rule can change.
fn site_wide_tags(conn: &Connection, feed: Uuid) -> rusqlite::Result<HashSet<String>> {
    conn.prepare_cached(
        "WITH recent AS (
             SELECT DISTINCT id, sort_date FROM item JOIN article ON id = article_id
             WHERE feed_id = ?1
             ORDER BY sort_date DESC, id DESC
             LIMIT ?2
         )
         SELECT key FROM article_tag JOIN recent ON id = article_id
         GROUP BY key
         HAVING (SELECT count(*) FROM recent) >= ?3
             AND count(DISTINCT article_id) * 2 > (SELECT count(*) FROM recent)",
    )?
    .query_map(params![Id(feed), RECENT_ITEMS, MIN_ITEMS], |row| row.get(0))?
    .collect()
}

/// A value stored as JSON.
struct Json<T>(T);

impl<T: DeserializeOwned> FromSql for Json<T> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?)
            .map(Json)
            .map_err(FromSqlError::other)
    }
}

impl ToSql for Origin {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            Origin::JsonLd => "json_ld",
            Origin::Meta => "meta",
            Origin::Feed => "feed",
            Origin::Markup => "markup",
            Origin::Detected => "detected",
        };
        name.to_sql(to)
    }
}

impl FromSql for Origin {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Ok(match value.as_str()? {
            "json_ld" => Origin::JsonLd,
            "meta" => Origin::Meta,
            "feed" => Origin::Feed,
            "markup" => Origin::Markup,
            "detected" => Origin::Detected,
            _ => return Err(FromSqlError::InvalidType),
        })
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
