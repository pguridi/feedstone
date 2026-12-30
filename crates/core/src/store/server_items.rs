//! What is read and saved, here and on the sync server: the tables `server_item`, `server_change` and `server_star`.
//!
//! Only what the user does here comes into `server_change`, in the transaction that does it, and stays until the server
//! shows it. The server's word is taken only for what is not in that list, and only when it differs from what the server
//! said last. Which article there is one of ours is found anew each time, and is never stored: `server_item` only has
//! for which of ours the last word was.
//!
//! Each function for a sync takes the `Server::id` with which it began, and gives `None` when that is not the
//! connection any more. In doubt nothing here changes.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use rusqlite::types::{Assign, ToSql};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use super::feeds::time;
use super::server_feeds::begin;
use super::states::{has_mark, mark_as_there};
use super::{Id, Json, Link, Store, StoreError, Time, collect_readable, merge, or_missing};
use crate::pipeline::has_come;
use crate::sync::protocol::{FeedId, ItemId, Items, List, Lists, Mark, Print, ServerItem, pairs};

/// How many of the newest articles there are looked at.
const NEWEST: usize = 2_000;
/// How many older ones one sync looks at, while a change of ours has not found its article.
const OLDER: usize = 500;
/// How many stars there are looked at, and how many in one sync.
const MAX_STARS: usize = 10_000;
const STARS: usize = 1_000;
/// How many articles that are known one sync asks for again, and how many for the list of changes.
const AGAIN: usize = 2_000;
const FOR_CHANGES: usize = 2_000;
/// How many articles there are kept, so that a server cannot fill the disk.
const MAX_KEPT: usize = 100_000;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// A change that the server did not do in this time is given up.
const MAX_WAIT: SignedDuration = SignedDuration::from_hours(90 * 24);
/// How long Undo of a lost star is offered. What the server showed longer ago tells nothing about a restored one.
const MONTH: SignedDuration = SignedDuration::from_hours(30 * 24);

/// How many stars may go and come in `WINDOW` without a yes of the user.
const MAX_LOST: usize = 20;
const MAX_NEW: usize = 200;
const WINDOW: SignedDuration = SignedDuration::from_hours(7 * 24);

/// How many feeds are asked for their newest article, to notice a server that was restored.
const CHECKED: usize = 10;

impl ToSql for Mark {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            Mark::Read => "read",
            Mark::Saved => "saved",
        };
        name.to_sql(to)
    }
}

/// The articles of these stories whose feed the server has, or had until the user answers. `?1` are the stories.
const MEMBERS: &str = "
    WITH story (id) AS (SELECT unhex(value) FROM json_each(?1)),
    member (id) AS MATERIALIZED (
        SELECT article.id FROM story CROSS JOIN article ON article.id = story.id
        UNION
        SELECT article.id FROM story CROSS JOIN article ON article.lead_id = story.id
    )";

/// Whether the clicks of the user are for a server too.
fn is_syncing(conn: &Connection) -> rusqlite::Result<bool> {
    conn.prepare_cached("SELECT 1 FROM server WHERE choice IS NOT NULL")?
        .exists([])
}

/// To be called in the transaction in which the user set a mark of these stories or took it away. When it `was_so`
/// already, only an article counts of which the server said the opposite.
pub(super) fn changed(
    tx: &Transaction,
    stories: &[Uuid],
    mark: Mark,
    is_set: bool,
    is_new: bool,
) -> rusqlite::Result<()> {
    if stories.is_empty() || !is_syncing(tx)? {
        return Ok(());
    }
    let ids = stories.iter().map(|id| id.simple().to_string());
    let stories = Json(ids.collect::<Vec<_>>());
    let now = Time(Timestamp::now());
    // What was sent may have arrived, so the opposite has to be sent too, and the same again changes nothing.
    tx.prepare_cached(&format!(
        "{MEMBERS}
         INSERT INTO server_change (article_id, mark, wanted, by_click, changed_at)
         SELECT id, ?2, ?3, ?4, ?5 FROM member
         WHERE EXISTS (
                 SELECT 1 FROM item JOIN server_feed USING (feed_id)
                 WHERE item.article_id = member.id
                     AND (there_id IS NOT NULL OR state IN ('there', 'gone'))
             )
             AND (?4 OR EXISTS (
                 SELECT 1 FROM server_item
                 WHERE server_item.article_id = member.id AND gone_at IS NULL
                     AND iif(?2 = 'read', is_read, is_saved) = NOT ?3
             ))
         ON CONFLICT DO UPDATE SET
             wanted = excluded.wanted,
             changed_at = excluded.changed_at,
             failures = iif(sent IS excluded.wanted, failures, 0),
             next_at = iif(sent IS excluded.wanted, next_at, NULL)
         WHERE wanted <> excluded.wanted AND (sent IS NOT NULL OR NOT by_click)"
    ))?
    .execute(params![stories, mark, is_set, is_new, now])?;
    // What is left with the opposite was never sent, so nothing has to be.
    tx.prepare_cached(&format!(
        "{MEMBERS}
         DELETE FROM server_change
         WHERE mark = ?2 AND wanted <> ?3 AND article_id IN (SELECT id FROM member)"
    ))?
    .execute(params![stories, mark, is_set])?;
    if mark == Mark::Saved {
        // The user has decided about it.
        tx.prepare_cached(&format!(
            "{MEMBERS}
             DELETE FROM server_star
             WHERE (waits OR NOT is_new) AND article_id IN (SELECT id FROM member)"
        ))?
        .execute([stories])?;
    }
    Ok(())
}

/// `changed` for all that `done_all` closed at this moment, after that, or before it is taken back.
pub(super) fn done_together(
    tx: &Transaction,
    at: Timestamp,
    is_done: bool,
) -> rusqlite::Result<()> {
    if !is_syncing(tx)? {
        return Ok(());
    }
    let mut statement = tx.prepare(
        "SELECT article_id, read_at IS NOT NULL FROM item_state
         WHERE done_at = ?1 AND deleted_at IS NULL",
    )?;
    let stories = statement.query_map([Time(at)], |row| {
        Ok((row.get::<_, Id>(0)?.0, row.get::<_, bool>(1)?))
    })?;
    let (read, open): (Vec<_>, Vec<_>) = collect_readable(stories)?
        .0
        .into_iter()
        .partition(|(_, was_read)| *was_read);
    let ids = |stories: Vec<(Uuid, bool)>| stories.into_iter().map(|(id, _)| id).collect();
    let (read, open): (Vec<_>, Vec<_>) = (ids(read), ids(open));
    changed(tx, &open, Mark::Read, is_done, true)?;
    if is_done {
        changed(tx, &read, Mark::Read, true, false)?;
    }
    Ok(())
}

/// Which articles a sync asks for.
#[derive(Debug, Default)]
pub struct ToAsk {
    pub ids: Vec<ItemId>,
    /// Whether there are more for another sync.
    pub is_more: bool,
}

/// A change that the server gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToMark {
    pub id: ItemId,
    /// The one of ours for which it is.
    pub article: Uuid,
    pub mark: Mark,
    pub is_set: bool,
}

/// What followed from articles of the server.
#[derive(Debug, Default)]
pub struct MarksTaken {
    /// How often a mark of a story changed here.
    pub changed: usize,
    /// What the server does not have yet.
    pub to_send: Vec<ToMark>,
}

/// An article there that must still be the same.
#[derive(Clone, Debug)]
pub struct Check {
    pub id: ItemId,
    print: Print,
    feed: FeedId,
    /// The row of its feed, when this tells whether it is the same feed at a new address.
    of_renamed: Option<i64>,
}

/// A star that the server took away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LostStar {
    pub article: Uuid,
    pub at: Timestamp,
}

/// What the user can be told or asked about stars.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerStars {
    /// The `Server::id` for which the answers count.
    pub connection: Uuid,
    /// Those that went in the last 30 days, newest first. `Store::undo_lost_star` brings one back.
    pub lost: Vec<LostStar>,
    /// Those that the server does not have any more, and that are still here because too many went.
    pub going: Vec<Uuid>,
    /// Those that only the server has, because too many came.
    pub coming: Vec<Uuid>,
}

/// A row of `server_item`.
struct Known {
    id: ItemId,
    feed: String,
    print: Print,
    is_gone: bool,
    article: Option<Uuid>,
    is_read: Option<bool>,
    is_saved: Option<bool>,
    is_unpaired: bool,
    asked_at: Option<Timestamp>,
}

impl Known {
    fn has(&self, mark: Mark) -> Option<bool> {
        match mark {
            Mark::Read => self.is_read,
            Mark::Saved => self.is_saved,
        }
    }

    /// Whether one that was none of ours can be asked for again.
    fn has_rested(&self, now: Timestamp) -> bool {
        let next = self.asked_at.map(|at| at + DAY);
        !self.is_unpaired || has_come(next, now, DAY)
    }
}

const KNOWN: &str =
    "SELECT there_id, there_feed, link, title, published, gone_at IS NOT NULL AS is_gone,
    article_id, is_read, is_saved, is_unpaired, asked_at FROM server_item";

fn read_known(row: &rusqlite::Row) -> rusqlite::Result<Known> {
    Ok(Known {
        id: ItemId(row.get("there_id")?),
        feed: row.get("there_feed")?,
        print: read_print(row)?,
        is_gone: row.get("is_gone")?,
        article: or_missing(row, "article_id")?.map(|Id(id)| id),
        is_read: row.get("is_read")?,
        is_saved: row.get("is_saved")?,
        is_unpaired: row.get("is_unpaired")?,
        asked_at: time(row, "asked_at")?,
    })
}

fn read_print(row: &rusqlite::Row) -> rusqlite::Result<Print> {
    let hash = |column| row.get::<_, Option<i64>>(column);
    Ok(Print {
        link: hash("link")?.map(i64::cast_unsigned),
        title: hash("title")?.map(i64::cast_unsigned),
        date: hash("published")?,
    })
}

/// All that is known of one feed there, also what is gone.
fn known_of(conn: &Connection, feed: &str) -> rusqlite::Result<Vec<Known>> {
    let mut statement = conn.prepare_cached(&format!("{KNOWN} WHERE there_feed = ?1"))?;
    let known = statement.query_map([feed], read_known)?;
    Ok(collect_readable(known)?.0)
}

/// The articles of one of our feeds. Of one with several entries the newest counts, which is what the feed says now.
fn ours_of(conn: &Connection, feed: Uuid) -> rusqlite::Result<Vec<(Uuid, Print)>> {
    let mut statement = conn.prepare_cached(
        "SELECT article_id, link, published, title_key FROM item WHERE feed_id = ?1 ORDER BY id",
    )?;
    let ours = statement.query_map([Id(feed)], |row| {
        let link = or_missing(row, 1)?.map(|Link(link)| link);
        let published = or_missing(row, 2)?.map(|Time(at)| at.as_second());
        let title: Option<String> = or_missing(row, 3)?;
        let print = Print::new(link.as_ref(), title.as_deref(), published);
        Ok((row.get::<_, Id>(0)?.0, print))
    })?;
    let ours: HashMap<_, _> = collect_readable(ours)?.0.into_iter().collect();
    Ok(ours.into_iter().collect())
}

/// Which of these is which of ours.
fn pairs_of(known: &[Known], ours: &[(Uuid, Print)]) -> HashMap<ItemId, Uuid> {
    let theirs = known.iter().filter(|one| !one.is_gone);
    let theirs: Vec<_> = theirs.map(|one| (one.id, one.print)).collect();
    pairs(&theirs, ours).into_iter().collect()
}

/// A feed that the server has, which is one of ours. One whose address changed is none until an article showed that it
/// is still the same.
struct There {
    row: i64,
    id: String,
    feed: Uuid,
    is_aside: bool,
    compared: Option<String>,
}

fn feeds_there(conn: &Connection) -> rusqlite::Result<Vec<There>> {
    let mut statement = conn.prepare_cached(
        "SELECT id, there_id, feed_id, is_aside, compared FROM server_feed
         WHERE there_id IS NOT NULL AND feed_id IS NOT NULL AND renamed_from IS NULL ORDER BY id",
    )?;
    let there = statement.query_map([], |row| {
        Ok(There {
            row: row.get(0)?,
            id: row.get(1)?,
            feed: row.get::<_, Id>(2)?.0,
            is_aside: row.get(3)?,
            compared: row.get(4)?,
        })
    })?;
    Ok(collect_readable(there)?.0)
}

/// How the articles of each of our feeds that the server has are now. It changes with each new entry and each edit.
fn looks_now(conn: &Connection) -> rusqlite::Result<HashMap<Uuid, String>> {
    let mut statement = conn.prepare_cached(
        "SELECT feed_id, count(*) || ' ' || max(id) || ' ' || sum(fingerprint & 0xffffffff)
         FROM item
         WHERE feed_id IN (SELECT feed_id FROM server_feed WHERE there_id IS NOT NULL)
         GROUP BY feed_id",
    )?;
    let looks = statement.query_map([], |row| Ok((row.get::<_, Id>(0)?.0, row.get(1)?)))?;
    Ok(collect_readable(looks)?.0.into_iter().collect())
}

/// A row of `server_change`.
struct Change {
    is_set: bool,
    sent: Option<bool>,
    failures: u32,
    next_at: Option<Timestamp>,
}

fn change_of(conn: &Connection, article: Uuid, mark: Mark) -> rusqlite::Result<Option<Change>> {
    let sql = "SELECT wanted, sent, failures, next_at FROM server_change
        WHERE article_id = ?1 AND mark = ?2";
    conn.prepare_cached(sql)?
        .query_row(params![Id(article), mark], |row| {
            Ok(Change {
                is_set: row.get(0)?,
                sent: row.get(1)?,
                failures: row.get(2)?,
                next_at: time(row, "next_at")?,
            })
        })
        .optional()
}

fn forget_change(tx: &Transaction, article: Uuid, mark: Mark) -> rusqlite::Result<usize> {
    let sql = "DELETE FROM server_change WHERE article_id = ?1 AND mark = ?2";
    tx.prepare_cached(sql)?.execute(params![Id(article), mark])
}

impl Store {
    /// Begins the marks of a sync, and gives the feeds for which `Lists::new` asks. What was read and saved in a feed
    /// before the server had it goes into the list of changes now.
    pub fn begin_marks(&self, connection: Uuid) -> Result<Option<HashSet<FeedId>>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        // Hashes of another form fit nothing. Without them the server's word counts as one that is heard first.
        let form = "UPDATE server SET print_form = ?1 WHERE print_form <> ?1";
        if tx.execute(form, [Print::FORM])? > 0 {
            forget_items(&tx)?;
        }
        tx.execute(
            "DELETE FROM server_change WHERE NOT EXISTS (
                 SELECT 1 FROM item JOIN server_feed USING (feed_id)
                 WHERE item.article_id = server_change.article_id
                     AND (there_id IS NOT NULL OR state IN ('there', 'gone', 'sending'))
             )",
            [],
        )?;
        let aside: Vec<String> = {
            let sql = "SELECT there_id FROM server_feed WHERE is_aside AND there_id IS NOT NULL";
            let mut statement = tx.prepare_cached(sql)?;
            collect_readable(statement.query_map([], |row| row.get(0))?)?.0
        };
        let aside = aside.iter().filter_map(|id| FeedId::parse(id)).collect();
        tx.commit()?;
        drop(conn);
        // One by one, because each can have thousands, and others wait for the store.
        loop {
            let mut conn = self.conn();
            let Some(tx) = begin(&mut conn, connection)? else {
                return Ok(None);
            };
            if !bring_marks(&tx)? {
                return Ok(Some(aside));
            }
            tx.commit()?;
        }
    }

    /// The articles that tell whether the server is the one that was known, and whether feeds that changed their
    /// address there are the same. Give the answer to `is_as_known`.
    pub fn to_check(&self, connection: Uuid) -> Result<Option<Vec<Check>>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        // Without a known article nothing can show that it is another feed.
        tx.execute(
            "UPDATE server_feed SET renamed_from = NULL WHERE renamed_from IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM server_item WHERE there_feed = server_feed.there_id AND gone_at IS NULL
             )",
            [],
        )?;
        let found = {
            let mut statement = tx.prepare_cached(
                "WITH newest (item) AS (
                     SELECT max(there_id) FROM server_item WHERE gone_at IS NULL GROUP BY there_feed
                 )
                 SELECT there_feed, server_item.there_id, server_item.link, server_item.title, published,
                     iif(renamed_from IS NULL, NULL, server_feed.id) AS of_renamed,
                     server_item.seen_at > max(?1, ifnull((SELECT trusted_at FROM server), '')) AS is_recent
                 FROM newest JOIN server_item ON server_item.there_id = item
                 JOIN server_feed ON server_feed.there_id = there_feed
                 ORDER BY item DESC",
            )?;
            let since = Time(Timestamp::now() - MONTH);
            let checks = statement.query_map([since], |row| {
                let feed: String = row.get("there_feed")?;
                let check = FeedId::parse(&feed).map(|feed| {
                    Ok::<_, rusqlite::Error>(Check {
                        id: ItemId(row.get("there_id")?),
                        print: read_print(row)?,
                        feed,
                        of_renamed: row.get("of_renamed")?,
                    })
                });
                Ok((check.transpose()?, row.get::<_, bool>("is_recent")?))
            })?;
            collect_readable(checks)?.0
        };
        tx.commit()?;
        let checks = found.into_iter();
        let checks = checks.filter_map(|(check, is_recent)| Some((check?, is_recent)));
        let (mut renamed, others): (Vec<_>, Vec<_>) =
            checks.partition(|(check, _)| check.of_renamed.is_some());
        renamed.extend(
            others
                .into_iter()
                .filter(|(_, is_recent)| *is_recent)
                .take(CHECKED),
        );
        Ok(Some(renamed.into_iter().map(|(check, _)| check).collect()))
    }

    /// Whether the server still has most of these. If not, it was restored or installed anew: then the user has to
    /// choose again, and nothing else is noted. A feed whose newest article is gone is not the one that it was
    /// before its address changed, so the next list of feeds finds it anew.
    pub fn is_as_known(
        &self,
        connection: Uuid,
        checks: &[Check],
        answer: &Items,
    ) -> Result<Option<bool>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let is_there = |check: &Check| match answer.found.get(&check.id) {
            Some(item) => {
                // A title or a link can be corrected.
                let (now, was) = (&item.print, &check.print);
                let is_same = (was.link.is_some() && now.link == was.link)
                    || (was.title.is_some() && now.title == was.title);
                Some(item.feed == check.feed && is_same)
            }
            None => answer.gone.contains(&check.id).then_some(false),
        };
        let (renamed, others): (Vec<_>, Vec<_>) = checks
            .iter()
            .filter_map(|check| Some((check, is_there(check)?)))
            .partition(|(check, _)| check.of_renamed.is_some());
        let missing = others.iter().filter(|(_, is_there)| !is_there).count();
        if missing * 2 > others.len() {
            tx.execute("UPDATE server SET was_restored = 1", [])?;
            tx.commit()?;
            return Ok(Some(false));
        }
        for (check, is_there) in renamed {
            if !is_there {
                forget_items_of(&tx, check.feed.as_str())?;
                tx.execute(
                    "UPDATE server_feed SET there_url = renamed_from, there_id = NULL WHERE id = ?1",
                    [check.of_renamed],
                )?;
            }
            let sql = "UPDATE server_feed SET renamed_from = NULL WHERE id = ?1";
            tx.execute(sql, [check.of_renamed])?;
        }
        tx.commit()?;
        Ok(Some(true))
    }

    /// The articles there for which changes of ours wait. Of one that is not found, those there that may be it.
    pub fn items_of_changes(&self, connection: Uuid) -> Result<Option<ToAsk>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let now = Timestamp::now();
        let mut due: HashMap<Uuid, HashSet<Uuid>> = HashMap::new();
        {
            let mut statement = tx.prepare_cached(
                "SELECT DISTINCT feed_id, server_change.article_id, next_at
                 FROM server_change JOIN item USING (article_id)",
            )?;
            let rows = statement.query_map([], |row| {
                let ids = (row.get::<_, Id>(0)?.0, row.get::<_, Id>(1)?.0);
                Ok((ids, time(row, "next_at")?))
            })?;
            for ((feed, article), next_at) in collect_readable(rows)?.0 {
                if has_come(next_at, now, DAY) {
                    due.entry(feed).or_default().insert(article);
                }
            }
        }
        let mut found = ToAsk::default();
        let mut lost: HashSet<Uuid> = due.values().flatten().copied().collect();
        for there in feeds_there(&tx)? {
            let Some(due) = due.get(&there.feed) else {
                continue;
            };
            let known = known_of(&tx, &there.id)?;
            if known.is_empty() {
                continue;
            }
            let ours = ours_of(&tx, there.feed)?;
            for (id, article) in pairs_of(&known, &ours) {
                if due.contains(&article) {
                    found.ids.push(id);
                    lost.remove(&article);
                }
            }
            // One of the two may have been corrected meanwhile.
            let open = ours.iter().filter(|(article, _)| lost.contains(article));
            let open = open.filter(|(article, _)| due.contains(article));
            let (links, titles): (HashSet<_>, HashSet<_>) =
                open.map(|(_, print)| (print.link, print.title)).unzip();
            let may_be = known.iter().filter(|one| {
                let is_alike = (one.print.link.is_some() && links.contains(&one.print.link))
                    || (one.print.title.is_some() && titles.contains(&one.print.title));
                !one.is_gone && one.is_unpaired && is_alike && one.has_rested(now)
            });
            found.ids.extend(may_be.map(|one| one.id));
        }
        // Those that no article there fits are looked for again tomorrow, or when something changes in their feed.
        let mut wait = tx.prepare_cached(
            "UPDATE server_change SET next_at = ?2 WHERE article_id = ?1 AND ifnull(next_at, '') <= ?3",
        )?;
        for article in lost {
            wait.execute(params![Id(article), Time(now + DAY), Time(now)])?;
        }
        drop(wait);
        tx.commit()?;
        found.ids.sort_unstable();
        found.ids.dedup();
        found.is_more = found.ids.len() > FOR_CHANGES;
        found.ids.truncate(FOR_CHANGES);
        Ok(Some(found))
    }

    /// The articles there of which something can be new: those that the lists name and that are not known, those of
    /// which the lists say something else than what is noted, and those that may be another one of ours than before.
    /// `asked` were asked for already.
    pub fn items_to_ask(
        &self,
        connection: Uuid,
        lists: &Lists,
        asked: &HashSet<ItemId>,
    ) -> Result<Option<ToAsk>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let now = Timestamp::now();
        let known: Vec<Known> = {
            let mut statement = tx.prepare(KNOWN)?;
            let known = statement.query_map([], read_known)?;
            collect_readable(known)?.0
        };
        let seen: HashSet<_> = known
            .iter()
            .filter(|one| !one.is_gone)
            .map(|one| one.id)
            .collect();
        let is_unknown = |id: &&ItemId| !seen.contains(id) && !asked.contains(id);

        let (newest, older) = lists
            .ids(List::Newest)
            .split_at_checked(NEWEST)
            .unwrap_or((lists.ids(List::Newest), &[]));
        let mut ids: Vec<ItemId> = newest.iter().filter(is_unknown).copied().collect();
        let stars = lists.ids(List::Saved).iter().take(MAX_STARS);
        let mut stars: Vec<_> = stars.filter(is_unknown).copied().collect();
        let mut is_more = stars.len() > STARS;
        stars.truncate(STARS);
        ids.append(&mut stars);
        let is_looking = "SELECT 1 FROM server_change WHERE sent IS NULL AND next_at IS NOT NULL";
        if tx.prepare_cached(is_looking)?.exists([])? {
            let mut older: Vec<_> = older.iter().filter(is_unknown).copied().collect();
            is_more |= older.len() > OLDER;
            older.truncate(OLDER);
            ids.append(&mut older);
        }

        let changes: HashSet<(Uuid, Mark)> = {
            let mut statement =
                tx.prepare("SELECT article_id, mark = 'read' FROM server_change")?;
            let changes = statement.query_map([], |row| {
                let mark = if row.get(1)? { Mark::Read } else { Mark::Saved };
                Ok((row.get::<_, Id>(0)?.0, mark))
            })?;
            collect_readable(changes)?.0.into_iter().collect()
        };
        let there = feeds_there(&tx)?;
        let looks = looks_now(&tx)?;
        let mut again = vec![];
        let mut by_feed: HashMap<String, Vec<Known>> = HashMap::new();
        for one in known {
            by_feed.entry(one.feed.clone()).or_default().push(one);
        }
        for there in &there {
            let Some(known) = by_feed.remove(&there.id) else {
                continue;
            };
            let look = format!(
                "{} {}",
                there.feed.simple(),
                looks.get(&there.feed).map_or("", |l| l)
            );
            let mut odd = HashSet::new();
            if there.compared.as_ref() != Some(&look) {
                let pairs = pairs_of(&known, &ours_of(&tx, there.feed)?);
                for one in known.iter().filter(|one| !one.is_gone) {
                    let is_odd = match pairs.get(&one.id) {
                        Some(article) => {
                            one.article != Some(*article)
                                || one.is_unpaired
                                // The change did not find it before.
                                || Mark::ALL.iter().any(|mark| changes.contains(&(*article, *mark)))
                        }
                        None => one.article.is_some() && !one.is_unpaired,
                    };
                    if is_odd && !asked.contains(&one.id) {
                        odd.insert(one.id);
                    }
                }
                if odd.is_empty() {
                    let sql = "UPDATE server_feed SET compared = ?2 WHERE id = ?1";
                    tx.prepare_cached(sql)?.execute(params![there.row, look])?;
                }
            }
            let is_other = |one: &Known| {
                let Some(article) = one.article else {
                    return false;
                };
                let is_waiting = |mark| changes.contains(&(article, mark));
                // One that lost its article is asked for once a day, because its title may be corrected.
                if one.is_unpaired {
                    return one.has_rested(now);
                }
                let is_saved = lists.has(List::Saved, one.id);
                let is_unread = lists.has(List::Unread, one.id);
                let saved_differs = match one.is_saved {
                    Some(true) => !is_saved && lists.is_whole(List::Saved),
                    _ => is_saved,
                };
                let is_left_out = there.is_aside && !lists.has(List::Newest, one.id);
                let read_differs = match one.is_read {
                    _ if is_left_out => false,
                    Some(true) => is_unread,
                    _ => !is_unread && lists.tells_read(),
                };
                let is_missing = !there.is_aside
                    && lists.is_whole(List::Newest)
                    && !lists.has(List::Newest, one.id);
                (saved_differs && !is_waiting(Mark::Saved))
                    || (read_differs && !is_waiting(Mark::Read))
                    || is_missing
            };
            for one in known
                .iter()
                .filter(|one| !one.is_gone && !asked.contains(&one.id))
            {
                if odd.contains(&one.id) || is_other(one) {
                    again.push(one.id);
                }
            }
        }
        tx.commit()?;
        is_more |= again.len() > AGAIN;
        again.truncate(AGAIN);
        ids.append(&mut again);
        let mut once = HashSet::new();
        ids.retain(|id| once.insert(*id));
        Ok(Some(ToAsk { ids, is_more }))
    }

    /// Notes what the server says about these articles, and does what follows from it: see rule 3 in the plan. `sent`
    /// are the changes that this sync sent, about which only the lists of the next one can tell.
    pub fn take_items(
        &self,
        connection: Uuid,
        answer: &Items,
        sent: &HashSet<(Uuid, Mark)>,
    ) -> Result<Option<MarksTaken>, StoreError> {
        let mut taken = MarksTaken::default();
        {
            let mut conn = self.conn();
            let Some(tx) = begin(&mut conn, connection)? else {
                return Ok(None);
            };
            note_gone(&tx, &answer.gone)?;
            tx.commit()?;
        }
        let mut feeds: BTreeMap<&str, Vec<(ItemId, &ServerItem)>> = BTreeMap::new();
        for (id, item) in &answer.found {
            feeds
                .entry(item.feed.as_str())
                .or_default()
                .push((*id, item));
        }
        // Each feed for itself, so that others wait for the store only for a moment.
        for (feed, mut items) in feeds {
            items.sort_unstable_by_key(|(id, _)| *id);
            let mut conn = self.conn();
            let Some(tx) = begin(&mut conn, connection)? else {
                return Ok(None);
            };
            take_feed(&tx, feed, &items, answer, sent, &mut taken)?;
            tx.commit()?;
        }
        Ok(Some(taken))
    }

    /// Notes that these are sent now, and gives those that the user still wants. From here on they count as sent,
    /// also after a crash.
    pub fn note_marks_sent(
        &self,
        connection: Uuid,
        marks: &[ToMark],
    ) -> Result<Option<Vec<ItemId>>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let mut wanted = vec![];
        {
            let tomorrow = Time(Timestamp::now() + DAY);
            let mut note = tx.prepare_cached(
                "UPDATE server_change SET sent = wanted, next_at = iif(failures > 0, ?4, NULL)
                 WHERE article_id = ?1 AND mark = ?2 AND wanted = ?3",
            )?;
            for one in marks {
                if note.execute(params![Id(one.article), one.mark, one.is_set, tomorrow])? > 0 {
                    wanted.push(one.id);
                }
            }
        }
        tx.commit()?;
        Ok(Some(wanted))
    }

    /// Ends the marks of a sync that came to its end: what Settings tells, and what is too old to keep.
    pub fn end_marks(&self, connection: Uuid, lists: &Lists) -> Result<Option<()>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let now = Timestamp::now();
        let (mut not_found, mut not_seen) = (0, 0);
        {
            let mut statement = tx.prepare_cached(
                "SELECT is_unpaired OR article_id IS NULL FROM server_item WHERE there_id = ?1",
            )?;
            for id in lists.ids(List::Saved) {
                match statement.query_row([id.0], |row| row.get(0)).optional()? {
                    Some(true) => not_found += 1,
                    Some(false) => {}
                    None => not_seen += 1,
                }
            }
        }
        // What was sent just now has not been judged.
        let given_up =
            "FROM server_change WHERE changed_at < ?1 AND (sent IS NOT wanted OR failures > 0)";
        let old = Time(now - MAX_WAIT);
        let count = format!("SELECT count(*) {given_up} AND by_click");
        let count: i64 = tx.query_row(&count, [&old], |row| row.get(0))?;
        tx.execute(&format!("DELETE {given_up}"), [&old])?;
        let numbers = params![lists.tells_read(), not_found, not_seen, count];
        tx.execute(
            "UPDATE server SET unread_was_whole = ?1, stars_not_found = ?2, stars_not_seen = ?3,
                 changes_given_up = changes_given_up + ?4
             WHERE unread_was_whole IS NOT ?1 OR stars_not_found <> ?2 OR stars_not_seen <> ?3 OR ?4 > 0",
            numbers,
        )?;
        let sql = "DELETE FROM server_star WHERE NOT waits AND at < ?1";
        tx.execute(sql, [Time(now - MONTH)])?;
        tx.execute("DELETE FROM server_item WHERE gone_at < ?1", [&old])?;
        tx.execute(
            "DELETE FROM server_item WHERE there_id IN (
                 SELECT there_id FROM server_item ORDER BY seen_at DESC, there_id DESC LIMIT -1 OFFSET ?1
             )",
            [MAX_KEPT as i64],
        )?;
        tx.commit()?;
        Ok(Some(()))
    }

    /// `None` when no server is connected.
    pub fn server_stars(&self) -> Result<Option<ServerStars>, StoreError> {
        let conn = self.conn();
        let Some(server) = super::sync::server(&conn)? else {
            return Ok(None);
        };
        let mut found = ServerStars {
            connection: server.id,
            lost: vec![],
            going: vec![],
            coming: vec![],
        };
        let mut statement = conn.prepare_cached(
            "SELECT article_id, is_new, waits, at FROM server_star ORDER BY at DESC, article_id",
        )?;
        let rows = statement.query_map([], |row| {
            let star = LostStar {
                article: row.get::<_, Id>(0)?.0,
                at: row.get::<_, Time>(3)?.0,
            };
            Ok((star, row.get(1)?, row.get(2)?))
        })?;
        for (star, is_new, waits) in collect_readable(rows)?.0 {
            let is_saved = has_mark(&conn, merge::lead(&conn, star.article)?, Mark::Saved)?;
            match (is_new, waits) {
                (false, false) if !is_saved => found.lost.push(star),
                (false, true) if is_saved => found.going.push(star.article),
                (true, true) if !is_saved => found.coming.push(star.article),
                _ => {}
            }
        }
        Ok(Some(found))
    }

    /// Answers for those of these stars that wait, and gives how many that were. With a yes, one that went on the
    /// server goes here too, and one that came is saved. With a no the first is sent again, and the second stays only
    /// there. The count for the limits begins again.
    pub fn answer_stars(
        &self,
        connection: Uuid,
        articles: &[Uuid],
        is_yes: bool,
    ) -> Result<Option<usize>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let now = Timestamp::now();
        tx.execute("UPDATE server SET stars_answered_at = ?1", [Time(now)])?;
        let mut count = 0;
        for article in articles {
            let sql = "DELETE FROM server_star WHERE article_id = ?1 AND waits RETURNING is_new";
            let is_new = tx.prepare_cached(sql)?;
            let is_new = { is_new }
                .query_row([Id(*article)], |row| row.get(0))
                .optional()?;
            let Some(is_new) = is_new else { continue };
            count += 1;
            let story = merge::lead(&tx, *article)?;
            // The server can have said something else since then.
            let is_there = is_marked_there(&tx, story, Mark::Saved)?;
            let is_here = has_mark(&tx, story, Mark::Saved)?;
            match (is_new, is_yes) {
                (true, true) if is_there && !is_here => {
                    mark_as_there(&tx, story, Mark::Saved, true, None)?;
                    note_star(&tx, story, true, false, None, now)?;
                }
                (false, true) if is_here && !is_there => lose_star(&tx, story, now)?,
                (false, false) if is_here && !is_there => {
                    changed(&tx, &[story], Mark::Saved, true, false)?;
                }
                _ => {}
            }
        }
        tx.commit()?;
        Ok(Some(count))
    }

    /// Brings a star back that the server took away, with the time of then. The server gets it too.
    pub fn undo_lost_star(&self, article: Uuid) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = "DELETE FROM server_star WHERE article_id = ?1 AND NOT is_new AND NOT waits
            RETURNING saved_at";
        let was = tx
            .query_row(sql, [Id(article)], |row| or_missing(row, 0))
            .optional()?;
        let saved_at = was.ok_or(StoreError::NotFound)?.map(|Time(at)| at);
        let story = merge::lead(&tx, article)?;
        if !has_mark(&tx, story, Mark::Saved)? {
            mark_as_there(&tx, story, Mark::Saved, true, saved_at)?;
            changed(&tx, &[story], Mark::Saved, true, true)?;
        }
        Ok(tx.commit()?)
    }
}

/// Puts what was read and saved before into the list of changes, for one feed that has it to bring. False without
/// such a feed.
fn bring_marks(tx: &Transaction) -> rusqlite::Result<bool> {
    let sql = "SELECT id, feed_id FROM server_feed
        WHERE brings_marks AND there_id IS NOT NULL AND feed_id IS NOT NULL LIMIT 1";
    let found = tx.query_row(sql, [], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, Id>(1)?))
    });
    let Some((row, feed)) = found.optional()? else {
        return Ok(false);
    };
    for (mark, is_set) in [
        (Mark::Read, "read_at IS NOT NULL OR done_at IS NOT NULL"),
        (Mark::Saved, "saved_at IS NOT NULL"),
    ] {
        // What the user did since then stays.
        tx.prepare_cached(&format!(
            "INSERT INTO server_change (article_id, mark, wanted, by_click, changed_at)
             SELECT DISTINCT item.article_id, ?2, 1, 0, ?3
             FROM item JOIN article ON article.id = item.article_id
             JOIN item_state ON item_state.article_id = ifnull(lead_id, article.id)
             WHERE feed_id = ?1 AND deleted_at IS NULL AND ({is_set})
             ON CONFLICT DO NOTHING"
        ))?
        .execute(params![feed, mark, Time(Timestamp::now())])?;
    }
    tx.execute(
        "UPDATE server_feed SET brings_marks = 0 WHERE id = ?1",
        [row],
    )?;
    Ok(true)
}

/// Those that the server does not have any more. Nothing here changes for that: nobody can tell one that was cleaned up
/// from one that was read.
fn note_gone(tx: &Transaction, gone: &[ItemId]) -> rusqlite::Result<()> {
    let now = Time(Timestamp::now());
    for id in gone {
        let sql = "UPDATE server_item SET gone_at = ifnull(gone_at, ?2), asked_at = ?2
            WHERE there_id = ?1 RETURNING there_feed";
        let mut statement = tx.prepare_cached(sql)?;
        let feed: Option<String> = statement
            .query_row(params![id.0, now], |row| row.get(0))
            .optional()?;
        if let Some(feed) = feed {
            compare_again(tx, &feed)?;
        }
    }
    Ok(())
}

/// Something changed in a feed there, so another article may be meant.
fn compare_again(tx: &Transaction, feed: &str) -> rusqlite::Result<usize> {
    let sql = "UPDATE server_feed SET compared = NULL WHERE there_id = ?1";
    tx.prepare_cached(sql)?.execute([feed])
}

fn take_feed(
    tx: &Transaction,
    feed: &str,
    items: &[(ItemId, &ServerItem)],
    answer: &Items,
    sent: &HashSet<(Uuid, Mark)>,
    taken: &mut MarksTaken,
) -> Result<(), StoreError> {
    let now = Timestamp::now();
    let before = known_of(tx, feed)?;
    let before: HashMap<_, _> = before.into_iter().map(|one| (one.id, one)).collect();
    let mut has_changed = false;
    for (id, item) in items {
        let was = before.get(id);
        has_changed |= was.is_none_or(|was| was.is_gone || was.print != item.print);
        // One that was in another feed is another article.
        tx.prepare_cached(
            "INSERT INTO server_item (there_id, there_feed, link, title, published, seen_at, asked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT DO UPDATE SET
                 seen_at = iif(there_feed = excluded.there_feed, seen_at, excluded.seen_at),
                 article_id = iif(there_feed = excluded.there_feed, article_id, NULL),
                 there_feed = excluded.there_feed, link = excluded.link, title = excluded.title,
                 published = excluded.published, asked_at = excluded.asked_at, gone_at = NULL",
        )?
        .execute(params![
            id.0,
            feed,
            item.print.link.map(u64::cast_signed),
            item.print.title.map(u64::cast_signed),
            item.print.date,
            Time(now)
        ])?;
    }
    if has_changed {
        compare_again(tx, feed)?;
    }
    let sql = "SELECT feed_id FROM server_feed
        WHERE there_id = ?1 AND feed_id IS NOT NULL AND renamed_from IS NULL";
    let ours = tx
        .prepare_cached(sql)?
        .query_row([feed], |row| row.get(0))
        .optional()?;
    let pairs = match ours {
        Some(Id(ours)) => pairs_of(&known_of(tx, feed)?, &ours_of(tx, ours)?),
        None => HashMap::new(),
    };
    for (id, item) in items {
        match pairs.get(id) {
            Some(article) => {
                let was = before.get(id).filter(|was| was.article == Some(*article));
                take_item(tx, *id, *article, item, was, (answer, sent), taken)?;
            }
            None => {
                let sql = "UPDATE server_item SET is_unpaired = 1 WHERE there_id = ?1";
                tx.prepare_cached(sql)?.execute([id.0])?;
            }
        }
    }
    Ok(())
}

/// `was` is what the server said last about this article, if it said something.
fn take_item(
    tx: &Transaction,
    id: ItemId,
    article: Uuid,
    item: &ServerItem,
    was: Option<&Known>,
    (answer, sent): (&Items, &HashSet<(Uuid, Mark)>),
    taken: &mut MarksTaken,
) -> Result<(), StoreError> {
    let mut news = vec![];
    let mut said = [None, None];
    for (mark, said) in Mark::ALL.into_iter().zip(&mut said) {
        let before = was.and_then(|was| was.has(mark));
        *said = before;
        let now = item.has(mark);
        let Some(change) = change_of(tx, article, mark)? else {
            if now.is_some() && now != before {
                *said = now;
                news.extend(
                    now.filter(|is_set| *is_set || before == Some(true))
                        .map(|is_set| (mark, is_set)),
                );
            }
            continue;
        };
        if sent.contains(&(article, mark)) {
            continue;
        }
        if now == Some(change.is_set) {
            *said = now;
            if is_done_elsewhere(tx, article, id, mark, change.is_set, answer)? {
                forget_change(tx, article, mark)?;
            }
        } else if now.is_none() && change.is_set && change.sent == Some(true) {
            // It shows the mark, and no list can confirm that.
            forget_change(tx, article, mark)?;
        } else if has_come(change.next_at, Timestamp::now(), DAY)
            || change.sent != Some(change.is_set)
        {
            let has_failed = change.sent == Some(change.is_set);
            if has_failed {
                let sql =
                    "UPDATE server_change SET failures = ?3 WHERE article_id = ?1 AND mark = ?2";
                tx.prepare_cached(sql)?
                    .execute(params![Id(article), mark, change.failures + 1])?;
            }
            taken.to_send.push(ToMark {
                id,
                article,
                mark,
                is_set: change.is_set,
            });
        }
    }
    // Before what follows, which asks whether another article of the story still has the mark.
    let [is_read, is_saved] = said;
    tx.prepare_cached(
        "UPDATE server_item SET article_id = ?2, is_read = ?3, is_saved = ?4, is_unpaired = 0
         WHERE there_id = ?1",
    )?
    .execute(params![id.0, Id(article), is_read, is_saved])?;
    for (mark, is_set) in news {
        taken.changed += usize::from(follow(tx, merge::lead(tx, article)?, mark, is_set)?);
    }
    Ok(())
}

/// Whether all others there that are the same article of ours have the mark as it is wanted. The server can have a
/// feed twice.
fn is_done_elsewhere(
    conn: &Connection,
    article: Uuid,
    id: ItemId,
    mark: Mark,
    is_set: bool,
    answer: &Items,
) -> rusqlite::Result<bool> {
    let mut statement = conn.prepare_cached(
        "SELECT there_id FROM server_item
         WHERE article_id = ?1 AND there_id <> ?2 AND gone_at IS NULL AND NOT is_unpaired
             AND there_feed IN (SELECT there_id FROM server_feed)",
    )?;
    let others = statement.query_map(params![Id(article), id.0], |row| row.get(0).map(ItemId))?;
    for other in others {
        let said = answer.found.get(&other?).and_then(|item| item.has(mark));
        if said != Some(is_set) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether an article of a story has a mark on the server, or gets it from the list of changes.
fn is_marked_there(conn: &Connection, story: Uuid, mark: Mark) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "WITH member (id) AS (SELECT id FROM article WHERE id = ?1 OR lead_id = ?1)
         SELECT 1 FROM member JOIN server_item ON article_id = member.id
         WHERE gone_at IS NULL AND iif(?2 = 'read', is_read, is_saved)
             AND there_feed IN (SELECT there_id FROM server_feed)
         UNION ALL
         SELECT 1 FROM member JOIN server_change ON article_id = member.id
         WHERE mark = ?2 AND wanted",
    )?
    .exists(params![Id(story), mark])
}

/// Does here what changed on the server. False when that changes nothing.
fn follow(tx: &Transaction, story: Uuid, mark: Mark, is_set: bool) -> Result<bool, StoreError> {
    let now = Timestamp::now();
    let is_here = has_mark(tx, story, mark)?;
    if mark == Mark::Read {
        if is_set || !is_marked_there(tx, story, mark)? {
            mark_as_there(tx, story, mark, is_set, None)?;
        }
        return Ok(has_mark(tx, story, mark)? != is_here);
    }
    if is_set == is_here {
        // What waited is not so any more.
        let sql = "DELETE FROM server_star WHERE article_id = ?1 AND waits";
        tx.prepare_cached(sql)?.execute([Id(story)])?;
        return Ok(false);
    }
    if !is_set && is_marked_there(tx, story, mark)? {
        return Ok(false);
    }
    let begin: Option<Time> = tx.query_row("SELECT stars_answered_at FROM server", [], |row| {
        or_missing(row, 0)
    })?;
    // The clock may have been ahead.
    let begin = begin
        .map(|Time(at)| at)
        .filter(|at| *at <= now)
        .unwrap_or_default();
    let begin = begin.max(now - WINDOW);
    let sql = "SELECT count(*) FROM server_star WHERE is_new = ?1 AND NOT waits AND at > ?2";
    let count: i64 = tx
        .prepare_cached(sql)?
        .query_row(params![is_set, Time(begin)], |row| row.get(0))?;
    let most = if is_set { MAX_NEW } else { MAX_LOST };
    if count >= most as i64 {
        note_star(tx, story, is_set, true, None, now)?;
        return Ok(false);
    }
    if is_set {
        mark_as_there(tx, story, mark, true, None)?;
        note_star(tx, story, true, false, None, now)?;
    } else {
        lose_star(tx, story, now)?;
    }
    Ok(true)
}

fn lose_star(tx: &Transaction, story: Uuid, now: Timestamp) -> Result<(), StoreError> {
    let saved_at = mark_as_there(tx, story, Mark::Saved, false, None)?;
    note_star(tx, story, false, false, saved_at, now)?;
    Ok(())
}

fn note_star(
    tx: &Transaction,
    story: Uuid,
    is_new: bool,
    waits: bool,
    saved_at: Option<Timestamp>,
    now: Timestamp,
) -> rusqlite::Result<usize> {
    tx.prepare_cached(
        "INSERT INTO server_star (article_id, is_new, at, waits, saved_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT DO UPDATE SET at = excluded.at, waits = excluded.waits, saved_at = excluded.saved_at",
    )?
    .execute(params![Id(story), is_new, Time(now), waits, saved_at.map(Time)])
}

/// Gives `other` the changes of an article that it stands for now. The newest counts.
pub(super) fn hand_over(tx: &Transaction, article: Uuid, other: Uuid) -> rusqlite::Result<()> {
    let sql = "UPDATE OR IGNORE server_change SET article_id = ?2, sent = NULL, by_click = 0, failures = 0,
            next_at = NULL
        WHERE article_id = ?1";
    let delete = "DELETE FROM server_change AS own
        WHERE article_id = ?1 AND EXISTS (
            SELECT 1 FROM server_change AS other
            WHERE other.article_id = ?2 AND other.mark = own.mark
                AND other.changed_at > own.changed_at
        )";
    // First the older ones of the other, then what moves, and then what is left.
    tx.prepare_cached(delete)?
        .execute(params![Id(other), Id(article)])?;
    tx.prepare_cached(sql)?
        .execute(params![Id(article), Id(other)])?;
    let sql = "DELETE FROM server_change WHERE article_id = ?1";
    tx.prepare_cached(sql)?.execute([Id(article)])?;
    Ok(())
}

/// Forgets what the server said about every article, as when its IDs mean others now. The list of changes stays,
/// and nothing of it counts as sent.
pub(super) fn forget_items(tx: &Connection) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM server_item", [])?;
    tx.execute("DELETE FROM server_star WHERE waits", [])?;
    tx.execute("UPDATE server_feed SET compared = NULL", [])?;
    // Without this an Undo would take out a change that may have arrived.
    let sql = "UPDATE server_change SET by_click = 0, sent = NULL, failures = 0, next_at = NULL";
    tx.execute(sql, [])?;
    Ok(())
}

/// Forgets the articles of a feed there, because its ID means another one now.
pub(super) fn forget_items_of(tx: &Connection, feed: &str) -> rusqlite::Result<usize> {
    let sql = "DELETE FROM server_item WHERE there_feed = ?1";
    tx.prepare_cached(sql)?.execute([feed])
}

/// Forgets all of it, with the server.
pub(super) fn forget_all(tx: &Connection) -> rusqlite::Result<()> {
    for table in ["server_item", "server_change", "server_star"] {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }
    Ok(())
}
