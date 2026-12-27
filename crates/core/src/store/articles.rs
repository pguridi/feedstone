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

use super::{Id, Link, Store, StoreError, Time};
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

#[derive(Clone, Debug, PartialEq)]
pub struct Article {
    pub id: Uuid,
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
    /// link. Other feeds are never matched, so none can replace another's article.
    pub fn save_item(&self, item: NewItem) -> Result<Saved, StoreError> {
        let blocks = serde_json::to_string(&item.blocks)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        let normalized_link = item.link.as_ref().map(normalize_link);

        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Two queries, because with `OR` SQLite reads every item of the feed.
        let by_key = find_item(
            &tx,
            "SELECT article_id, first_seen, normalized_link
             FROM item JOIN article ON id = article_id
             WHERE feed_id = ?1 AND item_key = ?2",
            params![Id(item.feed_id), item.item_key],
        )?;
        let item_is_saved = by_key
            .as_ref()
            .is_some_and(|known| known.normalized_link == normalized_link);
        let known = match by_key {
            Some(known) => Some(known),
            None => find_item(
                &tx,
                "SELECT article_id, first_seen, normalized_link
                 FROM item JOIN article ON id = article_id
                 WHERE feed_id = ?1 AND normalized_link = ?2
                 LIMIT 1",
                params![Id(item.feed_id), normalized_link],
            )?,
        };

        let saved = match &known {
            None => Saved::Created(Uuid::now_v7()),
            Some(known) => {
                let id = known.article;
                let same = known.normalized_link == normalized_link
                    && content_is(&tx, id, &blocks, &item.text)?
                    && metadata(&tx, id)?.as_ref() == Some(&item.metadata)
                    && all_tags(&tx, id)? == item.tags;
                if same {
                    Saved::Unchanged(id)
                } else {
                    Saved::Updated(id)
                }
            }
        };
        let (Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id)) = saved;

        if !matches!(saved, Saved::Unchanged(_)) {
            let first_seen = known.map_or_else(Timestamp::now, |known| known.first_seen);
            save_article(&tx, id, first_seen, &item, &blocks)?;
        }
        if !item_is_saved {
            tx.prepare_cached(
                "INSERT INTO item (feed_id, item_key, article_id, link, normalized_link)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (feed_id, item_key) DO UPDATE SET
                     link = excluded.link,
                     normalized_link = excluded.normalized_link",
            )?
            .execute(params![
                Id(item.feed_id),
                item.item_key,
                Id(id),
                item.link.map(Link),
                normalized_link
            ])?;
        }
        tx.commit()?;
        Ok(saved)
    }

    pub fn article(&self, id: Uuid) -> Result<Option<Article>, StoreError> {
        let conn = self.conn();
        let Some(metadata) = metadata(&conn, id)? else {
            return Ok(None);
        };
        let blocks = conn.query_row(
            "SELECT blocks FROM article_content WHERE article_id = ?1",
            [Id(id)],
            |row| row.get(0),
        );
        let Json(blocks) = blocks?;
        Ok(Some(Article {
            id,
            metadata,
            tags: shown_tags(&conn, id, &mut HashMap::new())?,
            blocks,
        }))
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
        self.conn().execute(
            "INSERT INTO item_state (id, article_id, read_at, updated_at, device_id)
             VALUES (?1, ?2, ?3, ?3, (SELECT id FROM device))
             ON CONFLICT (article_id) DO UPDATE SET
                 read_at = excluded.read_at,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL",
            params![Id(Uuid::now_v7()), Id(id), Time(Timestamp::now())],
        )?;
        Ok(())
    }
}

/// What is stored about an item that was saved before.
struct KnownItem {
    article: Uuid,
    first_seen: Timestamp,
    normalized_link: Option<String>,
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
                first_seen: row.get::<_, Time>(1)?.0,
                normalized_link: row.get(2)?,
            })
        })
        .optional()
}

/// Writes everything about an article, over what was there.
fn save_article(
    tx: &Transaction,
    id: Uuid,
    first_seen: Timestamp,
    item: &NewItem,
    blocks: &str,
) -> rusqlite::Result<()> {
    let m = &item.metadata;
    tx.prepare_cached(
        "INSERT INTO article (
             id, first_seen, sort_date, title, title_origin, authors_origin,
             published, published_exact, published_origin, updated, updated_exact, updated_origin,
             description, description_origin, image, image_origin, language, language_origin,
             site_name, site_name_origin, section, section_origin, kind, kind_origin,
             canonical, canonical_origin, word_count
         ) VALUES (
             :id, :first_seen, :sort_date, :title, :title_origin, :authors_origin,
             :published, :published_exact, :published_origin,
             :updated, :updated_exact, :updated_origin,
             :description, :description_origin, :image, :image_origin, :language, :language_origin,
             :site_name, :site_name_origin, :section, :section_origin, :kind, :kind_origin,
             :canonical, :canonical_origin, :word_count
         ) ON CONFLICT (id) DO UPDATE SET
             sort_date = excluded.sort_date,
             title = excluded.title,
             title_origin = excluded.title_origin,
             authors_origin = excluded.authors_origin,
             published = excluded.published,
             published_exact = excluded.published_exact,
             published_origin = excluded.published_origin,
             updated = excluded.updated,
             updated_exact = excluded.updated_exact,
             updated_origin = excluded.updated_origin,
             description = excluded.description,
             description_origin = excluded.description_origin,
             image = excluded.image,
             image_origin = excluded.image_origin,
             language = excluded.language,
             language_origin = excluded.language_origin,
             site_name = excluded.site_name,
             site_name_origin = excluded.site_name_origin,
             section = excluded.section,
             section_origin = excluded.section_origin,
             kind = excluded.kind,
             kind_origin = excluded.kind_origin,
             canonical = excluded.canonical,
             canonical_origin = excluded.canonical_origin,
             word_count = excluded.word_count",
    )?
    .execute(named_params! {
        ":id": Id(id),
        ":first_seen": Time(first_seen),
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
        "INSERT OR REPLACE INTO article_content (article_id, block_format, blocks, text)
         VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![Id(id), BLOCK_FORMAT, blocks, item.text])?;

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
    for (n, tag) in (0_u32..).zip(&item.tags) {
        add_tag.execute(params![Id(id), n, tag.display, tag.key])?;
    }
    Ok(())
}

/// Whether the stored content is this one, in today's block format.
fn content_is(conn: &Connection, id: Uuid, blocks: &str, text: &str) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT block_format = ?2 AND blocks = ?3 AND text = ?4
         FROM article_content WHERE article_id = ?1",
    )?
    .query_row(params![Id(id), BLOCK_FORMAT, blocks, text], |row| {
        row.get(0)
    })
}

fn metadata(conn: &Connection, id: Uuid) -> rusqlite::Result<Option<Metadata>> {
    let found = conn
        .prepare_cached("SELECT * FROM article WHERE id = ?1")?
        .query_row([Id(id)], |row| {
            let date = |value, exact, origin| {
                sourced(row, value, origin, |Time(at)| {
                    let exact = row.get(exact)?;
                    Ok(ArticleDate { at, exact })
                })
            };
            let text = |value, origin| sourced(row, value, origin, Ok::<String, _>);
            let link = |value, origin| sourced(row, value, origin, |Link(url)| Ok(url));
            let metadata = Metadata {
                title: text("title", "title_origin")?,
                authors: None,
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
            };
            Ok((metadata, row.get::<_, Option<Origin>>("authors_origin")?))
        })
        .optional()?;
    let Some((mut metadata, authors_origin)) = found else {
        return Ok(None);
    };
    if let Some(origin) = authors_origin {
        let value = conn
            .prepare_cached(
                "SELECT name FROM article_author WHERE article_id = ?1 ORDER BY position",
            )?
            .query_map([Id(id)], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        metadata.authors = Some(Sourced { value, origin });
    }
    Ok(Some(metadata))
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
