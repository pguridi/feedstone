//! Groups of articles that lead to the same page.
//!
//! Each feed keeps its own article. All articles of a group have the same `page_key`, and no two are
//! of one feed. The oldest one is the lead: lists show only leads, and the states of the user belong
//! to them.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::articles::{ContentSource, feeds_of, metadata, shows_page, update_lists};
use super::feeds::address;
use super::{Id, Link, StoreError, home, or_missing, search, states};
use crate::extract::metadata::{is_home, is_on_site, same_site, story_key, value};

/// How the content of an article is shown for its group. Whoever may be false never has the last
/// word: any feed can link to a newspaper's article and give another text for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Use {
    /// What its feed and its page say. The feed is of the site that the story is on.
    Own,
    /// Only what its page says, which core loaded from that site.
    PageAlone,
    /// What its feed says, as an excerpt whatever the feed says about that.
    Excerpt,
}

/// The article of a group whose content is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shown {
    pub article: Uuid,
    pub how: Use,
}

impl Shown {
    /// For an article without a group, which is shown as its feed gives it.
    pub fn alone(article: Uuid) -> Shown {
        Shown {
            article,
            how: Use::Own,
        }
    }
}

/// The article that stands for this one in lists, which has the states of the user. An unknown ID
/// stands for itself.
pub(super) fn lead(conn: &Connection, article: Uuid) -> rusqlite::Result<Uuid> {
    let lead = conn
        .prepare_cached("SELECT ifnull(lead_id, id) FROM article WHERE id = ?1")?
        .query_row([Id(article)], |row| row.get(0))
        .optional()?;
    Ok(lead.map_or(article, |Id(lead)| lead))
}

/// The article whose content is shown for a lead.
pub(super) fn shown(conn: &Connection, lead: Uuid) -> rusqlite::Result<Uuid> {
    conn.prepare_cached("SELECT ifnull(shown_id, id) FROM article WHERE id = ?1")?
        .query_row([Id(lead)], |row| Ok(row.get::<_, Id>(0)?.0))
}

/// All articles of a group, oldest first, so the lead is the first one.
pub(super) fn members(conn: &Connection, lead: Uuid) -> rusqlite::Result<Vec<Uuid>> {
    conn.prepare_cached(
        "SELECT id FROM article WHERE id = ?1 OR lead_id = ?1
         ORDER BY lead_id IS NOT NULL, first_seen, id",
    )?
    .query_map([Id(lead)], |row| Ok(row.get::<_, Id>(0)?.0))?
    .collect()
}

/// Chooses whose content a group shows: the first of these that there is, and the oldest of several.
/// 1. an article from the site of the story, with the full text or a loaded page;
/// 2. any article with a loaded page, for the page alone;
/// 3. one from the site of the story, with an excerpt;
/// 4. the lead.
///
/// `None` for an article without a group.
pub(super) fn choose(conn: &Connection, members: &[Uuid]) -> rusqlite::Result<Option<Shown>> {
    let ([lead, _, ..], Some(key)) = (members, key_of(conn, members)?) else {
        return Ok(match members {
            [lead, _, ..] => Some(Shown {
                article: *lead,
                how: Use::Excerpt,
            }),
            _ => None,
        });
    };
    let mut best = (4, *lead);
    for member in members {
        let rank = rank(conn, *member, &key)?;
        if rank < best.0 {
            best = (rank, *member);
        }
    }
    Ok(Some(Shown {
        article: best.1,
        how: how(best.0),
    }))
}

/// Like `choose`, for the article that was chosen when the group last changed.
pub(super) fn stored_choice(conn: &Connection, lead: Uuid) -> rusqlite::Result<Shown> {
    let article = shown(conn, lead)?;
    let key = key_of(conn, &[article, lead])?.unwrap_or_default();
    Ok(Shown {
        article,
        how: how(rank(conn, article, &key)?),
    })
}

fn how(rank: u8) -> Use {
    match rank {
        1 | 3 => Use::Own,
        2 => Use::PageAlone,
        _ => Use::Excerpt,
    }
}

/// The place of an article in the list of `choose`. What the feed says about its site or its page
/// never counts, only who answered.
fn rank(conn: &Connection, article: Uuid, key: &str) -> rusqlite::Result<u8> {
    let is_on_site = |url: Option<Url>| url.is_some_and(|url| is_on_site(key, &url));
    let has_page = shows_page(conn, article)? && {
        let origin = page_origin(conn, article)?;
        // An older version of the app did not store where a page came from. The key was made from
        // what is known.
        origin.is_none() || is_on_site(origin)
    };
    let is_own = is_on_site(feed_origin(conn, article)?);
    let is_excerpt = conn
        .prepare_cached(
            "SELECT is_excerpt FROM article_content WHERE article_id = ?1 AND source = ?2",
        )?
        .query_row(params![Id(article), ContentSource::Feed], |row| row.get(0))
        .optional()?
        .unwrap_or(true);
    Ok(match (is_own, has_page) {
        (true, true) => 1,
        (true, false) if !is_excerpt => 1,
        (false, true) => 2,
        (true, false) => 3,
        (false, false) => 4,
    })
}

/// The address of an article's page, if it is stored.
pub(super) fn page_origin(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<Url>> {
    origin(conn, article, ContentSource::Page)
}

/// The site that an article's text from the feed came from, or `None` when that is not known.
fn feed_origin(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<Url>> {
    let stored = origin(conn, article, ContentSource::Feed)?;
    match feeds_of(conn, article)?.first() {
        Some(feed) if stored.is_none() => own_site(conn, *feed),
        _ => Ok(stored),
    }
}

fn origin(
    conn: &Connection,
    article: Uuid,
    source: ContentSource,
) -> rusqlite::Result<Option<Url>> {
    let origin = conn
        .prepare_cached("SELECT origin FROM article_content WHERE article_id = ?1 AND source = ?2")?
        .query_row(params![Id(article), source], |row| or_missing(row, 0))
        .optional()?;
    Ok(origin.flatten().map(|Link(origin)| origin))
}

/// Where the text of a feed came from when that was not stored: its own address. Unknown when that
/// leads to another site.
pub(super) fn own_site(conn: &Connection, feed: Uuid) -> rusqlite::Result<Option<Url>> {
    let has_moved = conn
        .prepare_cached("SELECT 1 FROM fetch_state WHERE feed_id = ?1 AND moved_to IS NOT NULL")?
        .exists([Id(feed)])?;
    match has_moved {
        true => Ok(None),
        false => address(conn, feed),
    }
}

/// The key that the articles of a group share. One whose link just changed has none.
fn key_of(conn: &Connection, members: &[Uuid]) -> rusqlite::Result<Option<String>> {
    for member in members {
        let key = page_key(conn, *member)?;
        if key.is_some() {
            return Ok(key);
        }
    }
    Ok(None)
}

/// `None` until it was worked out, and empty when the article never joins others.
fn page_key(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<String>> {
    conn.prepare_cached("SELECT page_key FROM article WHERE id = ?1")?
        .query_row([Id(article)], |row| or_missing(row, 0))
}

fn set_key(tx: &Transaction, article: Uuid, key: Option<&str>) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE article SET page_key = ?2 WHERE id = ?1")?
        .execute(params![Id(article), key])?;
    Ok(())
}

/// Makes `place` or `backlog` work out again where an article leads.
pub(super) fn forget_key(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    set_key(tx, article, None)
}

/// Where the link of an article leads, as compared between feeds. The newest item has the link that
/// the feed uses now.
pub(super) fn link(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<String>> {
    let link = conn
        .prepare_cached("SELECT link FROM item WHERE article_id = ?1 ORDER BY id DESC LIMIT 1")?
        .query_row([Id(article)], |row| or_missing(row, 0))
        .optional()?;
    Ok(link.flatten().and_then(|Link(link)| story_key(&link)))
}

/// Where the page of an article is, when the article is shown with it. The page may name another
/// address on its own site.
fn page(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<String>> {
    if !shows_page(conn, article)? {
        return Ok(None);
    }
    let address = page_origin(conn, article)?;
    let page = metadata(conn, article, ContentSource::Page)?;
    // Checked against the address of the page when it was loaded, also when that was not stored.
    let canonical = page
        .and_then(|(_, page)| value(&page.canonical).cloned())
        .filter(|link| !is_home(link))
        .filter(|link| {
            address
                .as_ref()
                .is_none_or(|address| same_site(link, address))
        });
    Ok(canonical.or(address).as_ref().and_then(story_key))
}

/// Puts up to `limit` articles in their groups that an older version of the app saved, or whose link
/// changed just before a crash. True while more are left.
pub(super) fn backlog(conn: &mut Connection, limit: u32) -> Result<bool, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let waiting = |limit: u32| -> rusqlite::Result<Vec<Uuid>> {
        tx.prepare_cached("SELECT id FROM article WHERE page_key IS NULL LIMIT ?1")?
            .query_map([limit], |row| Ok(row.get::<_, Id>(0)?.0))?
            .collect()
    };
    for article in waiting(limit)? {
        match feeds_of(&tx, article)?.first() {
            Some(feed) => place(&tx, *feed, &[article])?,
            None => set_key(&tx, article, Some(""))?,
        }
    }
    let is_left = !waiting(1)?.is_empty();
    tx.commit()?;
    Ok(is_left)
}

/// Puts articles of one feed in their groups. Called once after a whole document is saved, with each
/// of its articles that is stored, changed or not, and after a page is saved, with its article.
pub(super) fn place(tx: &Transaction, feed: Uuid, articles: &[Uuid]) -> Result<(), StoreError> {
    let mut places = BTreeSet::new();
    let mut changed = BTreeSet::new();
    for article in articles {
        match page_key(tx, *article)? {
            Some(key) => {
                places.insert((feed, key));
            }
            None => places.extend(find_key(tx, *article, feed, &mut changed)?),
        }
    }
    for (feed, key) in &places {
        if !key.is_empty() {
            settle(tx, *feed, key, &mut changed)?;
        }
    }
    for article in &changed {
        update_lists(tx, *article)?;
    }
    for article in changed {
        search::index(tx, article)?;
    }
    Ok(())
}

/// Works out the key of an article. Gives it, and those of others that go with it, each with its
/// feed.
///
/// When the key of an article in a group changes, the others go with it only if somebody who can know
/// says that they lead there too. Otherwise a hostile feed could edit its link, or redirect it, from
/// the story of one newspaper to that of another, and one of the two would disappear below the other.
/// It then leaves alone.
fn find_key(
    tx: &Transaction,
    article: Uuid,
    feed: Uuid,
    changed: &mut BTreeSet<Uuid>,
) -> rusqlite::Result<Vec<(Uuid, String)>> {
    let link = link(tx, article)?;
    let page = page(tx, article)?;
    let is_page = page.is_some();
    let key = page.or_else(|| link.clone()).unwrap_or_default();
    let group = members(tx, lead(tx, article)?)?;
    let others: Vec<_> = group.iter().filter(|other| **other != article).collect();
    let old = key_of(tx, &group)?;
    set_key(tx, article, Some(&key))?;
    let mut found = vec![(feed, key.clone())];
    if others.is_empty() || old.as_ref() == Some(&key) {
        return Ok(found);
    }

    // The site of the story moved it.
    let origin = feed_origin(tx, article)?;
    let is_own = |key: &str| {
        origin
            .as_ref()
            .is_some_and(|origin| is_on_site(key, origin))
    };
    let has_moved = is_own(&key) && old.is_some_and(|old| is_own(&old));
    let mut leaving = vec![article];
    for &&other in &others {
        // Core followed the link that both have.
        let is_followed =
            is_page && self::link(tx, other)? == link && self::page(tx, other)?.is_none();
        let Some(&its_feed) = feeds_of(tx, other)?.first() else {
            continue;
        };
        if !key.is_empty() && (has_moved || is_followed) && !has_another(tx, its_feed, &key)? {
            set_key(tx, other, Some(&key))?;
            found.push((its_feed, key.clone()));
            leaving.push(other);
        }
    }
    if leaving.len() == group.len() {
        changed.insert(group[0]);
    } else {
        for article in leaving {
            leave(tx, article, changed)?;
        }
    }
    Ok(found)
}

/// Whether a feed has an article with this key.
fn has_another(conn: &Connection, feed: Uuid, key: &str) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT 1 FROM article JOIN item ON article_id = article.id
         WHERE page_key = ?1 AND feed_id = ?2",
    )?
    .exists(params![key, Id(feed)])
}

/// Joins the article of a feed with this key with those of other feeds. A feed that has several does
/// not know which one the page is, such as a podcast whose episodes all have one link, so all of them
/// stand alone.
fn settle(
    tx: &Transaction,
    feed: Uuid,
    key: &str,
    changed: &mut BTreeSet<Uuid>,
) -> rusqlite::Result<()> {
    struct Found {
        article: Uuid,
        feed: Uuid,
        lead: Uuid,
        is_grouped: bool,
    }
    // Oldest first.
    let found: Vec<_> = tx
        .prepare_cached(
            "SELECT DISTINCT article.id, feed_id, ifnull(lead_id, article.id),
                 lead_id IS NOT NULL
                     OR EXISTS (SELECT 1 FROM article AS member WHERE member.lead_id = article.id)
             FROM article JOIN item ON article_id = article.id
             WHERE page_key = ?1
             ORDER BY first_seen, article.id",
        )?
        .query_map([key], |row| {
            Ok(Found {
                article: row.get::<_, Id>(0)?.0,
                feed: row.get::<_, Id>(1)?.0,
                lead: row.get::<_, Id>(2)?.0,
                is_grouped: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut counts = BTreeMap::new();
    for one in &found {
        *counts.entry(one.feed).or_insert(0) += 1;
    }
    if counts.get(&feed).is_some_and(|count| *count > 1) {
        for one in found
            .iter()
            .filter(|one| one.feed == feed && one.is_grouped)
        {
            leave(tx, one.article, changed)?;
        }
        return Ok(());
    }
    let alike: Vec<_> = found.iter().filter(|one| counts[&one.feed] == 1).collect();
    let Some(oldest) = alike.first().map(|one| one.article) else {
        return Ok(());
    };
    let former: BTreeSet<_> = alike.iter().map(|one| one.lead).collect();
    if former.len() > 1 || !former.contains(&oldest) {
        join(tx, oldest, &former, changed)?;
    }
    Ok(())
}

/// Makes one group of several, each named by its lead.
fn join(
    tx: &Transaction,
    lead: Uuid,
    former: &BTreeSet<Uuid>,
    changed: &mut BTreeSet<Uuid>,
) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE article SET lead_id = NULL WHERE id = ?1")?
        .execute([Id(lead)])?;
    for &other in former.iter().filter(|other| **other != lead) {
        tx.prepare_cached(
            "UPDATE article SET lead_id = ?1, shown_id = NULL
             WHERE (id = ?2 OR lead_id = ?2) AND id <> ?1",
        )?
        .execute([Id(lead), Id(other)])?;
        states::give(tx, other, lead)?;
        home::copy_picks(tx, other, lead)?;
        home::forget_picks(tx, other)?;
        changed.insert(other);
    }
    changed.insert(lead);
    Ok(())
}

/// Takes an article out of its group, with a copy of the states. When it was the lead, the next
/// oldest one becomes it.
fn leave(tx: &Transaction, article: Uuid, changed: &mut BTreeSet<Uuid>) -> rusqlite::Result<()> {
    let old = lead(tx, article)?;
    changed.insert(article);
    if old != article {
        tx.prepare_cached("UPDATE article SET lead_id = NULL WHERE id = ?1")?
            .execute([Id(article)])?;
        states::copy(tx, old, article, &[article])?;
        changed.insert(old);
        return Ok(());
    }
    let group = members(tx, old)?;
    let Some(&next) = group.get(1) else {
        return Ok(());
    };
    tx.prepare_cached("UPDATE article SET lead_id = iif(id = ?2, NULL, ?2) WHERE lead_id = ?1")?
        .execute([Id(old), Id(next)])?;
    states::copy(tx, old, next, &group[1..])?;
    home::copy_picks(tx, old, next)?;
    changed.insert(next);
    Ok(())
}
