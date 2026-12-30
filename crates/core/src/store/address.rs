//! Two addresses of one feed.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::articles::update_lists;
use super::feeds::{address, places, remove_places, unfollow};
use super::home::move_turns;
use super::position::between;
use super::server_feeds::merge_rows;
use super::topics::{give_topic, topic_by_hand};
use super::{Id, Store, StoreError, Time, ai, collect_readable, merge, or_missing, search};
use crate::fetch::is_web;

impl Store {
    /// The feed answered from another spelling of its address. Gives the feed that has it now: this
    /// one, or one that the user follows too, which gets all that this one has: see `merge_feeds`.
    pub fn settle_address(&self, id: Uuid, answered: &Url) -> Result<Uuid, StoreError> {
        let mut conn = self.conn();
        // Nearly every feed answers from its own address, so this is asked before a transaction.
        let own = address(&conn, id)?.ok_or(StoreError::NotFound)?;
        let Some(url) = other_spelling(&own, answered) else {
            return Ok(id);
        };
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !is_followed(&tx, id)? {
            return Ok(id);
        }
        let other = tx
            .query_row(
                "SELECT id FROM feed WHERE url = ?1",
                [url.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let settled = match other {
            Some(Id(other)) if is_followed(&tx, other)? => {
                merge_feeds(&tx, id, other)?;
                other
            }
            // A feed that was removed gives its address away: the articles, and what the user read,
            // are with this one.
            Some(Id(other)) => {
                swap_addresses(&tx, id, other)?;
                id
            }
            None => {
                set_address(&tx, id, url.as_str())?;
                id
            }
        };
        tx.commit()?;
        Ok(settled)
    }

    /// The address to subscribe to when a link was answered from this one. The other spelling, unless
    /// only the link itself is known: then that feed is taken, and its address settled afterwards.
    pub(crate) fn address_to_add(&self, link: &Url, answered: &Url) -> Result<Url, StoreError> {
        let Some(other) = other_spelling(link, answered) else {
            return Ok(link.clone());
        };
        let conn = self.conn();
        let mut known = conn.prepare_cached("SELECT 1 FROM feed WHERE url = ?1")?;
        let is_old = !known.exists([other.as_str()])? && known.exists([link.as_str()])?;
        Ok(if is_old { link.clone() } else { other })
    }
}

/// The address that answered, with the login of the feed's own, when it is another spelling of it:
/// they may differ in one last slash, and by https in place of http, with their usual ports. The
/// site itself redirected from one to the other, so both are the same feed.
fn other_spelling(feed: &Url, answered: &Url) -> Option<Url> {
    let is_less_safe = (feed.scheme(), answered.scheme()) == ("https", "http");
    if !is_spelling_of(answered, feed) || is_less_safe || feed.fragment() != answered.fragment() {
        return None;
    }
    let mut url = answered.clone();
    // These fail only for links without a host.
    let _ = url.set_username(feed.username());
    let _ = url.set_password(feed.password());
    (url != *feed).then_some(url)
}

fn same_path(a: &Url, b: &Url) -> bool {
    let (a, b) = (a.path(), b.path());
    a == b || a.strip_suffix('/') == Some(b) || b.strip_suffix('/') == Some(a)
}

/// Whether a link is only the address of the feed itself, which may hold a token, in any spelling
/// that the feed can have had before: see `other_spelling`. The login and the fragment do not matter.
pub(crate) fn is_spelling_of(link: &Url, feed: &Url) -> bool {
    // `Url` leaves out a port that is the usual one.
    let same_scheme =
        link.scheme() == feed.scheme() || (link.port().is_none() && is_web(link) && is_web(feed));
    let same_server = link.host() == feed.host() && link.port() == feed.port() && same_scheme;
    same_server && same_path(link, feed) && link.query() == feed.query()
}

/// The same for all spellings of an address, as `is_spelling_of` compares them, for a search among many. Only paths
/// that end in several slashes differ: there, `is_spelling_of` calls each the same as the next one. And here, a sign that
/// needs no code is the same with one, because FreshRSS writes `%7E` as `~`.
pub(super) fn spelling_key(url: &Url) -> String {
    let scheme = match url.port() {
        None if is_web(url) => "",
        _ => url.scheme(),
    };
    let path = url.path().strip_suffix('/').unwrap_or(url.path());
    let (host, port) = (url.host_str(), url.port());
    let query = url.query().map(with_plain_codes);
    format!(
        "{scheme} {host:?} {port:?} {} {query:?}",
        with_plain_codes(path)
    )
}

/// Without the codes of letters, digits and `-._~`, which mean the same as these signs. Any other stays a code, with
/// large letters. Titles and links of articles are compared in another way: see `comparable_link` in `sync`.
pub(super) fn with_plain_codes(text: &str) -> Cow<'_, str> {
    let mut parts = text.split('%');
    let first = parts.next().unwrap_or_default();
    if first.len() == text.len() {
        return Cow::Borrowed(text);
    }
    let mut plain = first.to_owned();
    for part in parts {
        let code = part
            .get(..2)
            .filter(|code| code.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let sign = code
            .and_then(|code| u8::from_str_radix(code, 16).ok())
            .map(char::from);
        let (code, rest) = part.split_at(code.map_or(0, str::len));
        match sign.filter(|sign| sign.is_ascii_alphanumeric() || "-._~".contains(*sign)) {
            Some(sign) => plain.push(sign),
            None => {
                plain.push('%');
                plain += &code.to_ascii_uppercase();
            }
        }
        plain += rest;
    }
    Cow::Owned(plain)
}

pub(super) fn is_followed(conn: &Connection, feed: Uuid) -> rusqlite::Result<bool> {
    let sql = "SELECT 1 FROM subscription WHERE feed_id = ?1 AND deleted_at IS NULL";
    conn.prepare_cached(sql)?.exists([Id(feed)])
}

/// All that are followed.
pub(super) fn followed(conn: &Connection) -> rusqlite::Result<Vec<Uuid>> {
    let mut feeds =
        conn.prepare_cached("SELECT feed_id FROM subscription WHERE deleted_at IS NULL")?;
    let feeds = feeds.query_map([], |row| Ok(row.get::<_, Id>(0)?.0))?;
    Ok(collect_readable(feeds)?.0)
}

fn set_address(tx: &Transaction, feed: Uuid, url: &str) -> rusqlite::Result<usize> {
    tx.prepare_cached("UPDATE feed SET url = ?2 WHERE id = ?1")?
        .execute(params![Id(feed), url])
}

fn swap_addresses(tx: &Transaction, feed: Uuid, other: Uuid) -> rusqlite::Result<()> {
    let url = |feed: Uuid| {
        let sql = "SELECT url FROM feed WHERE id = ?1";
        tx.query_row(sql, [Id(feed)], |row| row.get::<_, String>(0))
    };
    let (own, others) = (url(feed)?, url(other)?);
    // No two feeds have the same one, not even in between.
    set_address(tx, other, &format!("swap:{other}"))?;
    set_address(tx, feed, &others)?;
    set_address(tx, other, &own)?;
    Ok(())
}

/// Gives `other` what `feed` has, and unsubscribes from `feed`. What was chosen for `other` stays.
/// What never was comes from `feed`, and one of the two is enough for "important", "private" and
/// "full page", while AI services stay allowed only when they were for both. A topic counts from now, because the
/// user chose it for what both are.
fn merge_feeds(tx: &Transaction, feed: Uuid, other: Uuid) -> Result<(), StoreError> {
    let now = Time(Timestamp::now());
    // Asked first, because a new owner of one is one of both afterwards.
    let topic = match topic_by_hand(tx, other)? {
        None => topic_by_hand(tx, feed)?,
        own => own,
    };
    tx.execute(
        "UPDATE feed AS new SET
             new_owner_at = coalesce(max(new.new_owner_at, old.new_owner_at), new.new_owner_at,
                 old.new_owner_at)
         FROM feed AS old WHERE old.id = ?1 AND new.id = ?2",
        params![Id(feed), Id(other)],
    )?;
    tx.execute(
        "INSERT INTO feed_owner (feed_id, since, may_hide_others)
         SELECT ?2, since, may_hide_others FROM feed_owner WHERE feed_id = ?1
         ON CONFLICT DO UPDATE SET may_hide_others = max(may_hide_others, excluded.may_hide_others)",
        params![Id(feed), Id(other)],
    )?;
    // With two values, `max` and `min` are null when one of them is. Without `added_at`, a feed is
    // from before that was stored.
    tx.execute(
        "UPDATE subscription AS new SET
             name = coalesce(new.name, old.name),
             check_interval = coalesce(new.check_interval, old.check_interval),
             private = coalesce(max(new.private, old.private), new.private, old.private),
             full_page = max(new.full_page, old.full_page),
             important = max(new.important, old.important),
             ai_allowed = new.ai_allowed = 1 AND old.ai_allowed = 1,
             added_at = min(new.added_at, old.added_at),
             updated_at = ?3,
             device_id = (SELECT id FROM device)
         FROM (SELECT * FROM subscription WHERE feed_id = ?1) AS old
         WHERE new.feed_id = ?2",
        params![Id(feed), Id(other), now],
    )?;
    if let Some(topic) = topic {
        give_topic(tx, other, topic, &now)?;
    }
    move_turns(tx, feed, other, &now)?;
    ai::move_share(tx, feed, other)?;
    // It is on the same host, so without the permission it could not be reached at all.
    tx.execute(
        "INSERT OR IGNORE INTO allowed_host (feed_id, host, port)
         SELECT ?2, host, port FROM allowed_host WHERE feed_id = ?1",
        params![Id(feed), Id(other)],
    )?;
    move_places(tx, feed, other, &now)?;
    move_articles(tx, feed, other)?;
    merge_rows(tx, feed, other)?;
    unfollow(tx, feed, &now)?;
    search::renamed(tx, other)?;
    Ok(())
}

/// Moves the articles, with what the user did to them. Where `other` has the same story, its article
/// gets that instead, when `merge::replace` allows it. The old one stays behind then, and also in doubt,
/// with nothing carried over: what was saved is still in Saved.
fn move_articles(tx: &Transaction, feed: Uuid, other: Uuid) -> Result<(), StoreError> {
    let (olds, news) = (entries(tx, feed)?, entries(tx, other)?);
    let known = same_stories(&olds, &news);
    let mut changed = BTreeSet::new();
    for (old, new) in &known {
        if let Some(new) = new {
            merge::replace(tx, *old, *new)?;
        }
        merge::stay_alone(tx, feed, *old, &mut changed)?;
    }
    update_lists(tx, &changed)?;
    let mut move_item = tx.prepare("UPDATE item SET feed_id = ?2 WHERE id = ?1")?;
    let mut moved = vec![];
    for old in olds.iter().filter(|old| !known.contains_key(&old.article)) {
        move_item.execute(params![old.row, Id(other)])?;
        moved.push(old.article);
    }
    changed.extend(merge::place(tx, other, &moved)?);
    search::mark(tx, &changed)
}

/// What tells an item of a feed from the others. An article can have several, because feeds change
/// IDs.
struct Entry {
    row: i64,
    article: Uuid,
    key: String,
    link: Option<String>,
    title: Option<String>,
    published: Option<String>,
}

/// Some of the ID, the link, the title and the date of an entry.
type Look<'a> = [Option<&'a str>; 4];

/// How many kinds of look there are: see `Entry::looks`.
const LOOKS: usize = 5;

impl Entry {
    /// The looks by which two entries can be the same story, the surest first. By the ID, a second
    /// thing has to agree, because a feed can use an ID again. Without it all others have to.
    fn looks(&self) -> [Option<Look<'_>>; LOOKS] {
        let [key, link, title, date] = self.look();
        [
            Some([key, link, title, date]),
            title.map(|_| [key, None, title, None]),
            date.map(|_| [key, None, None, date]),
            link.filter(|_| date.is_none())
                .map(|_| [key, link, None, None]),
            link.and(date).map(|_| [None, link, title, date]),
        ]
    }

    /// What may still be the same story when one of the two has no date.
    fn looks_without_date(&self) -> impl Iterator<Item = Look<'_>> {
        let [key, link, title, _] = self.look();
        let looks = link.map(|_| [[key, link, None, None], [None, link, title, None]]);
        looks.into_iter().flatten()
    }

    fn look(&self) -> Look<'_> {
        let [link, title, date] =
            [&self.link, &self.title, &self.published].map(|value| value.as_deref());
        [Some(&self.key), link, title, date]
    }
}

/// Those whose ID cannot be read are left out. The rest only helps to match.
fn entries(tx: &Transaction, feed: Uuid) -> rusqlite::Result<Vec<Entry>> {
    let mut statement = tx.prepare(
        "SELECT id, article_id, item_key, normalized_link, title_key, published
         FROM item WHERE feed_id = ?1 ORDER BY id",
    )?;
    let rows = statement.query_map([Id(feed)], |row| {
        Ok(Entry {
            row: row.get(0)?,
            article: row.get::<_, Id>(1)?.0,
            key: row.get(2)?,
            link: or_missing(row, 3)?,
            title: or_missing(row, 4)?,
            published: or_missing(row, 5)?,
        })
    })?;
    Ok(collect_readable(rows)?.0)
}

/// The articles of the first feed that the second one has too, each with that one, or with `None` in
/// doubt. Only what exactly one article of each feed has makes them the same.
///
/// All are held in memory, because a feed can give thousands of entries one link or one ID, and a
/// search for each would read them all each time.
fn same_stories(olds: &[Entry], news: &[Entry]) -> HashMap<Uuid, Option<Uuid>> {
    let (old_looks, new_looks) = (by_look(olds), by_look(news));
    let mut known = HashMap::new();
    let mut taken = HashSet::new();
    for (olds, news) in old_looks.iter().zip(&new_looks) {
        let pairs = olds
            .iter()
            .filter_map(|(look, old)| Some(((*old)?, (*news.get(look)?)?)));
        let is_free = |(old, new): &(Uuid, Uuid)| !known.contains_key(old) && !taken.contains(new);
        let pairs: HashSet<_> = pairs.filter(is_free).collect();
        // An article with several IDs can have several partners.
        let mut partners = HashMap::new();
        for (old, new) in &pairs {
            *partners.entry(*old).or_insert(0) += 1;
            *partners.entry(*new).or_insert(0) += 1;
        }
        for (old, new) in pairs {
            let is_sure = partners[&old] == 1 && partners[&new] == 1;
            known.insert(old, is_sure.then_some(new));
            taken.insert(new);
        }
    }
    // Whether one of those with this look has no date.
    let mut undated = HashMap::new();
    for new in news {
        for look in new.looks_without_date() {
            *undated.entry(look).or_insert(false) |= new.published.is_none();
        }
    }
    for old in olds {
        let looks = old.looks();
        let mut looks = looks.iter().zip(&new_looks);
        let fits = looks.any(|(look, news)| look.is_some_and(|look| news.contains_key(&look)));
        let may_fit = |look| {
            undated
                .get(&look)
                .is_some_and(|new| *new || old.published.is_none())
        };
        if fits || old.looks_without_date().any(may_fit) {
            known.entry(old.article).or_insert(None);
        }
    }
    known
}

/// For each kind of look, the article that has it, or `None` when several have.
fn by_look(entries: &[Entry]) -> [HashMap<Look<'_>, Option<Uuid>>; LOOKS] {
    let mut found: [HashMap<_, _>; LOOKS] = Default::default();
    for entry in entries {
        for (found, look) in found.iter_mut().zip(entry.looks()) {
            let Some(look) = look else { continue };
            let one = found.entry(look).or_insert(Some(entry.article));
            one.take_if(|one| *one != entry.article);
        }
    }
    found
}

/// The new places have IDs of their own, because the old rows stay as deleted ones. A feed without a
/// place is shown at the top level, so when only one of the two has places, `other` gets one there.
fn move_places(tx: &Transaction, feed: Uuid, other: Uuid, now: &Time) -> rusqlite::Result<()> {
    let sql = "SELECT 1 FROM folder_feed WHERE feed_id = ?1 AND deleted_at IS NULL";
    let other_has_places = tx.prepare_cached(sql)?.exists([Id(other)])?;
    let places = places(tx, feed)?;
    remove_places(tx, feed, now)?;
    let is_one_implicit = places.is_empty() == other_has_places;
    for place in places {
        // Nothing where it stands already.
        tx.execute(
            "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
             SELECT ?1, folder_id, ?2, position, updated_at, device_id
             FROM folder_feed WHERE id = ?3
             ON CONFLICT DO NOTHING",
            params![Id(Uuid::now_v7()), Id(other), place],
        )?;
    }
    let sql = "SELECT 1 FROM folder_feed
        WHERE feed_id = ?1 AND folder_id IS NULL AND deleted_at IS NULL";
    if is_one_implicit && !tx.prepare_cached(sql)?.exists([Id(other)])? {
        // Its ID is that of the feed, as the list of folders shows such a place, unless that one was
        // moved elsewhere.
        let last: Option<String> = tx.query_row(
            "SELECT max(position) FROM (
                 SELECT position FROM folder_feed WHERE folder_id IS NULL AND deleted_at IS NULL
                 UNION ALL
                 SELECT position FROM folder WHERE parent_id IS NULL AND deleted_at IS NULL
             )",
            [],
            |row| or_missing(row, 0),
        )?;
        tx.execute(
            "INSERT INTO folder_feed (id, folder_id, feed_id, position, updated_at, device_id)
             VALUES (
                 iif(EXISTS (SELECT 1 FROM folder_feed WHERE id = ?2 AND deleted_at IS NULL), ?1, ?2),
                 NULL, ?2, ?4, ?3, (SELECT id FROM device)
             )
             ON CONFLICT (id) DO UPDATE SET
                 folder_id = NULL,
                 feed_id = excluded.feed_id,
                 position = excluded.position,
                 updated_at = excluded.updated_at,
                 device_id = excluded.device_id,
                 deleted_at = NULL",
            params![Id(Uuid::now_v7()), Id(other), now, between(last.as_deref(), None)],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_signs_that_need_no_code_lose_it() {
        for (text, plain) in [
            ("/%7Eana/%66%65ed", "/~ana/feed"),
            ("/a%2fb%2Fc", "/a%2Fb%2Fc"),
            // Not decoded twice.
            ("/%2541", "/%2541"),
            // Broken codes stay as they are.
            ("%", "%"),
            ("/%4", "/%4"),
            ("/%+1%zz%%41", "/%+1%zz%A"),
            ("/%é%c3%a9é", "/%é%C3%A9é"),
        ] {
            assert_eq!(with_plain_codes(text), plain);
        }
    }

    #[test]
    fn the_key_and_the_comparison_agree() {
        let urls = [
            "https://a.example/feed",
            "http://a.example/feed",
            "https://a.example/feed/",
            "https://a.example:443/feed#part",
            "https://ana:pw@a.example/feed",
            "https://a.example:8443/feed",
            "http://a.example:8443/feed",
            "https://a.example/feed?",
            "https://a.example/feed?a=b",
            "https://a.example/",
            "https://b.example/feed",
        ];
        let urls = urls.map(|url| url.parse::<Url>().unwrap());
        for a in &urls {
            for b in &urls {
                let is_same = spelling_key(a) == spelling_key(b);
                assert_eq!(is_same, is_spelling_of(a, b), "{a} {b}");
            }
        }
    }
}
