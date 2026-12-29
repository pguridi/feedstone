//! Icons of feeds and thumbnails of articles: whose they are, what is to be asked for, and the limits of a
//! day. The small copies themselves are files: see `crate::pictures`.

use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::Hash;

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use super::address::{followed, is_followed};
use super::articles::{ContentSource, PicturesOf, Version, is_from_old_owner};
use super::feeds::{FeedError, allowed_hosts, is_at_home, shown_site};
use super::stopped::MONTH;
use super::{
    Id, Json, Link, Store, StoreError, Time, collect_readable, merge, not_found, or_missing,
    readable, settings,
};
use crate::blocks::{Block, first_images};
use crate::extract::metadata::{
    Sourced, feed_link, is_home, is_shared_host, page_key, without_login,
};
use crate::fetch::is_web;
use crate::pictures::FileKey;
use crate::sources::{Sources, allows_only_feeds};

/// How many of the newest articles of a feed get a thumbnail, and keep it.
const NEWEST: usize = 20;
/// How many saved articles of a feed are in the list at a time, besides its newest ones.
const SAVED: usize = 20;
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

/// What may be asked and loaded in 24 hours. Without limits, a feed could make us ask somebody else without end.
struct Limits {
    feed_requests: i64,
    feed_bytes: i64,
    requests: i64,
    bytes: i64,
    in_minute: i64,
}

const HOST_REQUESTS: i64 = 1_000;
const BACKGROUND: Limits = Limits {
    feed_requests: 60,
    feed_bytes: 20_000_000,
    requests: i64::MAX,
    bytes: 200_000_000,
    in_minute: i64::MAX,
};
/// What is in view has all of its own. A screen has about 14 cards, and a card takes 1 to 2 requests of 150 KB. So a
/// minute has room for some 10 screens, and a day for about 2,000 articles, or for a feed with 500.
const VIEW: Limits = Limits {
    feed_requests: 600,
    feed_bytes: 100_000_000,
    requests: 3_000,
    bytes: 400_000_000,
    in_minute: 200,
};
const MINUTE: SignedDuration = SignedDuration::from_mins(1);
/// Stands before the host in `picture_request.named` when the request was for what is in view. No host has a space.
const IN_VIEW: &str = "view ";

/// An icon to look for. The addresses may hold tokens, so none of these types has `Debug`.
#[derive(Clone, PartialEq, Eq)]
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

/// Feeds whose icon is still to be looked for.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct IconsLeft {
    /// Nobody was asked for it in the last 24 hours.
    pub unasked: Vec<Uuid>,
    /// Somebody was asked, but nothing came of it that counts, mostly because nobody answered.
    pub unanswered: Vec<Uuid>,
}

/// What a request is for, which decides whose limits count, with the host that is asked. An icon counts only for its
/// feed.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Purpose<'a> {
    Icon,
    /// A thumbnail that is looked for after a refresh.
    Background(&'a str),
    /// A thumbnail of a card on the screen.
    InView(&'a str),
}

impl Purpose<'_> {
    /// As in `picture_request.named`, and the host alone. A dot at the end of a host changes nothing.
    fn named(self) -> Option<(String, String)> {
        let (host, prefix) = match self {
            Purpose::Icon => return None,
            Purpose::Background(host) => (host, ""),
            Purpose::InView(host) => (host, IN_VIEW),
        };
        let host = plain_host(host);
        Some((format!("{prefix}{host}"), host))
    }
}

/// What had its share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Full {
    Feed,
    /// For all feeds.
    Host,
    /// All thumbnails together.
    Day,
    /// The same for what is in view.
    Minute,
}

/// What stands beside the title of an article in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardPictures {
    pub id: Uuid,
    /// Whose icon and thumbnail these are.
    pub site: String,
    pub icon: Option<FileKey>,
    /// None also when the user wants no pictures in lists.
    pub thumbnail: Option<FileKey>,
}

/// How many cards are read before others may use the store.
const CARDS: usize = 100;

impl Store {
    /// What these articles show in a list now. Left out is one that is not there, or that belongs to the story of
    /// another one by now. It waits for nobody who writes.
    pub fn card_pictures(&self, articles: &[Uuid]) -> Result<Vec<CardPictures>, StoreError> {
        let mut found = vec![];
        for articles in articles.chunks(CARDS) {
            let conn = self.counts();
            let has_pictures = settings::stored(&conn)?.list_pictures;
            let ids: Vec<_> = articles.iter().map(|id| id.simple().to_string()).collect();
            let mut cards = conn.prepare_cached(
                "SELECT id, site, icon, thumbnail FROM article_card
                 WHERE id IN (SELECT unhex(value) FROM json_each(?1))",
            )?;
            let cards = cards.query_map([Json(ids)], |row| {
                Ok(CardPictures {
                    id: row.get::<_, Id>(0)?.0,
                    site: row.get(1)?,
                    icon: or_missing(row, 2)?,
                    thumbnail: or_missing(row, 3)?.filter(|_| has_pictures),
                })
            })?;
            found.extend(collect_readable(cards)?.0);
        }
        Ok(found)
    }

    /// As in a damaged database, so that no request can be written down.
    #[cfg(test)]
    pub(crate) fn lose_picture_requests(&self) {
        let sql = "ALTER TABLE picture_request RENAME TO gone";
        self.conn().execute_batch(sql).unwrap();
    }

    /// Stores the picture that a feed names, after it was read. Comes after `save_items`, because the entries tell
    /// whether it is a podcast. A feed that names its first one is asked again
    /// when it has no icon, or when that of its site is not its own.
    pub(crate) fn set_offered_picture(
        &self,
        feed: Uuid,
        offered: Option<&Url>,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let (had, has_file): (Option<Link>, bool) = conn
            .prepare_cached("SELECT offered, file IS NOT NULL FROM feed_icon WHERE feed_id = ?1")?
            .query_row([Id(feed)], |row| Ok((or_missing(row, 0)?, row.get(1)?)))
            .optional()?
            .unwrap_or_default();
        let had = had.map(|Link(url)| url);
        // It is told after each fetch, and nearly never changes.
        if had.as_ref() == offered {
            return Ok(());
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let is_due = had.is_none() && (!has_file || is_offered_first(&tx, feed)?);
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

    /// The followed feeds whose icon is still to be looked for. For whoever wants all of them, like the tool that
    /// loads those of the catalogue: a run ends early when many hosts are silent.
    pub fn icons_left(&self, now: Timestamp) -> Result<IconsLeft, StoreError> {
        let jobs = self.icon_jobs(now)?;
        let conn = self.conn();
        // A request for an icon has no host.
        let mut asked = conn.prepare_cached(
            "SELECT 1 FROM picture_request WHERE feed_id = ?1 AND named IS NULL AND asked_at > ?2",
        )?;
        let mut left = IconsLeft::default();
        for IconJob { feed, .. } in jobs {
            match asked.exists(params![Id(feed), Time(now - DAY)])? {
                true => left.unanswered.push(feed),
                false => left.unasked.push(feed),
            }
        }
        Ok(left)
    }

    /// The icon that a feed has now.
    pub(crate) fn icon_file(&self, feed: Uuid) -> Result<Option<FileKey>, StoreError> {
        let file = self
            .conn()
            .prepare_cached("SELECT file FROM feed_icon WHERE feed_id = ?1")?
            .query_row([Id(feed)], |row| or_missing(row, 0))
            .optional()?;
        Ok(file.flatten())
    }

    /// Takes this icon away from a feed, which is due again then.
    pub(crate) fn forget_icon(&self, feed: Uuid, file: FileKey) -> Result<(), StoreError> {
        self.conn()
            .prepare_cached(
                "UPDATE feed_icon SET file = NULL, next_at = NULL, failures = 0
                 WHERE feed_id = ?1 AND file = ?2",
            )?
            .execute(params![Id(feed), file])?;
        Ok(())
    }

    /// Stores what came of a job. A feed keeps its icon when no other was found, or a site that is only down would
    /// cost it. But when the feed names no picture and no page may be asked, nobody has one for it any more.
    /// Nothing changes when the job would be another one by now, or the feed is not followed any more.
    pub(crate) fn save_icon(
        &self,
        job: &IconJob,
        outcome: &Outcome,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = icon_job(&tx, job.feed, &allowed_hosts(&tx)?)?;
        if current.as_ref() != Some(job) {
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
        let has_source = job.offered.is_some() || !job.no_pages;
        let wait = match failures {
            0 => MONTH,
            failures => ICON_WAITS[ICON_WAITS.len().min(failures as usize) - 1],
        };
        tx.prepare_cached(
            "INSERT INTO feed_icon (feed_id, file, next_at, failures) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (feed_id) DO UPDATE SET
                 file = ifnull(excluded.file, iif(?5, file, NULL)),
                 next_at = excluded.next_at,
                 failures = excluded.failures",
        )?
        .execute(params![
            Id(job.feed),
            file,
            Time(now + wait),
            failures,
            has_source
        ])?;
        tx.commit()?;
        Ok(())
    }

    /// The pictures to look for, of the 20 newest articles of each feed and of all saved ones, the newest first.
    /// Without what failed since `run_began`, so that one run asks a broken server once. Notes the articles that name none, so that their text is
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
        let mut newest = newest_by_feed(&tx)?;
        let mut saved = saved_without_file(&tx)?;
        let mut jobs = vec![];
        for feed in followed(&tx)? {
            if let Some(rules) = Rules::of(&tx, feed, &allowed, run_began, now)?
                && let Some(newest) = newest.remove(&feed)
            {
                let saved = saved.remove(&feed).unwrap_or_default();
                let is_older = |article: &Uuid| !newest.contains(article);
                let saved: Vec<_> = saved.into_iter().filter(is_older).collect();
                let mut finder = Finder::new(&tx, &rules, Some(&newest));
                jobs.append(&mut finder.jobs(&look_at(&tx, &newest)?, usize::MAX)?);
                jobs.append(&mut finder.jobs(&look_at(&tx, &saved)?, SAVED)?);
            }
        }
        tx.commit()?;
        jobs.sort_by_key(|(sort_date, job)| Reverse((*sort_date, job.article)));
        Ok(jobs.into_iter().map(|(_, job)| job).collect())
    }

    /// The pictures to look for of these cards, in their order, however old they are. Left out is what is no card, or
    /// not of a followed feed, and what failed since `since`. Also what the background loads, the newest of each feed
    /// and what is saved, even while it cannot: a site must not learn that the user looks at them.
    pub(crate) fn jobs_in_view(
        &self,
        cards: &[Uuid],
        since: Timestamp,
        now: Timestamp,
    ) -> Result<Vec<ThumbnailJob>, StoreError> {
        let mut conn = self.conn();
        if cards.is_empty() || !settings::stored(&conn)?.list_pictures {
            return Ok(vec![]);
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let allowed = allowed_hosts(&tx)?;
        let mut places = HashMap::new();
        let mut feeds = HashMap::<Uuid, Vec<Uuid>>::new();
        let mut newest = HashMap::new();
        for (place, &card) in cards.iter().enumerate() {
            let shown = shown_by(&tx, card)?;
            let of_card: Vec<_> = shown.iter().map(|&(_, feed)| feed).collect();
            if let Some(&(article, _)) = shown.first()
                && is_for_background(&tx, article, &of_card, &mut newest)?
            {
                continue;
            }
            for (article, feed) in shown {
                places.entry(article).or_insert(place);
                let articles = feeds.entry(feed).or_default();
                if !articles.contains(&article) {
                    articles.push(article);
                }
            }
        }
        let mut jobs = vec![];
        for (feed, articles) in feeds {
            if let Some(rules) = Rules::of(&tx, feed, &allowed, since, now)? {
                let mut finder = Finder::new(&tx, &rules, None);
                jobs.append(&mut finder.jobs(&look_at(&tx, &articles)?, usize::MAX)?);
            }
        }
        tx.commit()?;
        let mut jobs: Vec<_> = jobs.into_iter().map(|(_, job)| job).collect();
        jobs.sort_by_key(|job| places.get(&job.article).copied());
        // Two feeds may have the same article.
        jobs.dedup_by_key(|job| job.article);
        Ok(jobs)
    }

    /// Whether the background loads the picture of an article, so that nothing in view may ask for it.
    pub(crate) fn is_for_background(&self, article: Uuid) -> Result<bool, StoreError> {
        let conn = self.conn();
        let mut feeds = conn.prepare_cached(
            "SELECT DISTINCT feed_id FROM item JOIN subscription USING (feed_id)
             WHERE article_id = ?1 AND subscription.deleted_at IS NULL",
        )?;
        let feeds = feeds.query_map([Id(article)], |row| Ok(row.get::<_, Id>(0)?.0))?;
        let feeds = collect_readable(feeds)?.0;
        Ok(is_for_background(
            &conn,
            article,
            &feeds,
            &mut HashMap::new(),
        )?)
    }

    /// Whether a job is still to be done. Another one may have done it since the list was made, or have failed since
    /// `since`.
    pub(crate) fn is_open(
        &self,
        job: &ThumbnailJob,
        since: Timestamp,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        let look = self
            .conn()
            .prepare_cached(
                "SELECT version, asked, failures, made_at, file IS NOT NULL
                 FROM thumbnail WHERE article_id = ?1 AND source = ?2",
            )?
            .query_row(params![Id(job.article), job.source], |row| Look::of(row, 0))
            .optional()?
            .flatten();
        let look = look.filter(|look| look.asked == job.from.hash());
        Ok(look.is_none_or(|look| look.known(look.version, since, now).is_none()))
    }

    /// How long so many requests for what is in view have to wait, because of those of the last minute. `None`: they
    /// may start now.
    pub(crate) fn wait_in_view(
        &self,
        requests: usize,
        now: Timestamp,
    ) -> Result<Option<SignedDuration>, StoreError> {
        let conn = self.conn();
        correct_future(&conn, now)?;
        let requests = i64::try_from(requests).unwrap_or(i64::MAX);
        // There is room when this one is a minute old.
        let last = conn
            .prepare_cached(
                "SELECT asked_at FROM picture_request
                 WHERE asked_at > ?1 AND named GLOB ?2 || '*'
                 ORDER BY asked_at DESC LIMIT 1 OFFSET max(?3, 0)",
            )?
            .query_row(
                params![Time(now - MINUTE), IN_VIEW, VIEW.in_minute - requests],
                |row| Ok(row.get::<_, Time>(0)?.0),
            )
            .optional()?;
        Ok(last.map(|last| last + MINUTE - now))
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
            // Pages of old articles may lack what the new ones have, so they say nothing about these.
            let newest = newest_of(&tx, job.feed)?;
            if newest.contains(&job.article)
                && useless_pages(&tx, job.feed, Some(&newest))? >= USELESS
            {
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
    /// because several start at a time. `None`: no room, so do not ask.
    pub(crate) fn start_request(
        &self,
        feed: Uuid,
        purpose: Purpose,
        most: u64,
        now: Timestamp,
    ) -> Result<Option<i64>, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.prepare_cached("DELETE FROM picture_request WHERE asked_at <= ?1")?
            .execute([Time(now - DAY)])?;
        correct_future(&tx, now)?;
        let most = i64::try_from(most).unwrap_or(i64::MAX);
        let has_room = full(&tx, feed, purpose, most, now)?.is_none();
        let request = match has_room {
            true => {
                tx.prepare_cached(
                    "INSERT INTO picture_request (asked_at, feed_id, named, loaded)
                     VALUES (?1, ?2, ?3, ?4)",
                )?
                .execute(params![
                    Time(now),
                    Id(feed),
                    purpose.named().map(|(named, _)| named),
                    most
                ])?;
                Some(tx.last_insert_rowid())
            }
            false => None,
        };
        tx.commit()?;
        Ok(request)
    }

    /// Which limit leaves no room for a request that `start_request` refused just now.
    pub(crate) fn what_is_full(
        &self,
        feed: Uuid,
        purpose: Purpose,
        most: u64,
        now: Timestamp,
    ) -> Result<Option<Full>, StoreError> {
        let most = i64::try_from(most).unwrap_or(i64::MAX);
        Ok(full(&self.conn(), feed, purpose, most, now)?)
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
                     answered = iif(named IS NULL, NULL, nullif(?2, replace(named, ?4, ''))), loaded = ?3
                 WHERE id = ?1",
            )?
            .execute(params![
                request,
                answered.map(plain_host),
                i64::try_from(loaded).unwrap_or(i64::MAX),
                IN_VIEW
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
        let mut newest = newest_by_feed(&tx)?;
        for feed in followed(&tx)? {
            let newest = newest.remove(&feed).unwrap_or_default();
            kept.extend(newest.into_iter().map(|article| (article, 1)));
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
                forget(&tx, article, source)?;
            }
        }
        let left = files(&tx)?;
        tx.commit()?;
        Ok(left)
    }

    /// Forgets the icons and thumbnails with these files, which are gone, so that they are due again.
    pub(crate) fn forget_files(&self, gone: &HashSet<FileKey>) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // One pass over all rows, because there is no index by file and all files may be gone.
        let lost = |file: &FileKey| gone.contains(file);
        let icons = {
            let mut icons =
                tx.prepare("SELECT feed_id, file FROM feed_icon WHERE file IS NOT NULL")?;
            let icons = icons.query_map([], |row| Ok((row.get::<_, Id>(0)?, row.get(1)?)))?;
            collect_readable(icons)?.0
        };
        for (feed, _) in icons.into_iter().filter(|(_, file)| lost(file)) {
            tx.prepare_cached(
                "UPDATE feed_icon SET file = NULL, next_at = NULL, failures = 0 WHERE feed_id = ?1",
            )?
            .execute([feed])?;
        }
        let thumbnails = {
            let mut thumbnails = tx
                .prepare("SELECT article_id, source, file FROM thumbnail WHERE file IS NOT NULL")?;
            let thumbnails = thumbnails.query_map([], |row| {
                let source: ContentSource = row.get(1)?;
                Ok((row.get::<_, Id>(0)?, source, row.get(2)?))
            })?;
            collect_readable(thumbnails)?.0
        };
        for (article, source, _) in thumbnails.into_iter().filter(|(.., file)| lost(file)) {
            tx.prepare_cached("DELETE FROM thumbnail WHERE article_id = ?1 AND source = ?2")?
                .execute(params![article, source])?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// The first limit that leaves no room for a request that may load `most`. What is in view and all else do not
/// count for each other.
fn full(
    conn: &Connection,
    feed: Uuid,
    purpose: Purpose,
    most: i64,
    now: Timestamp,
) -> rusqlite::Result<Option<Full>> {
    let in_view = matches!(purpose, Purpose::InView(_));
    let named = purpose.named();
    let (named, host) = named.as_ref().map(|(named, host)| (named, host)).unzip();
    let [
        feed_requests,
        feed_bytes,
        requests,
        bytes,
        of_host,
        in_minute,
    ] = conn
        .prepare_cached(
            "SELECT count(*) FILTER (WHERE feed_id = ?1),
                 ifnull(sum(loaded) FILTER (WHERE feed_id = ?1), 0),
                 count(*) FILTER (WHERE named IS NOT NULL),
                 ifnull(sum(loaded) FILTER (WHERE named IS NOT NULL), 0),
                 count(*) FILTER (WHERE named = ?2 OR answered = ?3),
                 count(*) FILTER (WHERE asked_at > ?4)
             FROM picture_request WHERE ifnull(named GLOB ?5 || '*', 0) = ?6",
        )?
        .query_row(
            params![Id(feed), named, host, Time(now - MINUTE), IN_VIEW, in_view],
            |row| {
                let mut counts = [0_i64; 6];
                for (at, count) in counts.iter_mut().enumerate() {
                    *count = row.get(at)?;
                }
                Ok(counts)
            },
        )?;
    let limits = if in_view { VIEW } else { BACKGROUND };
    let has_room = |loaded: i64, limit| loaded.saturating_add(most) <= limit;
    Ok(
        if feed_requests >= limits.feed_requests || !has_room(feed_bytes, limits.feed_bytes) {
            Some(Full::Feed)
        } else if named.is_none() {
            None
        } else if requests >= limits.requests || !has_room(bytes, limits.bytes) {
            Some(Full::Day)
        } else if of_host >= HOST_REQUESTS {
            Some(Full::Host)
        } else {
            (in_minute >= limits.in_minute).then_some(Full::Minute)
        },
    )
}

/// Requests from a clock that was ahead count from now on, and not until that time comes.
fn correct_future(conn: &Connection, now: Timestamp) -> rusqlite::Result<()> {
    conn.prepare_cached("UPDATE picture_request SET asked_at = ?1 WHERE asked_at > ?1")?
        .execute([Time(now)])?;
    Ok(())
}

/// The article that a card shows, once for each followed feed that has it. None for what is no card.
fn shown_by(conn: &Connection, card: Uuid) -> rusqlite::Result<Vec<(Uuid, Uuid)>> {
    let mut shown = conn.prepare_cached(
        "SELECT DISTINCT item.article_id, feed_id
         FROM article JOIN item ON item.article_id = ifnull(shown_id, article.id)
         JOIN subscription USING (feed_id)
         WHERE article.id = ?1 AND lead_id IS NULL AND subscription.deleted_at IS NULL",
    )?;
    let shown = shown.query_map([Id(card)], |row| {
        Ok((row.get::<_, Id>(0)?.0, row.get::<_, Id>(1)?.0))
    })?;
    Ok(collect_readable(shown)?.0)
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

/// Whether an article of these followed feeds is saved, or one of the newest of any of them. `newest` keeps those
/// that were looked up.
fn is_for_background(
    conn: &Connection,
    article: Uuid,
    feeds: &[Uuid],
    newest: &mut HashMap<Uuid, Vec<Uuid>>,
) -> rusqlite::Result<bool> {
    if feeds.is_empty() {
        return Ok(false);
    }
    if is_saved(conn, article)? {
        return Ok(true);
    }
    for &feed in feeds {
        let newest = match newest.entry(feed) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(unknown) => unknown.insert(newest_of(conn, feed)?),
        };
        if newest.contains(&article) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether an article is one of them. By the same rule, or a site would learn what the background is to hide.
fn is_saved(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT EXISTS (
             SELECT 1 FROM item_state
             WHERE article_id IN (?1, (SELECT lead_id FROM article WHERE id = ?1)) AND saved_at IS NOT NULL AND deleted_at IS NULL
         )",
    )?
    .query_row([Id(article)], |row| row.get(0))
}

/// The saved articles that have no picture, by their feeds.
fn saved_without_file(conn: &Connection) -> rusqlite::Result<HashMap<Uuid, Vec<Uuid>>> {
    let mut feeds = conn.prepare_cached(
        "SELECT DISTINCT feed_id FROM item WHERE article_id = ?1 AND NOT EXISTS (
             SELECT 1 FROM thumbnail WHERE thumbnail.article_id = ?1 AND file IS NOT NULL
         )",
    )?;
    let mut found = HashMap::<Uuid, Vec<Uuid>>::new();
    for article in saved(conn)? {
        let feeds = feeds.query_map([Id(article)], |row| Ok(row.get::<_, Id>(0)?.0))?;
        for feed in collect_readable(feeds)?.0 {
            found.entry(feed).or_default().push(article);
        }
    }
    Ok(found)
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

/// Lets the icon of a feed that has none be looked for at once, whatever failed before.
pub(super) fn look_again(conn: &Connection, feed: Uuid) -> rusqlite::Result<usize> {
    conn.prepare_cached(
        "UPDATE feed_icon SET next_at = NULL, failures = 0 WHERE feed_id = ?1 AND file IS NULL",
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

/// Whether two texts of an article name the same pictures, so that the list may go on showing the one it has.
pub(super) fn names_same(a: &Version, b: &Version) -> bool {
    let named = |version: &Version| {
        let image = version.metadata.image.as_ref();
        let in_text = first_images(&version.content.blocks, IN_TEXT);
        let in_text: Vec<_> = in_text.into_iter().cloned().collect();
        (image.map(|image| image.value.clone()), in_text)
    };
    named(a) == named(b)
}

/// Forgets the picture of one source.
pub(super) fn forget(
    tx: &Transaction,
    article: Uuid,
    source: ContentSource,
) -> rusqlite::Result<usize> {
    tx.prepare_cached("DELETE FROM thumbnail WHERE article_id = ?1 AND source = ?2")?
        .execute(params![Id(article), source])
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

fn plain_host(host: &str) -> String {
    host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase()
}

/// The newest articles of each feed, the newest first. For all feeds at once, because that reads two indexes from
/// one end to the other, and not a row for each article there is.
fn newest_by_feed(conn: &Connection) -> rusqlite::Result<HashMap<Uuid, Vec<Uuid>>> {
    let id = |row: &Row, column| Ok(row.get::<_, Id>(column)?.0);
    let mut articles =
        conn.prepare_cached("SELECT id FROM article ORDER BY sort_date DESC, id DESC")?;
    let articles = collect_readable(articles.query_map([], |row| id(row, 0))?)?.0;
    let places: HashMap<Uuid, usize> = articles.into_iter().zip(0..).collect();
    let mut newest = HashMap::<Uuid, BTreeSet<(usize, Uuid)>>::new();
    let mut items = conn.prepare_cached("SELECT feed_id, article_id FROM item")?;
    let items = items.query_map([], |row| Ok((id(row, 0)?, id(row, 1)?)))?;
    for (feed, article) in collect_readable(items)?.0 {
        let Some(&place) = places.get(&article) else {
            continue;
        };
        let newest = newest.entry(feed).or_default();
        newest.insert((place, article));
        if newest.len() > NEWEST {
            newest.pop_last();
        }
    }
    let articles = |newest: BTreeSet<_>| newest.into_iter().map(|(_, article)| article).collect();
    Ok((newest.into_iter())
        .map(|(feed, newest)| (feed, articles(newest)))
        .collect())
}

/// The same for one feed, without looking at the articles of the others.
fn newest_of(conn: &Connection, feed: Uuid) -> rusqlite::Result<Vec<Uuid>> {
    let mut newest = conn.prepare_cached(
        "SELECT id FROM article WHERE id IN (SELECT article_id FROM item WHERE feed_id = ?1)
         ORDER BY sort_date DESC, id DESC
         LIMIT ?2",
    )?;
    let newest = newest.query_map(params![Id(feed), NEWEST as i64], |row| {
        Ok(row.get::<_, Id>(0)?.0)
    })?;
    Ok(collect_readable(newest)?.0)
}

/// Whether the picture that a feed names comes before the icon of its site: on a service that many share, and
/// for a podcast.
fn is_offered_first(conn: &Connection, feed: Uuid) -> rusqlite::Result<bool> {
    let found = conn
        .prepare_cached(
            "SELECT url, site, no_pages, ifnull((
                 SELECT count(audio) * 2 > count(*) FROM (
                     SELECT audio FROM item WHERE id IN (
                         SELECT id FROM item WHERE feed_id = feed.id ORDER BY id DESC LIMIT ?2
                     )
                 )
             ), 0)
             FROM feed WHERE id = ?1",
        )?
        .query_row(params![Id(feed), NEWEST as i64], |row| {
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

/// What to ask for the icon of a feed. `None` for one that is not followed, at home, or whose address is damaged.
fn icon_job(
    conn: &Connection,
    feed: Uuid,
    allowed: &HashSet<String>,
) -> rusqlite::Result<Option<IconJob>> {
    if !is_followed(conn, feed)? {
        return Ok(None);
    }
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
    let Some(site) = site.or_else(|| feed_link(&url, "/")) else {
        return Ok(None);
    };
    Ok(Some(IconJob {
        feed,
        no_pages: no_pages || allows_only_feeds(&url) || allows_only_feeds(&site),
        offered: offered.filter(is_public),
        offered_first: is_offered_first(conn, feed)?,
        site,
    }))
}

/// What decides about the pictures of a feed.
struct Rules<'a> {
    feed: Uuid,
    /// The hosts at home that the user allowed.
    allowed: &'a HashSet<String>,
    /// What failed since then is left alone.
    since: Timestamp,
    now: Timestamp,
    /// Whether the feed and its last pages allow to ask for more of them.
    allows_pages: bool,
    /// Whether the address may have another owner by now. Otherwise no article is asked for that.
    has_owners: bool,
}

impl<'a> Rules<'a> {
    /// `None` for a feed at home, and for one whose address is damaged.
    fn of(
        conn: &Connection,
        feed: Uuid,
        allowed: &'a HashSet<String>,
        since: Timestamp,
        now: Timestamp,
    ) -> rusqlite::Result<Option<Self>> {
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
        Ok((!is_at_home(&url, allowed)).then(|| Rules {
            feed,
            allowed,
            since,
            now,
            allows_pages: !is_closed && !allows_only_feeds(&url),
            has_owners,
        }))
    }
}

/// How many of the last pages of a feed gave no picture, or all the same one. With `only`, of these articles.
fn useless_pages(conn: &Connection, feed: Uuid, only: Option<&[Uuid]>) -> rusqlite::Result<usize> {
    let ids = |only: &[Uuid]| only.iter().map(|id| id.simple().to_string()).collect();
    let only = only.map(|only| Json::<Vec<String>>(ids(only)));
    let mut last = conn.prepare_cached(
        "SELECT address FROM thumbnail
         WHERE source = 'page' AND failures = 0
             AND article_id IN (SELECT article_id FROM item WHERE feed_id = ?1)
             AND (?2 IS NULL OR article_id IN (SELECT unhex(value) FROM json_each(?2)))
         ORDER BY made_at DESC
         LIMIT ?3",
    )?;
    let last = last.query_map(params![Id(feed), only, USELESS as i64], |row| {
        or_missing(row, 0)
    })?;
    let mut first: Option<[u8; 32]> = None;
    let mut useless = 0;
    for address in last {
        let address = address?;
        if address.is_some() && first.is_some() && address != first {
            break;
        }
        first = first.or(address);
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

    /// What it means for the same addresses.
    fn settled(&self) -> Settled {
        match self.failures {
            0 if self.has_file => Settled::Found,
            0 => Settled::Nothing {
                is_named: self.asked != nothing_named(),
            },
            TRIES.. => Settled::Found,
            _ => Settled::Ask,
        }
    }

    /// The same without looking at the addresses. `None` when they have to be compared.
    fn known(&self, version: i64, since: Timestamp, now: Timestamp) -> Option<Settled> {
        if self.version != version {
            return None;
        }
        let is_waiting = |at| since <= at && at <= now;
        match self.settled() {
            // It failed since then.
            Settled::Ask => self
                .made_at
                .is_some_and(is_waiting)
                .then_some(Settled::Found),
            settled => Some(settled),
        }
    }
}

/// An article, and what is known about its pictures.
struct Candidate {
    article: Uuid,
    sort_date: Timestamp,
    /// As in the column. `None` too for one that its story does not show.
    pictures_of: Option<PicturesOf>,
    /// The `feed_version` of what the feed says, and of the page.
    version: i64,
    page_version: Option<i64>,
    of_feed: Option<Look>,
    of_page: Option<Look>,
}

fn look_at(conn: &Connection, articles: &[Uuid]) -> rusqlite::Result<Vec<Candidate>> {
    let mut statement = conn.prepare_cached(
        "SELECT own.sort_date,
             (SELECT story.pictures_of FROM article AS story
              WHERE story.id = ifnull(own.lead_id, own.id)
                  AND ifnull(story.shown_id, story.id) = own.id),
             words.feed_version, page.feed_version,
             of_feed.version, of_feed.asked, of_feed.failures, of_feed.made_at, of_feed.file IS NOT NULL,
             of_page.version, of_page.asked, of_page.failures, of_page.made_at, of_page.file IS NOT NULL
         FROM article AS own
         JOIN article_content AS words
             ON words.article_id = own.id AND words.source = 'feed'
         LEFT JOIN article_content AS page
             ON page.article_id = own.id AND page.source = 'page'
         LEFT JOIN thumbnail AS of_feed
             ON of_feed.article_id = own.id AND of_feed.source = 'feed'
         LEFT JOIN thumbnail AS of_page
             ON of_page.article_id = own.id AND of_page.source = 'page'
         WHERE own.id = ?1",
    )?;
    let mut found = vec![];
    for &article in articles {
        let one = statement
            .query_row([Id(article)], |row| {
                Ok(Candidate {
                    article,
                    sort_date: row.get::<_, Time>(0)?.0,
                    pictures_of: or_missing(row, 1)?,
                    version: row.get(2)?,
                    page_version: row.get(3)?,
                    of_feed: Look::of(row, 4)?,
                    of_page: Look::of(row, 9)?,
                })
            })
            .optional();
        found.extend(readable(one)?.flatten());
    }
    Ok(found)
}

/// Finds the jobs for articles of one feed. Its newest say what a logo is, and in view all of its articles too.
struct Finder<'a> {
    tx: &'a Transaction<'a>,
    rules: &'a Rules<'a>,
    /// The newest of the feed, for the background. `None` for what is in view, which is never one of them.
    newest: Option<&'a [Uuid]>,
    /// What they name. An unchanged article only matters for the logos of the others, so it is read later.
    named: Option<(Named, HashSet<Url>)>,
    /// How many pages may still be asked. Worked out for the first one, because that takes time.
    pages_left: Option<usize>,
}

impl<'a> Finder<'a> {
    fn new(tx: &'a Transaction, rules: &'a Rules, newest: Option<&'a [Uuid]>) -> Self {
        Finder {
            tx,
            rules,
            newest,
            named: None,
            pages_left: None,
        }
    }

    /// At most `most` jobs, each with the date of its article.
    fn jobs(
        &mut self,
        articles: &[Candidate],
        most: usize,
    ) -> rusqlite::Result<Vec<(Timestamp, ThumbnailJob)>> {
        let mut jobs = vec![];
        for one in articles {
            if jobs.len() >= most {
                break;
            }
            jobs.extend(self.job(one)?.map(|job| (one.sort_date, job)));
        }
        Ok(jobs)
    }

    fn job(&mut self, one: &Candidate) -> rusqlite::Result<Option<ThumbnailJob>> {
        let (tx, rules) = (self.tx, self.rules);
        let Some(pictures_of) = one.pictures_of else {
            return Ok(None);
        };
        // The addresses may be those of the new owner.
        if rules.has_owners && is_from_old_owner(tx, one.article)? {
            return Ok(None);
        }
        let job = |source, version, from| ThumbnailJob {
            article: one.article,
            feed: rules.feed,
            source,
            version,
            from,
        };
        let known = |look: &Look, version| look.known(version, rules.since, rules.now);
        let mut feed_names_none = false;
        if pictures_of != PicturesOf::Page {
            let look = one.of_feed.as_ref();
            let settled = match look.and_then(|look| known(look, one.version)) {
                Some(settled) => settled,
                None => {
                    let pictures = self.pictures_of_feed(one.article)?;
                    let first = job(ContentSource::Feed, one.version, From::Pictures(pictures));
                    let settled = settle(tx, &first, look, rules.now)?;
                    if let Settled::Ask = settled {
                        return Ok(Some(first));
                    }
                    settled
                }
            };
            match settled {
                Settled::Nothing { is_named } => feed_names_none = !is_named,
                Settled::Ask | Settled::Found => return Ok(None),
            }
        }
        if pictures_of == PicturesOf::Feed {
            return Ok(None);
        }
        let look = one.of_page.as_ref();
        let version = one.page_version.unwrap_or(one.version);
        if look.is_some_and(|look| known(look, version).is_some()) {
            return Ok(None);
        }
        if one.page_version.is_some() {
            let picture = picture_of_page(tx, one.article)?;
            let picture = picture.filter(|url| can_ask(url, rules.allowed));
            let from = From::Pictures(picture.into_iter().collect());
            let of_page = job(ContentSource::Page, version, from);
            let settled = settle(tx, &of_page, look, rules.now)?;
            return Ok(matches!(settled, Settled::Ask).then_some(of_page));
        }
        if feed_names_none
            && rules.allows_pages
            && *self.pages_left()? > 0
            && let Some(link) = page_to_ask(tx, one.article, rules.allowed)?
        {
            let page = job(ContentSource::Page, version, From::Page(link));
            if let Settled::Ask = settle(tx, &page, look, rules.now)? {
                *self.pages_left()? -= 1;
                return Ok(Some(page));
            }
        }
        Ok(None)
    }

    /// The pictures that the feed names for an article, without logos.
    fn pictures_of_feed(&mut self, article: Uuid) -> rusqlite::Result<Vec<Url>> {
        let (tx, rules) = (self.tx, self.rules);
        if let Some(pictures) = self
            .named
            .as_mut()
            .and_then(|(named, _)| named.remove(&article))
        {
            return Ok(pictures);
        }
        let mut pictures = pictures_of_feed(tx, article, rules.allowed)?;
        if pictures.is_empty() {
            return Ok(pictures);
        }
        let (_, logos) = match &mut self.named {
            Some(named) => named,
            None => (self.named).insert(match self.newest {
                Some(newest) => named_by_feed(tx, newest, rules.allowed)?,
                None => {
                    let shared = shared_by_feed(tx, rules.feed, rules.allowed)?;
                    (Named::new(), shared)
                }
            }),
        };
        pictures.retain(|address| !logos.contains(address));
        Ok(pictures)
    }

    /// How many pages may be asked now: no more than could end it, because all jobs of one look are done. After a
    /// refresh always one, which shows whether they are of use now.
    fn pages_left(&mut self) -> rusqlite::Result<&mut usize> {
        let left = match (self.pages_left, self.newest) {
            (Some(left), _) => left,
            (None, None) => USELESS - useless_pages(self.tx, self.rules.feed, None)?,
            (None, Some(newest)) => {
                let useless = useless_pages(self.tx, self.rules.feed, Some(newest))?;
                (USELESS - useless).max(1)
            }
        };
        Ok(self.pages_left.insert(left))
    }
}

/// Whether a picture is still to be looked for.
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
    Ok(look.settled())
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

/// The pictures of each article.
type Named = HashMap<Uuid, Vec<Url>>;

/// The pictures that the feed names for its newest articles, without logos, and the logos. Thumbnails that turn
/// out to be logos now are forgotten.
fn named_by_feed(
    tx: &Transaction,
    newest: &[Uuid],
    allowed: &HashSet<String>,
) -> rusqlite::Result<(Named, HashSet<Url>)> {
    let mut named = HashMap::new();
    for &article in newest {
        named.insert(article, pictures_of_feed(tx, article, allowed)?);
    }
    let logos = logos(named.values().flatten().cloned(), newest.len());
    for logo in &logos {
        for &article in newest {
            tx.prepare_cached(
                "DELETE FROM thumbnail WHERE article_id = ?1 AND source = 'feed' AND address = ?2",
            )?
            .execute(params![Id(article), hash_of(logo.as_str())])?;
        }
    }
    for pictures in named.values_mut() {
        pictures.retain(|address| !logos.contains(address));
    }
    Ok((named, logos))
}

/// The pictures that at least `LOGO` of all articles of a feed name, such as a logo that it had once.
fn shared_by_feed(
    conn: &Connection,
    feed: Uuid,
    allowed: &HashSet<String>,
) -> rusqlite::Result<HashSet<Url>> {
    let mut articles =
        conn.prepare_cached("SELECT DISTINCT article_id FROM item WHERE feed_id = ?1")?;
    let articles = articles.query_map([Id(feed)], |row| Ok(row.get::<_, Id>(0)?.0))?;
    let mut named = vec![];
    for article in collect_readable(articles)?.0 {
        named.append(&mut pictures_of_feed(conn, article, allowed)?);
    }
    Ok(logos(named, 0))
}

/// Those that so many of the newest articles name that they are logos. Each article names one once.
fn logos<T: Eq + Hash>(named: impl IntoIterator<Item = T>, newest: usize) -> HashSet<T> {
    let mut counts = HashMap::<T, usize>::new();
    for one in named {
        *counts.entry(one).or_default() += 1;
    }
    let is_logo = |count| count >= LOGO && count * 4 > newest;
    (counts.into_iter())
        .filter_map(|(one, count)| is_logo(count).then_some(one))
        .collect()
}

/// A logo that the pages of a feed name is no picture either. The rows stay, or the pages would be asked again.
fn drop_logos_of_pages(tx: &Transaction, feed: Uuid) -> rusqlite::Result<()> {
    let mut pages = tx.prepare_cached(
        "SELECT DISTINCT item.article_id, address
         FROM item JOIN thumbnail ON thumbnail.article_id = item.article_id AND source = 'page'
         WHERE feed_id = ?1 AND address IS NOT NULL",
    )?;
    let pages = pages.query_map([Id(feed)], |row| {
        Ok((row.get::<_, Id>(0)?.0, row.get::<_, [u8; 32]>(1)?))
    })?;
    let pages = collect_readable(pages)?.0;
    let addresses = |pages: &[(Uuid, [u8; 32])]| -> Vec<_> {
        pages.iter().map(|(_, address)| *address).collect()
    };
    // Usually no address is there so often, and finding the newest articles takes time.
    if logos(addresses(&pages), 0).is_empty() {
        return Ok(());
    }
    // Those of older articles do not say what a logo is, but show none either.
    let newest = newest_of(tx, feed)?;
    let of_newest = pages.iter().filter(|(article, _)| newest.contains(article));
    let of_newest: Vec<_> = of_newest.copied().collect();
    let logos = logos(addresses(&of_newest), newest.len());
    for (article, _) in pages.iter().filter(|(_, address)| logos.contains(address)) {
        tx.prepare_cached(
            "UPDATE thumbnail SET file = NULL WHERE article_id = ?1 AND source = 'page'",
        )?
        .execute([Id(*article)])?;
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
            let pictures_of: Option<PicturesOf> = or_missing(row, 0)?;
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
            pictures_of == PicturesOf::Own
                && of_page.is_none()
                && of_feed == Some(job.version)
                && merge::link(conn, job.article)?.as_ref() == Some(address)
        }
        (_, ContentSource::Feed) => pictures_of != PicturesOf::Page && of_feed == Some(job.version),
        (From::Pictures(named), ContentSource::Page) => {
            pictures_of != PicturesOf::Feed
                && of_page == Some(job.version)
                && picture_of_page(conn, job.article)?.as_ref() == named.first()
        }
    };
    Ok(is_same && !is_from_old_owner(conn, job.article)?)
}

#[cfg(test)]
mod tests;
