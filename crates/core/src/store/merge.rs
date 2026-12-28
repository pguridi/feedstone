//! Groups of articles that lead to the same page.
//!
//! Each feed keeps its own article. All articles of a group have the same `page_key`, and no two are
//! of one feed. The oldest one is the lead: lists show only leads, and the states of the user belong
//! to them.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::articles::{ContentSource, feed_of, metadata, shows_page, update_lists};
use super::feeds::address;
use super::{Id, Link, StoreError, home, or_missing, search, states};
use crate::extract::metadata::{Metadata, is_home, is_on_site, same_site, story_key, value};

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
/// An article without a group is shown as its feed gives it. `members` are those of the lead.
pub(super) fn choose(conn: &Connection, lead: Uuid, members: &[Uuid]) -> rusqlite::Result<Shown> {
    if members.len() < 2 {
        return Ok(Shown::alone(lead));
    }
    let mut best = (4, lead);
    if let Some(key) = key_of(conn, members)? {
        for member in members {
            let rank = rank(conn, *member, &key)?;
            if rank < best.0 {
                best = (rank, *member);
            }
        }
    }
    Ok(Shown {
        article: best.1,
        how: how(best.0),
    })
}

/// What `choose` gave when the lists were last written, so that an article opens as its card shows
/// it. How it may be shown is still checked again.
pub(super) fn stored_choice(
    conn: &Connection,
    lead: Uuid,
    members: &[Uuid],
) -> rusqlite::Result<Shown> {
    if members.len() < 2 {
        return Ok(Shown::alone(lead));
    }
    let article = shown(conn, lead)?;
    let rank = match key_of(conn, members)? {
        Some(key) => rank(conn, article, &key)?,
        None => 4,
    };
    Ok(Shown {
        article,
        how: how(rank),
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
    let has_page = page_address(conn, article)?.is_some_and(|address| is_on_site(key, &address));
    let is_own = is_from_site(conn, article, key)?;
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

/// The address of the page that an article is shown with. `None` when that was loaded for another link
/// than the entry has now: the page then says nothing about where this one leads.
pub(super) fn page_address(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<Url>> {
    Ok(followed_page(conn, article)?.map(|(address, _)| address))
}

fn followed_page(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<(Url, Metadata)>> {
    if !shows_page(conn, article)? {
        return Ok(None);
    }
    let Some((loaded_for, page)) = metadata(conn, article, ContentSource::Page)? else {
        return Ok(None);
    };
    let followed = loaded_for.link();
    if followed.as_ref().and_then(story_key) != link(conn, article)? {
        return Ok(None);
    }
    // An older version of the app did not store where a page came from.
    let address = origin(conn, article, ContentSource::Page)?.or(followed);
    Ok(address.map(|address| (address, page)))
}

/// Whether the feed's text of an article came from the site of the page with this key.
fn is_from_site(conn: &Connection, article: Uuid, key: &str) -> rusqlite::Result<bool> {
    let stored = origin(conn, article, ContentSource::Feed)?;
    let origin = match feed_of(conn, article)? {
        Some(feed) => origin_or_own(conn, feed, stored)?,
        None => stored,
    };
    Ok(origin.is_some_and(|origin| is_on_site(key, &origin)))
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

/// The site that a text of a feed came from. When that was not stored, it is the feed's own address,
/// or unknown when that leads to another site.
pub(super) fn origin_or_own(
    conn: &Connection,
    feed: Uuid,
    stored: Option<Url>,
) -> rusqlite::Result<Option<Url>> {
    if stored.is_some() {
        return Ok(stored);
    }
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

/// Where the page of an article is, when its link led there. The page may name another address on its
/// own site.
fn page(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<String>> {
    let Some((address, page)) = followed_page(conn, article)? else {
        return Ok(None);
    };
    let canonical = value(&page.canonical)
        .filter(|link| !is_home(link))
        .filter(|link| same_site(link, &address));
    Ok(story_key(canonical.unwrap_or(&address)))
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
        match feed_of(&tx, article)? {
            Some(feed) => place(&tx, feed, &[article])?,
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
    place_moved(tx, feed, articles, &BTreeSet::new())
}

/// `place` with the articles that an edit made lead elsewhere. Such a one does not close the story
/// that it joins, unless the story is of its own site. Otherwise a hostile feed could move an entry
/// that the user finished from story to story, and all of them would be done.
pub(super) fn place_moved(
    tx: &Transaction,
    feed: Uuid,
    articles: &[Uuid],
    moved: &BTreeSet<Uuid>,
) -> Result<(), StoreError> {
    let changed = group(tx, feed, articles, moved)?;
    update_lists(tx, &changed)?;
    for article in changed {
        search::index(tx, article)?;
    }
    Ok(())
}

/// `place` without what follows from it. Gives each article that joined or left a group, and each
/// lead whose group or key changed.
fn group(
    tx: &Transaction,
    feed: Uuid,
    articles: &[Uuid],
    moved: &BTreeSet<Uuid>,
) -> rusqlite::Result<BTreeSet<Uuid>> {
    let mut places = BTreeSet::new();
    let mut changed = BTreeSet::new();
    for article in articles {
        match page_key(tx, *article)? {
            // Nearly all of a refresh, so nothing more is read for it.
            Some(key) if key.is_empty() || is_alone(tx, *article, &key)? => {}
            Some(key) => {
                places.insert((feed, key));
            }
            None => places.extend(find_key(tx, *article, feed, &mut changed)?),
        }
    }
    for (feed, key) in &places {
        if !key.is_empty() {
            settle(tx, *feed, key, moved, &mut changed)?;
        }
    }
    Ok(changed)
}

/// Whether no other article leads to the same page, and none stands for this one.
fn is_alone(conn: &Connection, article: Uuid, key: &str) -> rusqlite::Result<bool> {
    let has_company = conn
        .prepare_cached(
            "SELECT 1 FROM article
             WHERE (page_key = ?2 AND id <> ?1) OR (id = ?1 AND lead_id IS NOT NULL)",
        )?
        .exists(params![Id(article), key])?;
    Ok(!has_company)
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
    let has_moved = match &old {
        Some(old) => is_from_site(tx, article, &key)? && is_from_site(tx, article, old)?,
        None => false,
    };
    let mut leaving = vec![article];
    for &&other in &others {
        // Core followed the link that both have.
        let is_followed =
            is_page && self::link(tx, other)? == link && self::page(tx, other)?.is_none();
        let Some(its_feed) = feed_of(tx, other)? else {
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
        // `CROSS JOIN`, or SQLite would read all items of the feed.
        "SELECT 1 FROM article CROSS JOIN item ON article_id = article.id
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
    moved: &BTreeSet<Uuid>,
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
        for one in alike.iter().filter(|one| !one.is_grouped) {
            if moved.contains(&one.article) && !is_from_site(tx, one.article, key)? {
                states::reopen(tx, one.article)?;
            }
        }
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
        states::copy(tx, old, article)?;
        changed.insert(old);
        return Ok(());
    }
    let group = members(tx, old)?;
    let Some(&next) = group.get(1) else {
        return Ok(());
    };
    tx.prepare_cached("UPDATE article SET lead_id = iif(id = ?2, NULL, ?2) WHERE lead_id = ?1")?
        .execute([Id(old), Id(next)])?;
    states::copy(tx, old, next)?;
    home::copy_picks(tx, old, next)?;
    changed.insert(next);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::articles::feeds_of;
    use super::super::{Store, Time};
    use super::*;

    /// Adds an article with one item, both with this number as their ID.
    fn add(tx: &Transaction, feed: Uuid, number: u128, link: &str) -> Uuid {
        let id = Uuid::from_u128(number);
        let seen =
            Time(jiff::Timestamp::UNIX_EPOCH + jiff::SignedDuration::from_secs(number as i64));
        tx.execute(
            "INSERT INTO article (id, first_seen, sort_date) VALUES (?1, ?2, ?2)",
            params![Id(id), seen],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO item (id, feed_id, item_key, article_id, link, fingerprint)
             VALUES (?4, ?2, 'one', ?1, ?3, 0)",
            params![Id(id), Id(feed), link, number as i64],
        )
        .unwrap();
        id
    }

    /// Search indexes these again, and finds a story by the names of all its feeds.
    #[test]
    fn whatever_changes_with_a_group_is_told() {
        let folder = std::env::temp_dir().join(format!("feedstone-{}", Uuid::now_v7()));
        std::fs::create_dir(&folder).unwrap();
        let store = Store::open(&folder.join("test.db")).unwrap();
        let feeds = ["a", "b", "c"].map(|name| {
            let link = Url::parse(&format!("https://{name}.example/feed")).unwrap();
            store.add_feed(&link, name, None).unwrap()
        });
        {
            let mut conn = store.conn();
            let tx = conn.transaction().unwrap();
            let story = "https://news.example/story";
            let [first, second, third] =
                [0, 1, 2].map(|n| add(&tx, feeds[n], n as u128 + 1, story));
            let place =
                |n: usize, article| group(&tx, feeds[n], &[article], &BTreeSet::new()).unwrap();
            let nothing = BTreeSet::new();
            assert_eq!(place(1, second), nothing, "alone");
            assert_eq!(place(2, third), BTreeSet::from([second, third]));
            assert_eq!(feeds_of(&tx, second).unwrap(), [feeds[1], feeds[2]]);
            // An older one becomes the lead.
            assert_eq!(place(0, first), BTreeSet::from([first, second]));
            assert_eq!(feeds_of(&tx, first).unwrap(), feeds);
            assert_eq!(feeds_of(&tx, third).unwrap(), [feeds[2]]);
            assert_eq!(place(0, first), nothing, "again");

            let other = "UPDATE item SET link = 'https://news.example/other' WHERE article_id = ?1";
            tx.execute(other, [Id(first)]).unwrap();
            forget_key(&tx, first).unwrap();
            assert_eq!(place(0, first), BTreeSet::from([first, second]));
            assert_eq!(feeds_of(&tx, first).unwrap(), [feeds[0]]);
            assert_eq!(feeds_of(&tx, second).unwrap(), [feeds[1], feeds[2]]);
        }
        drop(store);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
