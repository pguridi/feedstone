//! Groups of articles that lead to the same page.
//!
//! Each feed keeps its own article. All articles of a group have the same `page_key`, and no two are
//! of one feed. The oldest one is the lead: lists show only leads, and the states of the user belong
//! to them.
//!
//! What the user did stays with the story. An article that leaves it takes nothing along, and what it
//! brings into another one is up to `may_finish`. Otherwise a hostile feed could move an entry from
//! story to story, and each of them would be done.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::address::is_followed;
use super::articles::{
    ContentSource, feed_of, is_much_shorter, is_saved, leads_to_page, metadata, shows_page,
    text_length, update_lists, versions,
};
use super::feeds::address;
use super::{
    Id, Link, StoreError, collect_readable, home, or_missing, positions, readable, search, states,
};
use crate::extract::metadata::{
    Metadata, has_own_fragment, has_owner, is_home, is_on_site, page_key, same_owner, same_page,
    story_key, value,
};
use crate::extract::words::MIN_SENTENCE;
use crate::sources::is_service;

/// How the content of an article is shown, alone or for its group. Whoever may be false never has the
/// last word: any feed can link to a newspaper's article and give another text for it. So what a feed
/// and a page say is combined only when both are of one site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Use {
    /// What its feed says and, once that is loaded, its page on the same site.
    Own,
    /// Only what its page says, which core loaded from another site than the feed. It stays when the
    /// entry leads elsewhere, until another page is loaded: nothing of the entry stands beside it.
    PageAlone,
    /// Only what its feed says, because its page is on another site and has hardly any words, or the
    /// entry has sound, which would stand under the name of that site, or may be another story by now.
    FeedAlone,
    /// The same for a story on another site, as an excerpt whatever the feed says about that.
    Excerpt,
}

impl Use {
    pub fn has_feed(self) -> bool {
        match self {
            Use::Own | Use::FeedAlone | Use::Excerpt => true,
            Use::PageAlone => false,
        }
    }

    /// Whether the page counts, if there is one.
    pub fn has_page(self) -> bool {
        match self {
            Use::Own | Use::PageAlone => true,
            Use::FeedAlone | Use::Excerpt => false,
        }
    }
}

/// The article of a group whose content is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shown {
    pub article: Uuid,
    pub how: Use,
}

impl Shown {
    /// For an article without the others of its group.
    pub fn alone(conn: &Connection, article: Uuid) -> rusqlite::Result<Shown> {
        let Some((entry, loaded_for)) = versions(conn, article)? else {
            return Ok(Shown {
                article,
                how: Use::Own,
            });
        };
        let how = match page_origin(conn, article)? {
            Some(address) if is_from_site(conn, article, &page_key(&address))? => Use::Own,
            Some(_)
                if entry.keeps_page_of(&loaded_for)
                    && !goes_before_page(conn, article)?
                    && has_words(conn, article)? =>
            {
                Use::PageAlone
            }
            // Also when nobody knows whose page it is.
            _ => Use::FeedAlone,
        };
        Ok(Shown { article, how })
    }
}

/// Whether the page at this address may be shown for an entry that stands alone. Beside sound only one
/// of its own site may, because the sound would stand under the name of the other.
pub(super) fn may_show_page(
    conn: &Connection,
    article: Uuid,
    address: &Url,
) -> rusqlite::Result<bool> {
    Ok(!goes_before_page(conn, article)? || is_from_site(conn, article, &page_key(address))?)
}

/// Whether an entry that stands alone shows its own words, for its sound, and not its page on another site.
/// What the user saved stays as they saw it.
fn goes_before_page(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    let (has_sound, showed_sound) = (has_sound(conn, article)?, showed_sound(conn, article)?);
    // The rest takes longer.
    Ok(
        match has_sound != showed_sound && is_saved_as_shown(conn, article)? {
            true => showed_sound,
            false => has_sound,
        },
    )
}

/// Whether the entry of an article has an episode, shown or not.
fn has_sound(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    let audio = newest_address(
        conn,
        article,
        "SELECT audio FROM item WHERE article_id = ?1 ORDER BY id DESC LIMIT 1",
    )?;
    Ok(audio.is_some())
}

/// What `note_sound` stored. It counts only for a saved story that shows this article.
fn showed_sound(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    conn.prepare_cached("SELECT shows_sound FROM article WHERE id = ?1")?
        .query_row([Id(article)], |row| row.get(0))
}

/// Whether the user saved a story that shows this article.
fn is_saved_as_shown(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    // Nothing tells whether a story is saved whose lead does not exist, as after damage.
    Ok(shown(conn, lead(conn, article)?)? == article
        && is_saved(conn, article).optional()?.unwrap_or(false))
}

/// Whether a saved story keeps the words of this article with its sound, so that no page of another site
/// takes their place. Also when the feed took the sound away since.
pub(super) fn keeps_sound(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    Ok(showed_sound(conn, article)? && is_saved_as_shown(conn, article)?)
}

/// Whether what is shown of an article depends on a sound: one that it has, or kept.
fn is_heard(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    Ok(has_sound(conn, article)? || keeps_sound(conn, article)?)
}

/// Stores whether a story shows its article with the sound. Called whenever that may have changed.
pub(super) fn note_sound(tx: &Transaction, shown: &Shown) -> rusqlite::Result<()> {
    let shows_sound = shown.how.has_feed() && is_heard(tx, shown.article)?;
    tx.prepare_cached("UPDATE article SET shows_sound = ?2 WHERE id = ?1 AND shows_sound <> ?2")?
        .execute(params![Id(shown.article), shows_sound])?;
    Ok(())
}

/// How the article that a saved story shows would be shown alone, for `not_saved`. `None` when saving
/// changes nothing about a sound.
pub(super) fn before_not_saved(conn: &Connection, lead: Uuid) -> rusqlite::Result<Option<Shown>> {
    let article = shown(conn, lead)?;
    match is_heard(conn, article)? {
        true => Shown::alone(conn, article).map(Some),
        false => Ok(None),
    }
}

/// Writes the lists of a story that is not saved any more, which may show a sound again, or a page.
pub(super) fn not_saved(tx: &Transaction, lead: Uuid, before: Shown) -> Result<(), StoreError> {
    let mut changed = BTreeSet::from([lead]);
    update_lists(tx, &changed)?;
    // A page that is not shown any more does not tell where the article leads. At once, because the user
    // may save the story again.
    if Shown::alone(tx, before.article)? != before
        && let Some(feed) = feed_of(tx, before.article)?
    {
        edited(tx, before.article)?;
        changed.append(&mut place(tx, feed, &[before.article])?);
    }
    search::index_all(tx, &changed)
}

/// The article that stands for this one in lists, which has the states of the user. An unknown ID
/// stands for itself, and so does an article whose lead does not exist, as after damage.
pub(super) fn lead(conn: &Connection, article: Uuid) -> rusqlite::Result<Uuid> {
    let lead = conn
        .prepare_cached(
            "SELECT ifnull((SELECT id FROM article AS lead WHERE lead.id = article.lead_id), id)
             FROM article WHERE id = ?1",
        )?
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
    let mut statement = conn.prepare_cached(
        "SELECT id FROM article WHERE id = ?1 OR lead_id = ?1
         ORDER BY lead_id IS NOT NULL, first_seen, id",
    )?;
    let members = statement.query_map([Id(lead)], |row| Ok(row.get::<_, Id>(0)?.0))?;
    Ok(collect_readable(members)?.0)
}

/// The place of a page that is shown alone, in the list of `choose`.
const PAGE: u8 = 2;
/// The last place there.
const LEAD: u8 = 5;

/// Chooses whose content a group shows: the first of these that there is, and the oldest of several.
/// 1. an article from the site of the story, with the full text or a loaded page;
/// 2. any article with a loaded page that has words, for the page alone;
/// 3. one from the site of the story, with an excerpt;
/// 4. one that a service such as Medium wrote, because no page may come, and the lead can be empty;
/// 5. the lead.
///
/// What a saved story shows now stays, unless the text that would come first is not much shorter. It is of
/// the site of the story too, so no other feed can use that. The words of another site give way to a page,
/// which the user waits for, but not when they stand with their sound.
///
/// An article without a group is shown as in `Shown::alone`. `members` are those of the lead.
pub(super) fn choose(conn: &Connection, lead: Uuid, members: &[Uuid]) -> rusqlite::Result<Shown> {
    if members.len() < 2 {
        return Shown::alone(conn, lead);
    }
    let now = shown(conn, lead)?;
    let is_kept = members.contains(&now) && is_saved(conn, lead)?;
    let mut best = (LEAD, if is_kept { now } else { lead });
    if let Some(key) = key_of(conn, members)? {
        let keeps_sound = is_kept && keeps_sound(conn, now)?;
        let mut rank_now = LEAD;
        for member in members {
            let rank = rank(conn, *member, &key)?;
            if *member == now {
                rank_now = rank;
            }
            if rank < best.0 && !(rank == PAGE && keeps_sound) {
                best = (rank, *member);
            }
        }
        if best.1 != now
            && is_kept
            && (rank_now <= PAGE || keeps_sound)
            && is_much_shorter(
                shown_length(conn, best.1, best.0)?,
                shown_length(conn, now, rank_now)?,
            )
        {
            best = (rank_now, now);
        }
    }
    Ok(Shown {
        article: best.1,
        how: how(conn, best.1, best.0)?,
    })
}

/// How long the text is that an article of this rank shows.
fn shown_length(conn: &Connection, article: Uuid, rank: u8) -> rusqlite::Result<usize> {
    let of_page = || text_length(conn, article, ContentSource::Page);
    let how = how(conn, article, rank)?;
    if how == Use::PageAlone {
        return of_page();
    }
    let of_feed = text_length(conn, article, ContentSource::Feed)?;
    Ok(match how.has_page() && shows_page(conn, article)? {
        true => of_feed.max(of_page()?),
        false => of_feed,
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
        return Shown::alone(conn, lead);
    }
    let article = shown(conn, lead)?;
    let rank = match key_of(conn, members)? {
        Some(key) => rank(conn, article, &key)?,
        None => LEAD,
    };
    Ok(Shown {
        article,
        how: how(conn, article, rank)?,
    })
}

fn how(conn: &Connection, article: Uuid, rank: u8) -> rusqlite::Result<Use> {
    Ok(match rank {
        1 | 3 => match Shown::alone(conn, article)?.how {
            Use::Own => Use::Own,
            // The feed is of the site of the story, so a page elsewhere is not the story.
            _ => Use::FeedAlone,
        },
        PAGE => Use::PageAlone,
        _ => Use::Excerpt,
    })
}

/// The most feeds that are asked for a comment on one story. Each costs a comparison with the whole page
/// whenever the article is opened.
const MAX_COMMENTERS: usize = 10;

/// The articles whose feed may comment on what is shown for a lead, each with the site that its text came
/// from. That is another one than the site of the story. When nobody knows the site, or its owner on a
/// shared host, the words have no name to stand under. The oldest of a followed feed is first. Those of
/// removed feeds come after them in a saved article, which was saved with these words, and are silent in
/// any other that a followed feed has.
pub(super) fn commenters(
    conn: &Connection,
    lead: Uuid,
    shown: &Shown,
    is_saved: bool,
) -> rusqlite::Result<Vec<(Uuid, Url)>> {
    let members = members(conn, lead)?;
    let key = match members.len() {
        1 if shown.how == Use::PageAlone => page_origin(conn, lead)?.as_ref().map(page_key),
        1 => None,
        _ => key_of(conn, &members)?,
    };
    let Some(key) = key else {
        return Ok(vec![]);
    };
    let (mut speaking, mut removed) = (vec![], vec![]);
    for member in &members {
        match feed_of(conn, *member)? {
            Some(feed) if is_followed(conn, feed)? => speaking.push(*member),
            _ => removed.push(*member),
        }
    }
    if speaking.is_empty() || is_saved {
        speaking.extend(removed);
    }
    let mut commenters = vec![];
    for member in speaking {
        if let Some(site) = feed_origin(conn, member)?
            && has_owner(&site)
            && !is_on_site(&key, &site)
            // One that leads elsewhere, or may by now, speaks about another page than the one shown.
            && (members.len() == 1 || !place_of(conn, member)?.is_waiting)
            && !has_left_its_page(conn, member)?
        {
            commenters.push((member, site));
        }
        if commenters.len() == MAX_COMMENTERS {
            break;
        }
    }
    Ok(commenters)
}

/// The place of an article in the list of `choose`. What the feed says about its site or its page
/// never counts, only who answered.
fn rank(conn: &Connection, article: Uuid, key: &str) -> rusqlite::Result<u8> {
    let has_page =
        followed_page(conn, article)?.is_some_and(|(address, _)| is_on_site(key, &address));
    let origin = feed_origin(conn, article)?;
    let is_own = origin.as_ref().is_some_and(|site| is_on_site(key, site));
    let is_excerpt = is_excerpt(conn, article)?;
    Ok(match (is_own, has_page) {
        (true, true) => 1,
        (true, false) if !is_excerpt => 1,
        (false, true) if has_words(conn, article)? && !keeps_sound(conn, article)? => PAGE,
        (true, false) => 3,
        (false, _) if origin.is_some_and(|site| is_service(&site, key)) => 4,
        (false, _) => LEAD,
    })
}

/// Whether the feed of an article gives no whole text.
fn is_excerpt(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    let is_excerpt = conn
        .prepare_cached(
            "SELECT is_excerpt FROM article_content WHERE article_id = ?1 AND source = ?2",
        )?
        .query_row(params![Id(article), ContentSource::Feed], |row| row.get(0))
        .optional()?;
    Ok(is_excerpt.unwrap_or(true))
}

/// The page that tells where an article leads, and its address. `None` when that was loaded for another
/// link than the entry has now, unless it is still shown: the article then stays in its story.
fn followed_page(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<(Url, Metadata)>> {
    let Some((loaded_for, page)) = metadata(conn, article, ContentSource::Page)? else {
        return Ok(None);
    };
    // Asked last, because it takes longer.
    let is_alone = || Shown::alone(conn, article).map(|shown| shown.how == Use::PageAlone);
    // While an edit is saved, the link is still the old one, so the page may not be shown with it.
    // The links themselves, because that to a first page has no key. What a script shows for a
    // fragment is not the page that core loaded.
    let is_followed = match (loaded_for.link(), link(conn, article)?) {
        (Some(followed), Some(link)) if same_page(&followed, &link) => {
            (!has_own_fragment(&link) || holds_saved_text(conn, article)?)
                && (shows_page(conn, article)? || is_alone()?)
        }
        // The page of a saved article counts as loaded for each edit.
        (Some(_), _) => leads_to_page(conn, article)? || is_alone()?,
        _ => false,
    };
    if !is_followed {
        return Ok(None);
    }
    Ok(page_origin(conn, article)?.map(|address| (address, page)))
}

/// Whether a saved story of several feeds shows the text of this article: its page, its words with their
/// sound, or a whole text that the site of the story gave in its feed. It would leave with the article.
fn holds_saved_text(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    let lead = lead(conn, article)?;
    Ok(members(conn, lead)?.len() > 1
        && shown(conn, lead)? == article
        && (text_length(conn, article, ContentSource::Page)? > 0
            || keeps_sound(conn, article)?
            || !is_excerpt(conn, article)?
                && is_from_site(conn, article, &place_of(conn, article)?.key)?)
        && is_saved(conn, article)?)
}

/// Whether an edit led an article away from the page that it is still shown with. Asks the links
/// themselves, because the page of a saved article counts as loaded for each edit.
fn has_left_its_page(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    let page = metadata(conn, article, ContentSource::Page)?;
    let Some(followed) = page.and_then(|(loaded_for, _)| loaded_for.link()) else {
        return Ok(false);
    };
    let link = link(conn, article)?;
    Ok(!link.is_some_and(|link| same_page(&followed, &link))
        && Shown::alone(conn, article)?.how == Use::PageAlone)
}

/// Where the page of an article is, whether or not the entry leads there now.
pub(super) fn page_origin(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<Url>> {
    let stored = origin(conn, article, ContentSource::Page)?;
    if stored.is_some() {
        return Ok(stored);
    }
    // An older version of the app did not store it.
    let page = metadata(conn, article, ContentSource::Page)?;
    match page.and_then(|(loaded_for, _)| loaded_for.link()) {
        None if leads_to_page(conn, article)? => link(conn, article),
        followed => Ok(followed),
    }
}

/// Whether the page of an article has enough words to take the place of a feed's text. Of the real pages
/// tried, those with 7 words were "Loading…" and a menu, and the next had 41. As everywhere, fewer than
/// `MIN_SENTENCE` are hardly a sentence. The text itself is not read, because it can be long.
fn has_words(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    let page = metadata(conn, article, ContentSource::Page)?;
    Ok(page.is_some_and(|(_, page)| page.word_count >= MIN_SENTENCE))
}

/// Whether an article may say that no page is loaded for its group. Any feed can say so, and a hostile
/// one would keep the page away that shows how false its text is. So only a feed of the story's own
/// site may, or one that a service wrote: the feed of a publication on Medium with a domain of its own
/// answers from Medium. Alone, that is only about itself.
pub(super) fn may_forbid_pages(
    conn: &Connection,
    article: Uuid,
    members: &[Uuid],
) -> rusqlite::Result<bool> {
    if members.len() < 2 {
        return Ok(true);
    }
    let Some(key) = key_of(conn, members)? else {
        return Ok(false);
    };
    let origin = feed_origin(conn, article)?;
    Ok(origin.is_some_and(|origin| is_on_site(&key, &origin) || is_service(&origin, &key)))
}

/// Whether the feed's text of an article came from the site of the page with this key.
pub(super) fn is_from_site(conn: &Connection, article: Uuid, key: &str) -> rusqlite::Result<bool> {
    let origin = feed_origin(conn, article)?;
    Ok(origin.is_some_and(|origin| is_on_site(key, &origin)))
}

/// Whether this address is surely on another site than the one that the feed's text came from.
pub(super) fn is_from_elsewhere(
    conn: &Connection,
    article: Uuid,
    address: &Url,
) -> rusqlite::Result<bool> {
    let origin = feed_origin(conn, article)?;
    Ok(origin.is_some_and(|origin| !is_on_site(&page_key(address), &origin)))
}

/// The site that the feed's text of an article came from, if that is known.
fn feed_origin(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<Url>> {
    let stored = origin(conn, article, ContentSource::Feed)?;
    match feed_of(conn, article)? {
        Some(feed) => origin_or_own(conn, feed, stored),
        None => Ok(stored),
    }
}

/// The one rule for what "read" and "done" of an article mean for the story with this key: they pass to
/// it only when what the user finished already belonged there. Either the article leads there and no edit
/// changed that, or the feed itself lives on the site of the story. Who answers now is not enough,
/// because any feed can redirect to that of a newspaper. In doubt the story stays open. "Saved" may
/// always stay. Asked before the mark of an edit goes.
///
/// A page that was loaded later shows where the article led all along. Its redirect can have changed
/// since the user finished it, which is accepted, because pages load only for what the user opens.
fn may_finish(conn: &Connection, article: Uuid, key: &str) -> rusqlite::Result<bool> {
    let place = current_place(conn, article)?;
    Ok((place.key == key && !place.is_edited) || lives_on_site(conn, article, key)?)
}

/// Whether the address that the user follows is on the site of the page with this key, and the text
/// came from there too.
fn lives_on_site(conn: &Connection, article: Uuid, key: &str) -> rusqlite::Result<bool> {
    let Some(feed) = feed_of(conn, article)? else {
        return Ok(false);
    };
    let address = address(conn, feed)?;
    Ok(address.is_some_and(|address| is_on_site(key, &address))
        && is_from_site(conn, article, key)?)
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

/// The key that the articles of a group share. One that waits may not lead there any more, so it does
/// not count.
fn key_of(conn: &Connection, members: &[Uuid]) -> rusqlite::Result<Option<String>> {
    for member in members {
        let place = place_of(conn, *member)?;
        if !place.is_waiting {
            return Ok(Some(place.key));
        }
    }
    Ok(None)
}

/// What `page_key` holds: see 009.
///
/// An article that waits is still in its old group, as the user sees it, and what they do there is for
/// that story. So the group alone never tells where it leads.
struct Place {
    /// Empty for an article that never joins others.
    key: String,
    /// The key is that of its group, or from before a change, and has to be worked out again.
    is_waiting: bool,
    /// An edit led the article there, and it joined no story since.
    is_edited: bool,
}

impl Place {
    fn read(stored: &str) -> Place {
        let place = stored.strip_prefix('?');
        let is_waiting = place.is_some();
        let place = place.unwrap_or(stored);
        let key = place.strip_prefix('!');
        Place {
            key: key.unwrap_or(place).to_owned(),
            is_waiting,
            is_edited: key.is_some(),
        }
    }

    fn write(&self, tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
        let waiting = if self.is_waiting { "?" } else { "" };
        let edited = if self.is_edited { "!" } else { "" };
        set_key(tx, article, &format!("{waiting}{edited}{}", self.key))
    }
}

fn place_of(conn: &Connection, article: Uuid) -> rusqlite::Result<Place> {
    let stored: Option<String> = conn
        .prepare_cached("SELECT page_key FROM article WHERE id = ?1")?
        .query_row([Id(article)], |row| or_missing(row, 0))?;
    // Not worked out yet is the same as waiting without a former key.
    Ok(Place::read(stored.as_deref().unwrap_or("?")))
}

/// The same, worked out when it waits for that.
fn current_place(conn: &Connection, article: Uuid) -> rusqlite::Result<Place> {
    let mut place = place_of(conn, article)?;
    if place.is_waiting {
        place.key = find_key(conn, article)?;
    }
    Ok(place)
}

fn set_key(tx: &Transaction, article: Uuid, key: &str) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE article SET page_key = ?2 WHERE id = ?1")?
        .execute(params![Id(article), key])?;
    Ok(())
}

/// Notes that an edit may have changed where an entry leads. `place` then works it out again, or
/// `backlog` when the app is closed before that.
pub(super) fn edited(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    let before = place_of(tx, article)?;
    if !before.is_waiting && before.key == find_key(tx, article)? {
        return Ok(());
    }
    if holds_saved_text(tx, article)? {
        return Ok(());
    }
    let place = Place {
        is_waiting: true,
        is_edited: true,
        key: before.key,
    };
    place.write(tx, article)
}

/// What `page_changed` has to know from before a new page is stored.
pub(super) struct BeforePage {
    /// Whether the entry had left its former page.
    had_left: bool,
    holds_saved_text: bool,
}

impl BeforePage {
    pub fn of(conn: &Connection, article: Uuid) -> rusqlite::Result<BeforePage> {
        Ok(BeforePage {
            had_left: has_left_its_page(conn, article)?,
            holds_saved_text: holds_saved_text(conn, article)?,
        })
    }
}

/// The same for a new page. That is no edit, so an entry that was never edited stays so, unless it had left
/// its former page. One without a key whose feed was removed gets none any more: see `stay_alone`.
pub(super) fn page_changed(
    tx: &Transaction,
    article: Uuid,
    before: &BeforePage,
) -> rusqlite::Result<()> {
    if before.holds_saved_text {
        return Ok(());
    }
    let mut place = place_of(tx, article)?;
    if !place.is_waiting
        && place.key.is_empty()
        && let Some(feed) = feed_of(tx, article)?
        && !is_followed(tx, feed)?
    {
        return Ok(());
    }
    place.is_waiting = true;
    place.is_edited |= before.had_left;
    place.write(tx, article)
}

/// The link that the feed uses now for an article, which the newest item has.
pub(super) fn link(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<Url>> {
    newest_address(
        conn,
        article,
        "SELECT link FROM item WHERE article_id = ?1 ORDER BY id DESC LIMIT 1",
    )
}

/// An address that `sql` finds for an article. A damaged one is missing.
fn newest_address(conn: &Connection, article: Uuid, sql: &str) -> rusqlite::Result<Option<Url>> {
    let address = conn
        .prepare_cached(sql)?
        .query_row([Id(article)], |row| or_missing(row, 0))
        .optional()?;
    Ok(address.flatten().map(|Link(address)| address))
}

/// Whether two links of an entry lead to the same place, so that an edit from one to the other moved
/// nothing.
pub(super) fn is_same_link(a: &Option<Url>, b: &Option<Url>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_page(a, b) && has_own_fragment(a) == has_own_fragment(b),
        (None, None) => true,
        _ => false,
    }
}

/// Where an article leads: to its page, or as long as that is not loaded, where its link does. Empty
/// when that is no story, or not the one that is shown.
fn find_key(conn: &Connection, article: Uuid) -> rusqlite::Result<String> {
    let key = match page(conn, article)? {
        Some(page) => Some(page),
        None if has_left_its_page(conn, article)? => None,
        None => link(conn, article)?.as_ref().and_then(story_key),
    };
    Ok(key.unwrap_or_default())
}

/// Where the page of an article is, when its link led there. The page may name another address on its
/// own site.
fn page(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<String>> {
    let Some((address, page)) = followed_page(conn, article)? else {
        return Ok(None);
    };
    let canonical = value(&page.canonical)
        .filter(|link| !is_home(link))
        .filter(|link| same_owner(link, &address));
    Ok(story_key(canonical.unwrap_or(&address)))
}

/// Puts up to `limit` articles in their groups that an older version of the app saved, or that changed
/// just before a crash, and works out whose pictures may stand beside them. True while more are left.
pub(super) fn backlog(conn: &mut Connection, limit: u32) -> Result<bool, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // A damaged ID has only its row to name it.
    let waiting = |limit: u32| -> rusqlite::Result<Vec<(i64, Option<Id>)>> {
        tx.prepare_cached(
            "SELECT rowid, id FROM article
             WHERE page_key IS NULL OR (page_key >= '?' AND page_key < '@')
             LIMIT ?1",
        )?
        .query_map([limit], |row| Ok((row.get(0)?, readable(row.get(1))?)))?
        .collect()
    };
    // Together for each feed, so that a key that many have is settled once.
    let mut feeds = BTreeMap::<Uuid, Vec<Uuid>>::new();
    for (row, article) in waiting(limit)? {
        if let Some(Id(article)) = article
            && let Some(feed) = feed_of(&tx, article)?
        {
            feeds.entry(feed).or_default().push(article);
        } else {
            tx.prepare_cached("UPDATE article SET page_key = '' WHERE rowid = ?1")?
                .execute([row])?;
        }
    }
    for (feed, articles) in feeds {
        // Each could be a long story, and the caller waits for the store.
        search::mark(&tx, &place(&tx, feed, &articles)?)?;
    }
    let is_left = !waiting(1)?.is_empty() || place_pictures(&tx, limit)?;
    tx.commit()?;
    Ok(is_left)
}

/// Works out whose pictures may stand beside up to `limit` articles from before migration 014. True while more
/// are left.
fn place_pictures(tx: &Transaction, limit: u32) -> Result<bool, StoreError> {
    let waiting = |limit: u32| -> rusqlite::Result<Vec<(i64, Option<Id>)>> {
        tx.prepare_cached("SELECT rowid, id FROM article WHERE pictures_of IS NULL LIMIT ?1")?
            .query_map([limit], |row| Ok((row.get(0)?, readable(row.get(1))?)))?
            .collect()
    };
    // What search reads. Hardly any changes, and indexing all of them again would take minutes.
    let shown = |article: Uuid| {
        tx.prepare_cached("SELECT title, site_name, shown_id FROM article WHERE id = ?1")?
            .query_row([Id(article)], |row| {
                let texts: [Option<String>; 2] = [or_missing(row, 0)?, or_missing(row, 1)?];
                Ok((texts, or_missing::<Id>(row, 2)?.map(|id| id.0)))
            })
            .optional()
    };
    let mut changed = BTreeSet::new();
    for (row, article) in waiting(limit)? {
        if let Some(Id(article)) = article
            && feed_of(tx, article)?.is_some()
        {
            let before = shown(article)?;
            update_lists(tx, &BTreeSet::from([article]))?;
            if shown(article)? != before {
                changed.insert(article);
            }
        }
        // A damaged one gets no pictures, or this would never end.
        tx.prepare_cached(
            "UPDATE article SET pictures_of = '' WHERE rowid = ?1 AND pictures_of IS NULL",
        )?
        .execute([row])?;
    }
    search::mark(tx, &changed)?;
    Ok(!waiting(1)?.is_empty())
}

/// Puts articles of one feed in their groups. Called once after a whole document is saved, with each
/// of its articles that is stored, changed or not, and after a page is saved, with its article.
///
/// Gives what `group` does. The caller must pass it to `search`, to be indexed now or later.
#[must_use = "search must hear of it"]
pub(super) fn place(
    tx: &Transaction,
    feed: Uuid,
    articles: &[Uuid],
) -> Result<BTreeSet<Uuid>, StoreError> {
    let changed = group(tx, feed, articles)?;
    update_lists(tx, &changed)?;
    Ok(changed)
}

/// `place` without what follows from it. Gives each article that joined or left a group, and each
/// lead whose group or key changed.
fn group(tx: &Transaction, feed: Uuid, articles: &[Uuid]) -> rusqlite::Result<BTreeSet<Uuid>> {
    let mut places = BTreeSet::new();
    let mut changed = BTreeSet::new();
    for article in articles {
        let place = place_of(tx, *article)?;
        if place.is_waiting {
            places.extend(move_article(tx, *article, feed, place, &mut changed)?);
            continue;
        }
        // Nearly all of a refresh ends here, so nothing more is read for it.
        if !place.key.is_empty() && !is_alone(tx, *article, &place.key)? {
            places.insert((feed, place.key));
        }
    }
    for (feed, key) in &places {
        if !key.is_empty() {
            settle(tx, *feed, key, &mut changed)?;
        }
    }
    Ok(changed)
}

/// Whether no other article leads to the same page, and none stands for this one.
fn is_alone(conn: &Connection, article: Uuid, key: &str) -> rusqlite::Result<bool> {
    let has_company = conn
        .prepare_cached(
            "SELECT 1 FROM article
             WHERE (page_key IN (?2, '!' || ?2) AND id <> ?1)
                 OR (id = ?1 AND lead_id IS NOT NULL)",
        )?
        .exists(params![Id(article), key])?;
    Ok(!has_company)
}

/// Works out the key of an article again. Gives it, and those of others that go with it, each with its
/// feed. Also the old one, because the feed may have only one article left there, which can then join.
///
/// When the key of an article in a group changes, the others go with it only if somebody who can know
/// says that they lead there too. Otherwise a hostile feed could edit its link, or redirect it, from
/// the story of one newspaper to that of another, and one of the two would disappear below the other.
/// It then leaves alone.
fn move_article(
    tx: &Transaction,
    article: Uuid,
    feed: Uuid,
    before: Place,
    changed: &mut BTreeSet<Uuid>,
) -> rusqlite::Result<Vec<(Uuid, String)>> {
    if mend(tx, article)? {
        changed.insert(article);
    }
    let key = find_key(tx, article)?;
    let group = members(tx, lead(tx, article)?)?;
    let others: Vec<_> = group.iter().filter(|other| **other != article).collect();
    let mut found = vec![(feed, key.clone())];
    if before.key != key {
        found.push((feed, before.key.clone()));
    }
    // The mark goes when the article is in a story.
    let write = |is_alone: bool| {
        let place = Place {
            key: key.clone(),
            is_waiting: false,
            is_edited: before.is_edited && is_alone,
        };
        place.write(tx, article)
    };
    if others.is_empty() || before.key == key {
        write(others.is_empty())?;
        return Ok(found);
    }

    // The site of the story moved it.
    let has_moved = lives_on_site(tx, article, &key)? && lives_on_site(tx, article, &before.key)?;
    let link = link(tx, article)?;
    let is_page = page(tx, article)?.is_some();
    let mut leaving = vec![article];
    for &&other in &others {
        // Core followed the link that both have.
        let is_followed =
            is_page && self::link(tx, other)? == link && self::page(tx, other)?.is_none();
        let Some(its_feed) = feed_of(tx, other)? else {
            continue;
        };
        if !key.is_empty() && (has_moved || is_followed) && !has_another(tx, its_feed, &key)? {
            // One that waits for an edit of its own goes on waiting, unless it is the same edit.
            let mut place = place_of(tx, other)?;
            place.key.clone_from(&key);
            place.is_waiting &= !is_followed;
            place.is_edited &= place.is_waiting;
            place.write(tx, other)?;
            found.push((its_feed, key.clone()));
            leaving.push(other);
        }
    }
    let is_whole = leaving.len() == group.len();
    if is_whole && !may_finish(tx, article, &key)? {
        take_back(tx, group[0])?;
    }
    write(!is_whole)?;
    if is_whole {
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
         WHERE page_key IN (?1, '!' || ?1) AND feed_id = ?2",
    )?
    .exists(params![key, Id(feed)])
}

/// Joins the article of a feed with this key with those of other feeds. A feed that has several does
/// not know which one the page is, such as a podcast whose episodes all have one link, so all of them
/// stand alone, but for the one whose text a saved story shows.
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
        is_edited: bool,
        has_lost_lead: bool,
    }
    // Oldest first. A damaged entry stays where it is, and the others go on without it. The
    // lead is read as in `lead`.
    let mut statement = tx.prepare_cached(
        "SELECT DISTINCT article.id, feed_id,
                 ifnull((SELECT id FROM article AS lead WHERE lead.id = article.lead_id), article.id),
                 lead_id IS NOT NULL
                     OR EXISTS (SELECT 1 FROM article AS member WHERE member.lead_id = article.id),
                 page_key <> ?1,
                 lead_id IS NOT (SELECT id FROM article AS lead WHERE lead.id = article.lead_id)
             FROM article JOIN item ON article_id = article.id
             WHERE page_key IN (?1, '!' || ?1)
             ORDER BY first_seen, article.id",
    )?;
    let found = statement.query_map([key], |row| {
        Ok(Found {
            article: row.get::<_, Id>(0)?.0,
            feed: row.get::<_, Id>(1)?.0,
            lead: row.get::<_, Id>(2)?.0,
            is_grouped: row.get(3)?,
            is_edited: row.get(4)?,
            has_lost_lead: row.get(5)?,
        })
    })?;
    let (found, _) = collect_readable(found)?;
    for one in found.iter().filter(|one| one.has_lost_lead) {
        mend(tx, one.article)?;
        changed.insert(one.article);
    }
    let mut counts = BTreeMap::new();
    for one in &found {
        *counts.entry(one.feed).or_insert(0) += 1;
    }
    if counts.get(&feed).is_some_and(|count| *count > 1) {
        // The oldest one last: without others, what the user did stays with the article that they saw.
        for one in found
            .iter()
            .rev()
            .filter(|one| one.feed == feed && one.is_grouped)
        {
            if !holds_saved_text(tx, one.article)? {
                leave(tx, one.article, changed)?;
            }
        }
        return Ok(());
    }
    let alike: Vec<_> = found.iter().filter(|one| counts[&one.feed] == 1).collect();
    let Some(oldest) = alike.first().map(|one| one.article) else {
        return Ok(());
    };
    let former: BTreeSet<_> = alike.iter().map(|one| one.lead).collect();
    if former.len() > 1 || !former.contains(&oldest) {
        for one in &alike {
            if !may_finish(tx, one.article, key)? {
                take_back(tx, one.article)?;
            }
            if one.is_edited {
                set_key(tx, one.article, key)?;
            }
        }
        join(tx, oldest, &former, changed)?;
    }
    Ok(())
}

/// Lets an article stand for itself when its lead does not exist, as after damage. It stays saved then.
/// Returns whether that was so.
pub(super) fn mend(tx: &Transaction, article: Uuid) -> rusqlite::Result<bool> {
    // This finds the old lead by the article, so it comes first.
    states::keep_saved(tx, article)?;
    let is_mended = tx
        .prepare_cached(
            "UPDATE article SET lead_id = NULL
             WHERE id = ?1 AND lead_id IS NOT NULL
                 AND NOT EXISTS (SELECT 1 FROM article AS lead WHERE lead.id = article.lead_id)",
        )?
        .execute([Id(article)])?;
    Ok(is_mended > 0)
}

/// What a saved one of these stories shows, for `choose`. That of `lead` comes first.
fn saved_choice(
    conn: &Connection,
    lead: Uuid,
    former: &BTreeSet<Uuid>,
) -> rusqlite::Result<Option<Uuid>> {
    let of_lead = former.get(&lead).into_iter();
    for &story in of_lead.chain(former) {
        if is_saved(conn, story)? {
            return shown(conn, story).map(Some);
        }
    }
    Ok(None)
}

/// Makes one group of several, each named by its lead.
fn join(
    tx: &Transaction,
    lead: Uuid,
    former: &BTreeSet<Uuid>,
    changed: &mut BTreeSet<Uuid>,
) -> rusqlite::Result<()> {
    let shown_now = saved_choice(tx, lead, former)?;
    tx.prepare_cached("UPDATE article SET lead_id = NULL WHERE id = ?1")?
        .execute([Id(lead)])?;
    for &other in former.iter().filter(|other| **other != lead) {
        tx.prepare_cached(
            "UPDATE article SET lead_id = ?1, shown_id = NULL
             WHERE (id = ?2 OR lead_id = ?2) AND id <> ?1",
        )?
        .execute([Id(lead), Id(other)])?;
        hand_over(tx, other, lead)?;
        changed.insert(other);
    }
    if let Some(shown) = shown_now {
        tx.prepare_cached("UPDATE article SET shown_id = nullif(?2, id) WHERE id = ?1")?
            .execute([Id(lead), Id(shown)])?;
    }
    changed.insert(lead);
    Ok(())
}

/// Gives what the user did with an article, whose feed is about to be removed, to the same entry of the
/// feed that stays. Nothing passes, and all stays where the user left it, when an article of another
/// feed is in its story, also of a removed one, or when `may_finish` says no: one ID and title can have
/// another link there. The same while the other entry is in a group and waits for its place: it is then still in the story
/// that it may be about to leave.
pub(super) fn replace(tx: &Transaction, article: Uuid, other: Uuid) -> rusqlite::Result<()> {
    if is_grouped(tx, article)? {
        return Ok(());
    }
    let place = current_place(tx, other)?;
    // Two places without a key can still differ.
    let is_elsewhere =
        place.key.is_empty() && !is_same_link(&link(tx, article)?, &link(tx, other)?);
    if is_elsewhere || !may_finish(tx, article, &place.key)? {
        return Ok(());
    }
    let story = lead(tx, other)?;
    if place.is_waiting && members(tx, story)?.len() > 1 {
        return Ok(());
    }
    let was_saved = is_saved(tx, article).optional()?.unwrap_or(false);
    states::keep_news(tx, article, story)?;
    hand_over(tx, article, story)?;
    if was_saved {
        // The text that was saved stays behind, and this one stands for it now.
        super::versions::mark_shown(tx, story, true, None, Some(Timestamp::now()))?;
    }
    Ok(())
}

/// Keeps an article without a group so. For one that stays at an address that goes: when the others of
/// its feed have moved, it looks like the only one for its page. A page of it changes nothing: see
/// `page_changed`. The mark of an edit stays, because the user can follow the address again.
///
/// One that waits in a group is placed first, or it would join another story later. The lists still
/// have to hear of what changed.
pub(super) fn stay_alone(
    tx: &Transaction,
    feed: Uuid,
    article: Uuid,
    changed: &mut BTreeSet<Uuid>,
) -> rusqlite::Result<()> {
    let mut place = place_of(tx, article)?;
    let mut others = vec![];
    if place.is_waiting && is_grouped(tx, article)? {
        others = move_article(tx, article, feed, place, changed)?;
        place = place_of(tx, article)?;
    }
    if !is_grouped(tx, article)? {
        place.key.clear();
        place.is_waiting = false;
        place.write(tx, article)?;
    }
    // Those that went along join the story there. Not the feed that goes, which has its turn.
    for (other, key) in others.iter().filter(|(other, _)| *other != feed) {
        settle(tx, *other, key, changed)?;
    }
    Ok(())
}

/// Whether another article is in the story of this one.
fn is_grouped(conn: &Connection, article: Uuid) -> rusqlite::Result<bool> {
    Ok(members(conn, lead(conn, article)?)?.len() > 1)
}

/// Takes back what must not pass to a story of others. What the user saved stays saved.
fn take_back(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    states::reopen(tx, article)?;
    positions::forget(tx, article)?;
    home::drop_picks(tx, article)
}

/// Moves all that the user did with an article to the one that stands for it now.
fn hand_over(tx: &Transaction, from: Uuid, to: Uuid) -> rusqlite::Result<()> {
    states::hand_over(tx, from, to)?;
    positions::hand_over(tx, from, to)?;
    home::move_picks(tx, from, to)
}

/// Takes an article out of its group. What the user did stays with the group: when the lead leaves, the
/// next oldest one becomes it, and gets the states and the picks.
fn leave(tx: &Transaction, article: Uuid, changed: &mut BTreeSet<Uuid>) -> rusqlite::Result<()> {
    let old = lead(tx, article)?;
    changed.insert(article);
    if old != article {
        tx.prepare_cached("UPDATE article SET lead_id = NULL WHERE id = ?1")?
            .execute([Id(article)])?;
        changed.insert(old);
        return Ok(());
    }
    let group = members(tx, old)?;
    let Some(&next) = group.get(1) else {
        return Ok(());
    };
    // The next one shows the same, or a saved story would lose it.
    tx.prepare_cached(
        "UPDATE article SET lead_id = iif(id = ?2, NULL, ?2),
             shown_id = iif(id = ?2, (SELECT nullif(shown_id, ?2) FROM article WHERE id = ?1), NULL)
         WHERE lead_id = ?1",
    )?
    .execute([Id(old), Id(next)])?;
    hand_over(tx, old, next)?;
    changed.insert(next);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::articles::feeds_of;
    use super::super::{TestStore, Time};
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
        let store = TestStore::new();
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
            let place = |n: usize, article| group(&tx, feeds[n], &[article]).unwrap();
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
            edited(&tx, first).unwrap();
            assert_eq!(place(0, first), BTreeSet::from([first, second]));
            assert_eq!(feeds_of(&tx, first).unwrap(), [feeds[0]]);
            assert_eq!(feeds_of(&tx, second).unwrap(), [feeds[1], feeds[2]]);
        }
    }
}
