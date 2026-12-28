//! Icons of feeds and thumbnails of articles: whose they are, what is to be asked for, and the limits of a
//! day. The small copies themselves are files: see `crate::pictures`.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "the worker that uses it comes next")
)]

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use super::articles::ContentSource;
use super::feeds::{FeedError, allowed_hosts, is_at_home, shown_site};
use super::stopped::{MONTH, has_new_owner};
use super::{
    Id, Json, Link, Store, StoreError, Time, collect_readable, merge, not_found, or_missing,
    readable, settings, versions,
};
use crate::blocks::{Block, first_images};
use crate::extract::metadata::{Sourced, is_home, is_shared_host, page_key, without_login};
use crate::fetch::is_web;
use crate::pictures::FileKey;
use crate::sources::{Sources, allows_only_feeds};

/// How many of the newest articles of a feed get a thumbnail, and keep it.
const NEWEST: u32 = 20;
/// The most pictures in the text of a feed that are tried.
const IN_TEXT: usize = 2;
/// An address is a logo when at least so many of the newest articles share it, and more than a quarter.
const LOGO: usize = 3;
/// So many pages in a row without a picture of their own end the asking for `MONTH`.
const USELESS: usize = 5;

const DAY: SignedDuration = SignedDuration::from_hours(24);
/// The waits after an icon that was not found, and then the last one again.
const ICON_WAITS: [SignedDuration; 3] = [DAY, SignedDuration::from_hours(7 * 24), MONTH];
/// How often a stopped feed that never had an icon is asked.
const STOPPED_TRIES: u32 = 4;
/// How often a thumbnail is tried when the network fails.
const TRIES: u32 = 3;

// The limits of 24 hours. Without them, a feed could make us ask somebody else without end.
const FEED_REQUESTS: i64 = 60;
const FEED_BYTES: i64 = 20_000_000;
const ALL_BYTES: i64 = 200_000_000;
const HOST_REQUESTS: i64 = 1_000;

/// An icon to look for. The addresses may hold tokens, so none of these types has `Debug`.
#[derive(Clone)]
pub(crate) struct IconJob {
    pub feed: Uuid,
    /// The site that the feed names, or the home page of its host.
    pub site: Url,
    /// The picture that the feed names.
    pub offered: Option<Url>,
    /// Whether that one comes before those of the site, which many people share.
    pub offered_first: bool,
    /// Whether no page may be asked, not even the home page.
    pub no_pages: bool,
}

/// A picture to look for.
#[derive(Clone)]
pub(crate) struct ThumbnailJob {
    pub article: Uuid,
    pub feed: Uuid,
    pub source: ContentSource,
    pub version: i64,
    pub from: From,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum From {
    /// At most three, the best first, without logos.
    Pictures(Vec<Url>),
    /// A page whose head may name one.
    Page(Url),
}

impl From {
    fn hash(&self) -> [u8; 32] {
        match self {
            From::Pictures(addresses) => {
                let addresses: Vec<_> = addresses.iter().map(Url::as_str).collect();
                hash_of(&addresses.join("\n"))
            }
            From::Page(address) => hash_of(address.as_str()),
        }
    }
}

/// What came of a job.
pub(crate) enum Outcome {
    Made {
        address: Url,
        file: FileKey,
    },
    /// Whoever answered has none that can be used.
    Nothing,
    /// A network error, a timeout, 429 or 5xx.
    Failed,
}

impl Store {
    /// Stores the picture that a feed names, after it was read. A feed that names its first one is asked again
    /// when it has no icon, or when that of its site is not its own.
    pub(crate) fn set_offered_picture(
        &self,
        feed: Uuid,
        offered: Option<&Url>,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before: Option<(Option<Link>, bool)> = tx
            .prepare_cached("SELECT offered, file IS NOT NULL FROM feed_icon WHERE feed_id = ?1")?
            .query_row([Id(feed)], |row| Ok((or_missing(row, 0)?, row.get(1)?)))
            .optional()?;
        let had = before
            .as_ref()
            .map(|(offered, _)| offered.as_ref().map(|Link(url)| url));
        // It is told after each fetch, and nearly never changes.
        if had == Some(offered) {
            return Ok(());
        }
        let is_first = had.flatten().is_none() && offered.is_some();
        let has_file = before.as_ref().is_some_and(|(_, has_file)| *has_file);
        let is_due = is_first && (!has_file || is_offered_first(&tx, feed)?);
        tx.prepare_cached(
            "INSERT INTO feed_icon (feed_id, offered) VALUES (?1, ?2)
             ON CONFLICT (feed_id) DO UPDATE SET
                 offered = excluded.offered, next_at = iif(?3, NULL, next_at)",
        )?
        .execute(params![Id(feed), offered.map(Url::as_str), is_due])
        .map_err(not_found)?;
        tx.commit()?;
        Ok(())
    }

    /// The followed feeds whose icon is to be looked for, those without one first. Also feeds without a row in
    /// `feed_icon`, and those that stopped and never had an icon, for four tries. Feeds at home keep the letter.
    pub(crate) fn icon_jobs(&self, now: Timestamp) -> Result<Vec<IconJob>, StoreError> {
        let conn = self.conn();
        let allowed = allowed_hosts(&conn)?;
        // A time that is further away than any wait is from a clock that was ahead. Somebody else may have the
        // address of a stopped feed that answers with nothing known, so that one waits for the user.
        let mut due = conn.prepare_cached(
            "SELECT feed.id FROM feed
             JOIN subscription ON subscription.feed_id = feed.id
             LEFT JOIN feed_icon ON feed_icon.feed_id = feed.id
             LEFT JOIN fetch_state ON fetch_state.feed_id = feed.id
             WHERE deleted_at IS NULL
                 AND (feed_icon.next_at IS NULL OR feed_icon.next_at <= ?1 OR feed_icon.next_at > ?2)
                 AND (stopped_at IS NULL OR (
                     file IS NULL AND ifnull(feed_icon.failures, 0) < ?3 AND last_error IS NOT ?4
                 ))
             ORDER BY file IS NOT NULL, feed.id",
        )?;
        let due = due.query_map(
            params![
                Time(now),
                Time(now + MONTH),
                STOPPED_TRIES,
                FeedError::OtherFeed
            ],
            |row| Ok(row.get::<_, Id>(0)?.0),
        )?;
        let mut jobs = vec![];
        for feed in collect_readable(due)?.0 {
            jobs.extend(icon_job(&conn, feed, &allowed)?);
        }
        Ok(jobs)
    }

    /// Stores what came of a job. A feed keeps its icon when no other was found. Nothing changes when the feed
    /// names another site by now.
    pub(crate) fn save_icon(
        &self,
        job: &IconJob,
        outcome: &Outcome,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = icon_job(&tx, job.feed, &allowed_hosts(&tx)?)?;
        if current.is_none_or(|current| current.site != job.site) {
            return Ok(());
        }
        let (file, failures) = match outcome {
            Outcome::Made { file, .. } => (Some(file), 0),
            Outcome::Nothing | Outcome::Failed => {
                let before: Option<u32> = tx
                    .prepare_cached("SELECT failures FROM feed_icon WHERE feed_id = ?1")?
                    .query_row([Id(job.feed)], |row| or_missing(row, 0))
                    .optional()?
                    .flatten();
                (None, before.unwrap_or(0).saturating_add(1))
            }
        };
        let wait = match failures {
            0 => MONTH,
            failures => ICON_WAITS[ICON_WAITS.len().min(failures as usize) - 1],
        };
        tx.prepare_cached(
            "INSERT INTO feed_icon (feed_id, file, next_at, failures) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (feed_id) DO UPDATE SET
                 file = ifnull(excluded.file, file),
                 next_at = excluded.next_at,
                 failures = excluded.failures",
        )?
        .execute(params![Id(job.feed), file, Time(now + wait), failures])?;
        tx.commit()?;
        Ok(())
    }

    /// The pictures to look for, those of the newest articles first. Without what failed since `run_began`, so
    /// that one run asks a broken server once. Notes the articles that name none, so that their text is
    /// not read again each time.
    pub(crate) fn thumbnail_jobs(
        &self,
        run_began: Timestamp,
        now: Timestamp,
    ) -> Result<Vec<ThumbnailJob>, StoreError> {
        let mut conn = self.conn();
        if !settings::stored(&conn)?.list_pictures {
            return Ok(vec![]);
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let allowed = allowed_hosts(&tx)?;
        let is_waiting = |look: &Look| look.made_at.is_some_and(|at| run_began <= at && at <= now);
        let mut jobs = vec![];
        for feed in followed(&tx)? {
            let Some(feed) = Pages::of(&tx, feed, now)? else {
                continue;
            };
            if !is_at_home(&feed.url, &allowed) {
                jobs.append(&mut jobs_of(&tx, &feed, &allowed, now, &is_waiting)?);
            }
        }
        tx.commit()?;
        jobs.sort_by_key(|(sort_date, job)| Reverse((*sort_date, job.article)));
        Ok(jobs.into_iter().map(|(_, job)| job).collect())
    }

    /// Whether the address that answered for a page is still on the site of the feed. Asked before a head is
    /// read, or a feed could show the picture of a newspaper beside its own title.
    pub(crate) fn is_own_page(&self, article: Uuid, landed: &Url) -> Result<bool, StoreError> {
        let is_own = merge::is_from_site(&self.conn(), article, &page_key(landed))?;
        Ok(is_own && !allows_only_feeds(landed))
    }

    /// Stores what came of a job. Nothing changes when the article is another one by now, or shows something
    /// else: the next look finds out what to do.
    pub(crate) fn save_thumbnail(
        &self,
        job: &ThumbnailJob,
        outcome: &Outcome,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !is_current(&tx, job)? {
            return Ok(());
        }
        let asked = job.from.hash();
        match outcome {
            Outcome::Made { address, file } => {
                let address = hash_of(address.as_str());
                note(&tx, job, &asked, Some((&address, file)), now)?;
            }
            Outcome::Nothing => note(&tx, job, &asked, None, now)?,
            // The picture from before may stay until another one is there.
            Outcome::Failed => {
                tx.prepare_cached(
                    "INSERT INTO thumbnail (article_id, source, version, asked, failures, made_at)
                     VALUES (?1, ?2, ?3, ?4, 1, ?5)
                     ON CONFLICT (article_id, source) DO UPDATE SET
                         failures = iif(asked = excluded.asked, failures + 1, 1),
                         version = excluded.version,
                         asked = excluded.asked,
                         made_at = excluded.made_at",
                )?
                .execute(params![
                    Id(job.article),
                    job.source,
                    job.version,
                    asked,
                    Time(now)
                ])?;
            }
        }
        if job.source == ContentSource::Page && !matches!(outcome, Outcome::Failed) {
            drop_logos_of_pages(&tx, job.feed)?;
            if useless_pages(&tx, job.feed)? >= USELESS {
                tx.prepare_cached(
                    "INSERT INTO fetch_state (feed_id, failures, no_page_pictures_until)
                     VALUES (?1, 0, ?2)
                     ON CONFLICT (feed_id) DO UPDATE SET
                         no_page_pictures_until = excluded.no_page_pictures_until",
                )?
                .execute(params![Id(job.feed), Time(now + MONTH)])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Checks the limits of a day and writes the request down with the most it may load, in one transaction,
    /// because several start at a time. `None`: no room, so do not ask. An icon has no `host`: then only
    /// the limits of the feed count.
    pub(crate) fn start_request(
        &self,
        feed: Uuid,
        host: Option<&str>,
        most: u64,
        now: Timestamp,
    ) -> Result<Option<i64>, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.prepare_cached("DELETE FROM picture_request WHERE asked_at <= ?1")?
            .execute([Time(now - DAY)])?;
        // From a clock that was ahead. They count for one more day, and not until that time comes.
        tx.prepare_cached("UPDATE picture_request SET asked_at = ?1 WHERE asked_at > ?1")?
            .execute([Time(now)])?;
        let host = host.map(plain_host);
        let most = i64::try_from(most).unwrap_or(i64::MAX);
        let (asked, loaded, all, of_host): (i64, i64, i64, i64) = tx
            .prepare_cached(
                "SELECT count(*) FILTER (WHERE feed_id = ?1),
                     ifnull(sum(loaded) FILTER (WHERE feed_id = ?1), 0),
                     ifnull(sum(loaded) FILTER (WHERE named IS NOT NULL), 0),
                     count(*) FILTER (WHERE named = ?2 OR answered = ?2)
                 FROM picture_request",
            )?
            .query_row(params![Id(feed), host], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?;
        let has_room = asked < FEED_REQUESTS
            && loaded.saturating_add(most) <= FEED_BYTES
            && (host.is_none()
                || (all.saturating_add(most) <= ALL_BYTES && of_host < HOST_REQUESTS));
        let request = match has_room {
            true => {
                tx.prepare_cached(
                    "INSERT INTO picture_request (asked_at, feed_id, named, loaded)
                     VALUES (?1, ?2, ?3, ?4)",
                )?
                .execute(params![Time(now), Id(feed), host, most])?;
                Some(tx.last_insert_rowid())
            }
            false => None,
        };
        tx.commit()?;
        Ok(request)
    }

    /// Writes down who answered and how much was read, also after a failure.
    pub(crate) fn end_request(
        &self,
        request: i64,
        answered: Option<&str>,
        loaded: u64,
    ) -> Result<(), StoreError> {
        self.conn()
            .prepare_cached(
                "UPDATE picture_request SET
                     answered = iif(named IS NULL, NULL, nullif(?2, named)), loaded = ?3
                 WHERE rowid = ?1",
            )?
            .execute(params![
                request,
                answered.map(plain_host),
                i64::try_from(loaded).unwrap_or(i64::MAX)
            ])?;
        Ok(())
    }

    /// Forgets the icons of feeds that were left before a time, and the thumbnails made before it, except
    /// those of saved articles and of the newest of each followed feed. Above `most`, others go too: the oldest
    /// first, then those of the newest articles, and saved ones last. Returns the files that stay.
    pub(crate) fn expire_pictures(
        &self,
        before: Timestamp,
        most: usize,
    ) -> Result<HashSet<FileKey>, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM feed_icon WHERE feed_id IN (
                 SELECT feed_id FROM subscription WHERE deleted_at < ?1
             )",
            [Time(before)],
        )?;
        let mut kept = HashMap::new();
        for feed in followed(&tx)? {
            kept.extend(newest(&tx, feed)?.into_iter().map(|article| (article, 1)));
        }
        kept.extend(saved(&tx)?.into_iter().map(|article| (article, 2)));
        let mut made = made(&tx)?;
        let worth = |article: &Uuid| kept.get(article).copied().unwrap_or(0);
        made.sort_by_key(|(article, ..)| Reverse(worth(article)));
        let mut count = 0;
        for (article, source, made_at, has_file) in made {
            count += usize::from(has_file);
            let is_old = made_at.is_none_or(|at| at < before) && worth(&article) == 0;
            if is_old || (has_file && count > most) {
                tx.prepare_cached("DELETE FROM thumbnail WHERE article_id = ?1 AND source = ?2")?
                    .execute(params![Id(article), source])?;
            }
        }
        let left = files(&tx)?;
        tx.commit()?;
        Ok(left)
    }
}

/// All saved articles, with the others of their stories.
fn saved(conn: &Connection) -> rusqlite::Result<Vec<Uuid>> {
    let mut saved = conn.prepare(
        "SELECT article_id FROM item_state WHERE saved_at IS NOT NULL AND deleted_at IS NULL
         UNION ALL
         SELECT article.id FROM item_state JOIN article ON lead_id = article_id
         WHERE saved_at IS NOT NULL AND deleted_at IS NULL",
    )?;
    let saved = saved.query_map([], |row| Ok(row.get::<_, Id>(0)?.0))?;
    Ok(collect_readable(saved)?.0)
}

/// Each thumbnail, the newest first: its article and source, when it was made and whether it has a file.
type Made = (Uuid, ContentSource, Option<Timestamp>, bool);

fn made(conn: &Connection) -> rusqlite::Result<Vec<Made>> {
    let mut made = conn.prepare(
        "SELECT article_id, source, made_at, file IS NOT NULL FROM thumbnail ORDER BY made_at DESC",
    )?;
    let made = made.query_map([], |row| {
        let made_at = or_missing(row, 2)?.map(|Time(at)| at);
        Ok((row.get::<_, Id>(0)?.0, row.get(1)?, made_at, row.get(3)?))
    })?;
    Ok(collect_readable(made)?.0)
}

/// The files that some row uses.
fn files(conn: &Connection) -> rusqlite::Result<HashSet<FileKey>> {
    let mut files = conn.prepare(
        "SELECT file FROM feed_icon WHERE file IS NOT NULL
         UNION SELECT file FROM thumbnail WHERE file IS NOT NULL",
    )?;
    let files = files.query_map([], |row| row.get(0))?;
    Ok(collect_readable(files)?.0.into_iter().collect())
}

/// The icon that may stand beside the words of an article's feed, as in the view `article_card`.
pub(super) fn icon_beside(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<FileKey>> {
    let icon = conn
        .prepare_cached(
            "SELECT file FROM entry_icon WHERE article_id = ?1 ORDER BY item_id DESC LIMIT 1",
        )?
        .query_row([Id(article)], |row| or_missing(row, 0))
        .optional()?;
    Ok(icon.flatten())
}

/// Forgets the icon of a feed whose address may have another owner by now, and the picture that the old one
/// named.
pub(super) fn forget_icon(conn: &Connection, feed: Uuid) -> rusqlite::Result<usize> {
    conn.prepare_cached("DELETE FROM feed_icon WHERE feed_id = ?1")?
        .execute([Id(feed)])
}

/// Looks for the icon again after a feed named another site.
pub(super) fn site_changed(conn: &Connection, feed: Uuid) -> rusqlite::Result<usize> {
    conn.prepare_cached(
        "UPDATE feed_icon SET file = NULL, next_at = NULL, failures = 0 WHERE feed_id = ?1",
    )?
    .execute([Id(feed)])
}

/// Forgets the picture of an article whose words come from another site or owner now. That of a page that is
/// still stored is not of the feed, so it stays.
pub(super) fn words_moved(tx: &Transaction, article: Uuid) -> rusqlite::Result<usize> {
    tx.prepare_cached(
        "DELETE FROM thumbnail WHERE article_id = ?1 AND (source = 'feed' OR NOT EXISTS (
             SELECT 1 FROM article_content WHERE article_id = ?1 AND source = 'page'
         ))",
    )?
    .execute([Id(article)])
}

/// Forgets the picture of an article's former page, unless the new one names the same.
pub(super) fn page_came(
    tx: &Transaction,
    article: Uuid,
    named: Option<&Url>,
) -> rusqlite::Result<usize> {
    tx.prepare_cached(
        "DELETE FROM thumbnail WHERE article_id = ?1 AND source = 'page' AND address IS NOT ?2",
    )?
    .execute(params![
        Id(article),
        named.map(|address| hash_of(address.as_str()))
    ])
}

fn hash_of(text: &str) -> [u8; 32] {
    Sha256::digest(text).into()
}

/// A dot at the end of a host changes nothing.
fn plain_host(host: &str) -> String {
    host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase()
}

fn followed(conn: &Connection) -> rusqlite::Result<Vec<Uuid>> {
    let mut feeds =
        conn.prepare_cached("SELECT feed_id FROM subscription WHERE deleted_at IS NULL")?;
    let feeds = feeds.query_map([], |row| Ok(row.get::<_, Id>(0)?.0))?;
    Ok(collect_readable(feeds)?.0)
}

/// The newest articles of a feed.
fn newest(conn: &Connection, feed: Uuid) -> rusqlite::Result<Vec<Uuid>> {
    let mut newest = conn.prepare_cached(
        "SELECT article_id, sort_date FROM item JOIN article ON article.id = article_id
         WHERE feed_id = ?1
         GROUP BY article_id
         ORDER BY sort_date DESC, article_id DESC
         LIMIT ?2",
    )?;
    let newest = newest.query_map(params![Id(feed), NEWEST], |row| Ok(row.get::<_, Id>(0)?.0))?;
    Ok(collect_readable(newest)?.0)
}

/// Whether the picture that a feed names comes before the icon of its site: on a service that many share, and
/// for a podcast.
fn is_offered_first(conn: &Connection, feed: Uuid) -> rusqlite::Result<bool> {
    let found = conn
        .prepare_cached(
            "SELECT url, site, no_pages, ifnull((
                 SELECT count(audio) * 2 > count(*) FROM (
                     SELECT audio FROM item WHERE feed_id = feed.id ORDER BY id DESC LIMIT ?2
                 )
             ), 0)
             FROM feed WHERE id = ?1",
        )?
        .query_row(params![Id(feed), NEWEST], |row| {
            let urls: [Option<Link>; 2] = [or_missing(row, 0)?, or_missing(row, 1)?];
            Ok((urls, row.get::<_, bool>(2)?, row.get::<_, bool>(3)?))
        })
        .optional()?;
    let Some((urls, no_pages, is_podcast)) = found else {
        return Ok(false);
    };
    let sources = Sources::built_in();
    let mut urls = urls.iter().flatten();
    // Only services forbid their pages, also for a publication with a domain of its own.
    Ok(no_pages
        || is_podcast
        || urls.any(|Link(url)| sources.of(url).is_shared() || is_shared_host(url)))
}

/// What to ask for the icon of a feed. `None` for one at home, or whose address is damaged.
fn icon_job(
    conn: &Connection,
    feed: Uuid,
    allowed: &HashSet<String>,
) -> rusqlite::Result<Option<IconJob>> {
    let found = conn
        .prepare_cached(
            "SELECT url, site, no_pages, offered
             FROM feed LEFT JOIN feed_icon ON feed_id = feed.id
             WHERE feed.id = ?1",
        )?
        .query_row([Id(feed)], |row| {
            let urls: [Option<Link>; 3] = [
                or_missing(row, 0)?,
                or_missing(row, 1)?,
                or_missing(row, 3)?,
            ];
            let [url, site, offered] = urls.map(|url| url.map(|Link(url)| url));
            Ok((url, site, row.get::<_, bool>(2)?, offered))
        })
        .optional()?;
    let Some((Some(url), site, no_pages, offered)) = found else {
        return Ok(None);
    };
    let is_public = |url: &Url| can_ask(url, allowed);
    if !is_public(&url) {
        return Ok(None);
    }
    let site = site
        .and_then(|site| shown_site(&site, &url))
        .filter(is_public);
    // Never more of the address of the feed than its host, because the rest may hold a token.
    let site = site.unwrap_or_else(|| home_page(&url));
    Ok(Some(IconJob {
        feed,
        no_pages: no_pages || allows_only_feeds(&url) || allows_only_feeds(&site),
        offered: offered.filter(is_public),
        offered_first: is_offered_first(conn, feed)?,
        site,
    }))
}

fn home_page(url: &Url) -> Url {
    let mut home = without_login(url.clone());
    home.set_path("/");
    home.set_query(None);
    home.set_fragment(None);
    home
}

/// What decides about the pages of a feed.
struct Pages {
    feed: Uuid,
    url: Url,
    /// Whether they may be asked, as far as the feed and the last ones are concerned.
    are_open: bool,
    /// Whether the address may have another owner by now.
    has_owners: bool,
}

impl Pages {
    fn of(conn: &Connection, feed: Uuid, now: Timestamp) -> rusqlite::Result<Option<Pages>> {
        let found = conn
            .prepare_cached(
                "SELECT url, no_pages OR ifnull(no_page_pictures_until BETWEEN ?2 AND ?3, 0),
                     new_owner_at IS NOT NULL
                 FROM feed LEFT JOIN fetch_state ON feed_id = feed.id
                 WHERE feed.id = ?1",
            )?
            .query_row(params![Id(feed), Time(now), Time(now + MONTH)], |row| {
                let url = or_missing(row, 0)?.map(|Link(url)| url);
                Ok((url, row.get::<_, bool>(1)?, row.get(2)?))
            })
            .optional()?;
        let Some((Some(url), is_closed, has_owners)) = found else {
            return Ok(None);
        };
        Ok(Some(Pages {
            feed,
            are_open: !is_closed && !allows_only_feeds(&url),
            url,
            has_owners,
        }))
    }

    /// How many may be asked now: no more than could end it, because all jobs of one look are done.
    fn most(&self, conn: &Connection) -> rusqlite::Result<usize> {
        Ok(match self.are_open {
            true => USELESS
                .saturating_sub(useless_pages(conn, self.feed)?)
                .max(1),
            false => 0,
        })
    }
}

/// How many of the last pages of a feed gave no picture, or all the same one.
fn useless_pages(conn: &Connection, feed: Uuid) -> rusqlite::Result<usize> {
    let mut last = conn.prepare_cached(
        "SELECT address FROM thumbnail
         WHERE source = 'page' AND failures = 0
             AND article_id IN (SELECT article_id FROM item WHERE feed_id = ?1)
         ORDER BY made_at DESC
         LIMIT ?2",
    )?;
    let last = last.query_map(params![Id(feed), USELESS as i64], |row| or_missing(row, 0))?;
    let mut only: Option<[u8; 32]> = None;
    let mut useless = 0;
    for address in last {
        let address = address?;
        if address.is_some() && only.is_some() && address != only {
            break;
        }
        only = only.or(address);
        useless += 1;
    }
    Ok(useless)
}

/// How an article was looked at for one source.
struct Look {
    version: i64,
    asked: [u8; 32],
    failures: u32,
    made_at: Option<Timestamp>,
    has_file: bool,
}

impl Look {
    /// From five columns that start at `first`. A damaged row counts as none, so it is made again.
    fn of(row: &Row, first: usize) -> rusqlite::Result<Option<Look>> {
        let Some(version) = or_missing(row, first)? else {
            return Ok(None);
        };
        let Some(asked) = or_missing(row, first + 1)? else {
            return Ok(None);
        };
        Ok(Some(Look {
            version,
            asked,
            failures: or_missing(row, first + 2)?.unwrap_or(0),
            made_at: or_missing(row, first + 3)?.map(|Time(at)| at),
            has_file: row.get(first + 4)?,
        }))
    }
}

/// One of the newest articles of a feed.
struct Newest {
    article: Uuid,
    sort_date: Timestamp,
    /// As in the column. `None` too for one that its story does not show.
    pictures_of: Option<String>,
    /// The `feed_version` of what the feed says, and of the page.
    version: i64,
    page_version: Option<i64>,
    of_feed: Option<Look>,
    of_page: Option<Look>,
}

fn newest_with_looks(conn: &Connection, feed: Uuid) -> rusqlite::Result<Vec<Newest>> {
    let mut newest = conn.prepare_cached(
        "WITH newest AS (
             SELECT article_id, sort_date FROM item JOIN article ON article.id = article_id
             WHERE feed_id = ?1
             GROUP BY article_id
             ORDER BY sort_date DESC, article_id DESC
             LIMIT ?2
         )
         SELECT newest.article_id, newest.sort_date,
             (SELECT story.pictures_of FROM article AS own
              JOIN article AS story ON story.id = ifnull(own.lead_id, own.id)
              WHERE own.id = newest.article_id AND ifnull(story.shown_id, story.id) = own.id),
             words.feed_version, page.feed_version,
             of_feed.version, of_feed.asked, of_feed.failures, of_feed.made_at, of_feed.file IS NOT NULL,
             of_page.version, of_page.asked, of_page.failures, of_page.made_at, of_page.file IS NOT NULL
         FROM newest
         JOIN article_content AS words
             ON words.article_id = newest.article_id AND words.source = 'feed'
         LEFT JOIN article_content AS page
             ON page.article_id = newest.article_id AND page.source = 'page'
         LEFT JOIN thumbnail AS of_feed
             ON of_feed.article_id = newest.article_id AND of_feed.source = 'feed'
         LEFT JOIN thumbnail AS of_page
             ON of_page.article_id = newest.article_id AND of_page.source = 'page'",
    )?;
    let newest = newest.query_map(params![Id(feed), NEWEST], |row| {
        Ok(Newest {
            article: row.get::<_, Id>(0)?.0,
            sort_date: row.get::<_, Time>(1)?.0,
            pictures_of: or_missing(row, 2)?,
            version: row.get(3)?,
            page_version: row.get(4)?,
            of_feed: Look::of(row, 5)?,
            of_page: Look::of(row, 10)?,
        })
    })?;
    Ok(collect_readable(newest)?.0)
}

/// The jobs of one feed, each with the date of its article.
fn jobs_of(
    tx: &Transaction,
    pages: &Pages,
    allowed: &HashSet<String>,
    now: Timestamp,
    is_waiting: &dyn Fn(&Look) -> bool,
) -> rusqlite::Result<Vec<(Timestamp, ThumbnailJob)>> {
    let newest = newest_with_looks(tx, pages.feed)?;
    // What an unchanged article names is only needed for the logos of the others, so it is read later.
    let mut named: Option<Named> = None;
    let mut jobs = vec![];
    // How many pages may still be asked. Worked out for the first one, because that takes time.
    let mut pages_left: Option<usize> = None;
    for one in &newest {
        let Some(pictures_of @ ("own" | "feed" | "page")) = one.pictures_of.as_deref() else {
            continue;
        };
        // The addresses may be those of the new owner.
        if pages.has_owners && is_of_old_owner(tx, pages.feed, one.article)? {
            continue;
        }
        let job = |source, version, from| {
            let job = ThumbnailJob {
                article: one.article,
                feed: pages.feed,
                source,
                version,
                from,
            };
            (one.sort_date, job)
        };
        // A picture that is there, or failed too often, ends the search.
        let mut feed_names_none = false;
        if pictures_of != "page" {
            let known = one
                .of_feed
                .as_ref()
                .filter(|look| look.version == one.version);
            let pictures = match known {
                Some(look) if look.failures == 0 => None,
                Some(look) if look.failures >= TRIES || is_waiting(look) => continue,
                _ => {
                    let named = match &mut named {
                        Some(named) => named,
                        None => named.insert(Named::of(tx, &newest, allowed)?),
                    };
                    Some(From::Pictures(named.without_logos(one.article)))
                }
            };
            let nothing = nothing_named();
            match (pictures, &one.of_feed) {
                (None, Some(look)) if look.has_file => continue,
                (None, look) => {
                    feed_names_none = look.as_ref().is_some_and(|look| look.asked == nothing);
                }
                (Some(pictures), look) => {
                    let first = job(ContentSource::Feed, one.version, pictures);
                    match settle(tx, &first.1, look.as_ref(), now)? {
                        Settled::Ask => {
                            jobs.push(first);
                            continue;
                        }
                        Settled::Found => continue,
                        Settled::Nothing { is_named } => feed_names_none = !is_named,
                    }
                }
            }
        }
        if pictures_of == "feed" {
            continue;
        }
        let look = one.of_page.as_ref();
        let version = one.page_version.unwrap_or(one.version);
        if look.is_some_and(|look| {
            look.version == version
                && (look.failures == 0 || look.failures >= TRIES || is_waiting(look))
        }) {
            continue;
        }
        if one.page_version.is_some() {
            let picture = picture_of_page(tx, one.article)?;
            let picture = picture.filter(|url| can_ask(url, allowed));
            let from = From::Pictures(picture.into_iter().collect());
            let of_page = job(ContentSource::Page, version, from);
            if let Settled::Ask = settle(tx, &of_page.1, look, now)? {
                jobs.push(of_page);
            }
        } else if feed_names_none
            && pages_left != Some(0)
            && let Some(link) = page_to_ask(tx, one.article, allowed)?
        {
            let page = job(ContentSource::Page, version, From::Page(link));
            let left = match pages_left {
                Some(left) => left,
                None => pages.most(tx)?,
            };
            pages_left = Some(left);
            if left > 0 && matches!(settle(tx, &page.1, look, now)?, Settled::Ask) {
                pages_left = Some(left - 1);
                jobs.push(page);
            }
        }
    }
    Ok(jobs)
}

enum Settled {
    Ask,
    /// There is a picture, or it could not be loaded.
    Found,
    Nothing {
        is_named: bool,
    },
}

/// Whether a job has to be done. What would only ask again what an earlier version asked is settled, and so is one
/// without an address.
fn settle(
    tx: &Transaction,
    job: &ThumbnailJob,
    look: Option<&Look>,
    now: Timestamp,
) -> rusqlite::Result<Settled> {
    let asked = job.from.hash();
    if asked == nothing_named() {
        note(tx, job, &asked, None, now)?;
        return Ok(Settled::Nothing { is_named: false });
    }
    let Some(look) = look.filter(|look| look.asked == asked) else {
        return Ok(Settled::Ask);
    };
    if look.version != job.version {
        tx.prepare_cached(
            "UPDATE thumbnail SET version = ?3 WHERE article_id = ?1 AND source = ?2",
        )?
        .execute(params![Id(job.article), job.source, job.version])?;
    }
    Ok(match look.failures {
        0 if look.has_file => Settled::Found,
        0 => Settled::Nothing { is_named: true },
        TRIES.. => Settled::Found,
        _ => Settled::Ask,
    })
}

/// What stands in `asked` when nobody named a picture.
fn nothing_named() -> [u8; 32] {
    hash_of("")
}

/// Writes what is known about a picture now, with its address and its file.
fn note(
    tx: &Transaction,
    job: &ThumbnailJob,
    asked: &[u8; 32],
    found: Option<(&[u8; 32], &FileKey)>,
    now: Timestamp,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO thumbnail
             (article_id, source, version, asked, address, file, made_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        Id(job.article),
        job.source,
        job.version,
        asked,
        found.map(|(address, _)| address),
        found.map(|(_, file)| file),
        Time(now)
    ])?;
    Ok(())
}

/// The pictures that the feed names for its newest articles, and those of them that are logos.
struct Named {
    pictures: HashMap<Uuid, Vec<Url>>,
    logos: HashSet<Url>,
}

impl Named {
    /// Thumbnails that turn out to be logos now are forgotten.
    fn of(
        tx: &Transaction,
        newest: &[Newest],
        allowed: &HashSet<String>,
    ) -> rusqlite::Result<Named> {
        let mut pictures = HashMap::new();
        let mut counts = HashMap::<Url, usize>::new();
        for one in newest {
            let named = pictures_of_feed(tx, one.article, allowed)?;
            for address in &named {
                *counts.entry(address.clone()).or_default() += 1;
            }
            pictures.insert(one.article, named);
        }
        let is_logo = |count: usize| is_logo(count, newest.len());
        let logos: HashSet<_> = counts
            .into_iter()
            .filter_map(|(address, count)| is_logo(count).then_some(address))
            .collect();
        for logo in &logos {
            for one in newest {
                tx.prepare_cached(
                    "DELETE FROM thumbnail
                     WHERE article_id = ?1 AND source = 'feed' AND address = ?2",
                )?
                .execute(params![Id(one.article), hash_of(logo.as_str())])?;
            }
        }
        Ok(Named { pictures, logos })
    }

    fn without_logos(&self, article: Uuid) -> Vec<Url> {
        let named = self.pictures.get(&article).into_iter().flatten();
        let named = named.filter(|address| !self.logos.contains(*address));
        named.cloned().collect()
    }
}

fn is_logo(count: usize, newest: usize) -> bool {
    count >= LOGO && count * 4 > newest
}

/// A logo that the pages of a feed name is no picture either. The rows stay, or the pages would be asked again.
fn drop_logos_of_pages(tx: &Transaction, feed: Uuid) -> rusqlite::Result<()> {
    let newest = newest(tx, feed)?;
    let mut by_address = HashMap::<[u8; 32], Vec<Uuid>>::new();
    for &article in &newest {
        let address = tx
            .prepare_cached(
                "SELECT address FROM thumbnail WHERE article_id = ?1 AND source = 'page'",
            )?
            .query_row([Id(article)], |row| or_missing(row, 0))
            .optional()?;
        if let Some(address) = address.flatten() {
            by_address.entry(address).or_default().push(article);
        }
    }
    let logos = by_address
        .into_values()
        .filter(|articles| is_logo(articles.len(), newest.len()));
    for article in logos.flatten() {
        tx.prepare_cached(
            "UPDATE thumbnail SET file = NULL WHERE article_id = ?1 AND source = 'page'",
        )?
        .execute([Id(article)])?;
    }
    Ok(())
}

/// The part of the stored metadata that is needed here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Image {
    image: Option<Sourced<Url>>,
}

/// The picture that the feed names for an article, and then the first in its text.
fn pictures_of_feed(
    conn: &Connection,
    article: Uuid,
    allowed: &HashSet<String>,
) -> rusqlite::Result<Vec<Url>> {
    // Hardly any text is longer, and reading one takes time whenever the feed has something new.
    let found = conn
        .prepare_cached(
            "SELECT metadata, iif(
                 octet_length(blocks) <= 1000000 AND instr(blocks, '\"Image\"') > 0, blocks, NULL
             )
             FROM article_content WHERE article_id = ?1 AND source = 'feed'",
        )?
        .query_row([Id(article)], |row| {
            let image = or_missing(row, 0)?.and_then(|Json(Image { image })| image);
            let blocks = or_missing(row, 1)?.map(|Json::<Vec<Block>>(blocks)| blocks);
            Ok((image, blocks.unwrap_or_default()))
        })
        .optional()?;
    let Some((image, blocks)) = found else {
        return Ok(vec![]);
    };
    let in_text = first_images(&blocks, IN_TEXT).into_iter().cloned();
    let mut pictures = vec![];
    for address in image.map(|image| image.value).into_iter().chain(in_text) {
        let address = without_login(address);
        if can_ask(&address, allowed) && !pictures.contains(&address) {
            pictures.push(address);
        }
    }
    Ok(pictures)
}

fn picture_of_page(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<Url>> {
    let image = conn
        .prepare_cached(
            "SELECT metadata FROM article_content WHERE article_id = ?1 AND source = 'page'",
        )?
        .query_row([Id(article)], |row| or_missing(row, 0))
        .optional()?;
    let image = image.flatten().and_then(|Json(Image { image })| image);
    Ok(image.map(|image| without_login(image.value)))
}

/// Pictures come only from public addresses. `Fetcher` checks that too, but a request that it refuses would
/// count.
fn can_ask(url: &Url, allowed: &HashSet<String>) -> bool {
    is_web(url) && !is_at_home(url, allowed)
}

/// The page of an article, when its head may be read for a picture: only on the site that answered with the
/// feed. What the feed says about its site does not count.
fn page_to_ask(
    conn: &Connection,
    article: Uuid,
    allowed: &HashSet<String>,
) -> rusqlite::Result<Option<Url>> {
    let Some(link) = merge::link(conn, article)? else {
        return Ok(None);
    };
    let may_ask = can_ask(&link, allowed)
        && !is_home(&link)
        && !allows_only_feeds(&link)
        && merge::is_from_site(conn, article, &page_key(&link))?;
    Ok(may_ask.then_some(link))
}

/// Whether the words of an article are from before the address of its feed may have got another owner.
fn is_of_old_owner(conn: &Connection, feed: Uuid, article: Uuid) -> rusqlite::Result<bool> {
    has_new_owner(
        conn,
        feed,
        versions::seen_at(conn, article, ContentSource::Feed)?,
    )
}

/// Whether a job is still for what its article says and shows.
fn is_current(conn: &Connection, job: &ThumbnailJob) -> rusqlite::Result<bool> {
    let found = conn
        .prepare_cached(
            "SELECT story.pictures_of,
                 (SELECT feed_version FROM article_content
                  WHERE article_id = own.id AND source = 'feed'),
                 (SELECT feed_version FROM article_content
                  WHERE article_id = own.id AND source = 'page')
             FROM article AS own JOIN article AS story ON story.id = ifnull(own.lead_id, own.id)
             WHERE own.id = ?1 AND ifnull(story.shown_id, story.id) = own.id",
        )?
        .query_row([Id(job.article)], |row| {
            let pictures_of: Option<String> = or_missing(row, 0)?;
            let versions: [Option<i64>; 2] = [row.get(1)?, row.get(2)?];
            Ok((pictures_of, versions))
        })
        .optional();
    let Some((Some(pictures_of), [of_feed, of_page])) = readable(found)?.flatten() else {
        return Ok(false);
    };
    let is_same = match (&job.from, job.source) {
        (From::Page(address), _) => {
            // The page that the user opened since then may be on another site.
            pictures_of == "own"
                && of_page.is_none()
                && of_feed == Some(job.version)
                && merge::link(conn, job.article)?.as_ref() == Some(address)
        }
        (_, ContentSource::Feed) => pictures_of != "page" && of_feed == Some(job.version),
        (From::Pictures(named), ContentSource::Page) => {
            pictures_of != "feed"
                && of_page == Some(job.version)
                && picture_of_page(conn, job.article)?.as_ref() == named.first()
        }
    };
    Ok(is_same && !pictures_of.is_empty() && !is_of_old_owner(conn, job.feed, job.article)?)
}

#[cfg(test)]
mod tests;
