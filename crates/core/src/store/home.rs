//! Queries for Home and the saved list.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{
    Connection, OptionalExtension, Params, Row, Statement, Transaction, TransactionBehavior, params,
};
use serde::Deserialize;
use uuid::Uuid;

use super::articles::{List, cards, feeds_of};
use super::lists::{page_of, places};
use super::topics::{chosen, followed};
use super::{
    Id, Json, Store, StoreError, Time, collect_readable, or_missing, parse, readable, to_sql_error,
};
use crate::catalogue;
use crate::home::{Cursor, Home, PAGE, PICKS, Page, Reason, expired_day};
use crate::rank::{Candidate, Taken, Turn, choose, stands_for};

/// How old an article may be when it is picked for a topic, or before others of an important feed.
const RECENT: SignedDuration = SignedDuration::from_hours(3 * 24);
/// How long after a refresh the first open of a day still takes all that there is from it.
const JUST_NOW: SignedDuration = SignedDuration::from_mins(5);

impl Store {
    /// Home on the user's local day, with the page of `rest` that starts at `cursor`. A call without
    /// a cursor starts the day, and fills its set until `close_day`. It is for a Home that the user sees: then
    /// choosing topics is over.
    pub fn home(
        &self,
        now: Timestamp,
        local_day: Date,
        cursor: Option<Cursor>,
    ) -> Result<Home, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if cursor.is_some() {
            return self.load_home(tx, now, local_day, cursor, false);
        }
        let is_exhausted = self.fill(&tx, now, local_day)?.is_exhausted;
        let home = self.load_home(tx, now, local_day, None, is_exhausted)?;
        *self.choice() = None;
        Ok(home)
    }

    /// The first page of Home as it is, for when nobody sees it: it gives away no places.
    pub fn look_at_home(&self, local_day: Date) -> Result<Home, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        self.load_home(tx, Timestamp::now(), local_day, None, false)
    }

    /// Adds up to 10 picks to the daily set. As the first call of a day it only starts the day.
    pub fn more_priority(&self, now: Timestamp, local_day: Date) -> Result<Home, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut filled = self.fill(&tx, now, local_day)?;
        if filled.had_started {
            // The user has asked for these, so the next refresh takes nothing back.
            note_refresh(&tx, now, local_day, false)?;
            if !filled.is_exhausted {
                filled.is_exhausted = pick(&tx, now, local_day, PICKS, false)?;
            }
        }
        let home = self.load_home(tx, now, local_day, None, filled.is_exhausted)?;
        *self.choice() = None;
        Ok(home)
    }

    /// Tells that a refresh of all feeds has ended, also when some failed. `local_day` is the day
    /// on which it began. The set of that day takes what arrived, and later refreshes do not change
    /// it. A day whose set is still empty stays open, or it would get only the first article that
    /// comes.
    ///
    /// With chosen topics, the set also changes then, once: what the user has not opened, saved or finished of the
    /// picks of this day goes, and all is chosen again. Not when the set was started just after another refresh,
    /// nor after "show more". Picks that nothing new replaces come back.
    ///
    /// While the user chooses topics, the set waits for the next `home`.
    pub fn close_day(&self, local_day: Date) -> Result<(), StoreError> {
        let now = Timestamp::now();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(choice) = &mut *self.choice()
            && set_size(&tx, local_day)? > 0
        {
            choice.refreshed = Some(local_day);
            return Ok(());
        }
        close(&tx, now, local_day)?;
        tx.commit()?;
        Ok(())
    }

    /// Fills the day for a user who sees it, so choosing topics is over. A refresh that ended meanwhile counts now,
    /// unless its day is over.
    fn fill(&self, tx: &Transaction, now: Timestamp, today: Date) -> rusqlite::Result<Filled> {
        let refreshed = self.choice().as_ref().and_then(|choice| choice.refreshed);
        if refreshed == Some(today) {
            close(tx, now, today)?;
        }
        fill(tx, now, today)
    }

    /// The saved articles, also those that are done or whose feed was removed.
    pub fn saved(&self, cursor: Option<Cursor>) -> Result<Page, StoreError> {
        let conn = self.conn();
        // Only then the cards, because the view would work out all of them before it sorts.
        let mut statement = conn.prepare_cached(
            "SELECT sort_date, id FROM article
             WHERE lead_id IS NULL AND (sort_date, id) < (coalesce(?1, x''), coalesce(?2, x''))
                 AND id IN (
                     SELECT article_id FROM item_state
                     WHERE saved_at IS NOT NULL AND deleted_at IS NULL
                 )
             ORDER BY sort_date DESC, id DESC",
        )?;
        let mut rows = statement.query(params![start_date(cursor), start_id(cursor)])?;
        let (saved, skipped) = page_of(&conn, places(&mut rows, PAGE as usize + 1)?)?;
        self.skipped_articles.store(skipped, Ordering::Relaxed);
        Ok(saved)
    }

    fn load_home(
        &self,
        tx: Transaction,
        now: Timestamp,
        today: Date,
        cursor: Option<Cursor>,
        is_exhausted: bool,
    ) -> Result<Home, StoreError> {
        let (priority, skipped) = cards(
            &tx,
            // A pick from without topics says why only while its feed is important.
            "SELECT *, ifnull(
                 (SELECT reason FROM daily_pick WHERE article_id = article_card.id AND day = ?1),
                 iif(important, '\"important_feed\"', NULL)
             ) AS reason
             FROM article_card
             WHERE on_home AND id IN (
                 SELECT article_id FROM daily_pick WHERE day = ?1 AND deleted_at IS NULL
             )
             ORDER BY sort_date DESC, id DESC",
            [Day(today)],
            u32::MAX,
            List::Priority,
        )?;
        let (rest, skipped_rest) = page(
            &tx,
            "SELECT * FROM article_card
             WHERE (sort_date, id) < (coalesce(?1, x''), coalesce(?2, x''))
                 AND on_home AND id NOT IN (
                     SELECT article_id FROM daily_pick WHERE day = ?3 AND deleted_at IS NULL
                 )
             ORDER BY sort_date DESC, id DESC",
            params![start_date(cursor), start_id(cursor), Day(today)],
        )?;
        // Looking takes longest when nothing is left. With nothing in Home, nothing is.
        let is_empty = cursor.is_none() && rest.items.is_empty() && skipped_rest == 0;
        let can_show_more = !is_exhausted && !is_empty && has_candidate(&tx, now, today)?;
        tx.commit()?;
        self.skipped_articles
            .store(skipped + skipped_rest, Ordering::Relaxed);
        Ok(Home {
            priority,
            rest,
            can_show_more,
        })
    }
}

/// How many articles the set of a day has, with those that are done. A day without any has not
/// started.
fn set_size(tx: &Transaction, day: Date) -> rusqlite::Result<u32> {
    tx.prepare_cached("SELECT count(*) FROM daily_pick WHERE day = ?1 AND deleted_at IS NULL")?
        .query_row([Day(day)], |row| row.get(0))
}

/// What `close_day` does to the set.
fn close(tx: &Transaction, now: Timestamp, day: Date) -> rusqlite::Result<()> {
    let is_full = is_full(tx, day)?;
    if is_full == Some(true) {
        return Ok(());
    }
    let has_topics = !chosen(tx)?.is_empty();
    let size = set_size(tx, day)?;
    // Also when nobody has opened Home yet: picks would expire unseen.
    if size == 0 {
        if has_topics {
            note_refresh(tx, now, day, false)?;
        }
        return Ok(());
    }
    // A larger set is from "show more" too, in a version that did not note it yet.
    let taken = match has_topics && is_full.is_none() && size <= PICKS {
        true => take_back(tx, now, day)?,
        false => vec![],
    };
    fill_places(tx, now, day)?;
    keep_old_picks(tx, now, day, &taken)?;
    // It can be empty by now, when the feeds of all its picks were removed.
    note_refresh(tx, now, day, set_size(tx, day)? > 0)
}

struct Filled {
    had_started: bool,
    /// Whether nothing is left that could be picked. Known only after looking for it.
    is_exhausted: bool,
}

/// Starts the set of `today` with what is unfinished, and fills it up. Does nothing once the day
/// has started and is closed.
fn fill(tx: &Transaction, now: Timestamp, today: Date) -> rusqlite::Result<Filled> {
    reopen_for_new_topics(tx, now, today)?;
    if set_size(tx, today)? > 0 {
        let is_closed = is_full(tx, today)? == Some(true);
        return Ok(Filled {
            had_started: true,
            is_exhausted: !is_closed && fill_places(tx, now, today)?,
        });
    }
    forget_early_refresh(tx, now, today)?;
    // Sets of later days come from a wrong clock, and are left for their day.
    let mut unfinished = tx.prepare_cached(
        "SELECT article_id, max(first_day), reason, (SELECT id FROM feed WHERE id = feed_id)
         FROM daily_pick JOIN article_card ON article_card.id = article_id
         WHERE day < ?1 AND first_day > ?2 AND deleted_at IS NULL AND on_home
         GROUP BY article_id",
    )?;
    let days = [Day(today), Day(expired_day(today))];
    let rows = unfinished.query_map(days, |row| {
        Ok((row.get(0)?, row.get(1)?, Why::from_row(row)?))
    })?;
    let (unfinished, _) = collect_readable(rows)?;
    for (article, first_day, why) in &unfinished {
        add(tx, now, today, article, first_day, why)?;
    }
    Ok(Filled {
        had_started: false,
        is_exhausted: fill_places(tx, now, today)?,
    })
}

/// Whether the day is closed. `Some(false)` when it may only fill its free places: a refresh ended before its set was
/// started, topics were chosen after it was closed, or the user pressed "show more". `None` when none of these.
fn is_full(tx: &Transaction, day: Date) -> rusqlite::Result<Option<bool>> {
    tx.prepare_cached("SELECT is_full FROM closed_day WHERE day = ?1 AND deleted_at IS NULL")?
        .query_row([Day(day)], |row| row.get(0))
        .optional()
}

/// Notes that a refresh ended, or "show more", which allows the same. A day that is closed stays as it is.
fn note_refresh(
    tx: &Transaction,
    now: Timestamp,
    day: Date,
    is_full: bool,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO closed_day (id, day, updated_at, device_id, is_full)
         VALUES (?1, ?2, ?3, (SELECT id FROM device), ?4)
         ON CONFLICT (day) DO UPDATE SET
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             deleted_at = NULL,
             is_full = excluded.is_full
         WHERE deleted_at IS NOT NULL OR NOT is_full",
    )?
    .execute(params![Id(Uuid::now_v7()), Day(day), Time(now), is_full])?;
    Ok(())
}

/// Before the set of a day starts: a refresh that ended longer ago does not count, so the next one may change the
/// set. Neither does one from the future, when the clock went back.
fn forget_early_refresh(tx: &Transaction, now: Timestamp, day: Date) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE closed_day SET
             deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE day = ?1 AND deleted_at IS NULL AND NOT is_full AND updated_at NOT BETWEEN ?3 AND ?2",
    )?
    .execute(params![Day(day), Time(now), Time(now - JUST_NOW)])?;
    Ok(())
}

/// When the user chose topics after the day was closed, it takes picks into its free places until the next refresh
/// ends. Nothing is taken back for that. One that is no longer chosen does not count. Neither does a topic or a
/// closing from the future, by a clock that was ahead.
fn reopen_for_new_topics(tx: &Transaction, now: Timestamp, day: Date) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE closed_day SET
             is_full = 0, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE day = ?1 AND deleted_at IS NULL AND is_full AND EXISTS (
             SELECT 1 FROM interest
             WHERE kind = 'topic' AND deleted_at IS NULL
                 AND updated_at > closed_day.updated_at AND updated_at <= ?2
         )",
    )?
    .execute(params![Day(day), Time(now)])?;
    Ok(())
}

/// The IDs that a statement returns, without damaged ones.
fn ids(statement: &mut Statement, params: impl Params) -> rusqlite::Result<Vec<Uuid>> {
    let rows = statement.query_map(params, |row| Ok(row.get::<_, Id>(0)?.0))?;
    Ok(collect_readable(rows)?.0)
}

/// Takes the new picks of a day back that the user has not opened, saved or finished. Returns them.
fn take_back(tx: &Transaction, now: Timestamp, day: Date) -> rusqlite::Result<Vec<Uuid>> {
    let mut take = tx.prepare_cached(
        "UPDATE daily_pick SET
             deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE day = ?1 AND first_day = ?1 AND deleted_at IS NULL AND NOT EXISTS (
             SELECT 1 FROM item_state
             WHERE article_id = daily_pick.article_id AND deleted_at IS NULL
                 AND (read_at IS NOT NULL OR saved_at IS NOT NULL OR done_at IS NOT NULL)
         )
         RETURNING id",
    )?;
    ids(&mut take, params![Day(day), Time(now)])
}

/// Gives the places that are still free to the newest picks of those that were taken back. They can be too old to
/// be picked again.
fn keep_old_picks(
    tx: &Transaction,
    now: Timestamp,
    day: Date,
    taken: &[Uuid],
) -> rusqlite::Result<()> {
    if taken.is_empty() {
        return Ok(());
    }
    let missing = PICKS.saturating_sub(set_size(tx, day)?);
    let mut gone = tx.prepare_cached(
        "SELECT pick.id
         FROM daily_pick AS pick JOIN article_card ON article_card.id = article_id
         WHERE day = ?1 AND deleted_at IS NOT NULL AND on_home
         ORDER BY sort_date DESC, article_id DESC",
    )?;
    let gone = ids(&mut gone, [Day(day)])?;
    let kept = gone.into_iter().filter(|pick| taken.contains(pick));
    for pick in kept.take(missing as usize) {
        tx.prepare_cached(
            "UPDATE daily_pick SET deleted_at = NULL, updated_at = ?2 WHERE id = ?1",
        )?
        .execute(params![Id(pick), Time(now)])?;
    }
    Ok(())
}

/// Lets the turns of a feed count for the one that takes its place. Returns the picks, for `give_turns_back`.
pub(super) fn move_turns(
    tx: &Transaction,
    from: Uuid,
    to: Uuid,
    now: &Time,
) -> rusqlite::Result<Vec<Uuid>> {
    let mut give = tx.prepare_cached(
        "UPDATE daily_pick SET
             feed_id = ?2, updated_at = ?3, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1 AND deleted_at IS NULL
         RETURNING id",
    )?;
    ids(&mut give, params![Id(from), Id(to), now])
}

/// Gives a feed the turns that `move_turns` took from it, with the copies that later days made of those picks.
/// Only what one of `holders` has: another feed can have got the pick since then. Returns the picks.
pub(super) fn give_turns_back(
    tx: &Transaction,
    picks: &[Uuid],
    holders: &[Uuid],
    feed: Uuid,
    now: &Time,
) -> rusqlite::Result<Vec<Uuid>> {
    let mut give = tx.prepare_cached(
        "UPDATE daily_pick SET
             feed_id = ?3, updated_at = ?4, device_id = (SELECT id FROM device)
         WHERE feed_id = ?2 AND (article_id, first_day) = (
             SELECT article_id, first_day FROM daily_pick WHERE id = ?1
         )
         RETURNING id",
    )?;
    let mut given = vec![];
    for pick in picks {
        for holder in holders {
            given.extend(ids(
                &mut give,
                params![Id(*pick), Id(*holder), Id(feed), now],
            )?);
        }
    }
    Ok(given)
}

/// Picks for the free places of a day that has started. What the day has already counts as turns. Returns the
/// same as `pick`.
fn fill_places(tx: &Transaction, now: Timestamp, today: Date) -> rusqlite::Result<bool> {
    let missing = PICKS.saturating_sub(set_size(tx, today)?);
    if missing == 0 {
        return Ok(false);
    }
    pick(tx, now, today, missing, true)
}

/// Adds up to `count` new picks to the set of `today`. Returns whether there were fewer, so that
/// nothing is left. With chosen topics these and the important feeds take turns: see `rank`. Those start from
/// what the day has already, or from zero. When nothing recent is left, older articles of important feeds follow,
/// as without topics.
fn pick(
    tx: &Transaction,
    now: Timestamp,
    today: Date,
    count: u32,
    counts_taken: bool,
) -> rusqlite::Result<bool> {
    let day = Day(today);
    let mut missing = count as usize;
    let feeds = feeds_in_turn(tx, today)?;
    if let Some(feeds) = &feeds {
        let taken = match counts_taken {
            true => taken(tx, today, feeds)?,
            false => vec![],
        };
        let recent = recent(tx, now, today, feeds, usize::MAX)?;
        for pick in choose(&recent, &taken, now, missing) {
            let why = Why::new(pick.reason, pick.feed)?;
            add(tx, now, today, &Id(pick.article), &day, &why)?;
            missing -= 1;
        }
    }
    let older = candidates(tx, today, missing as u32)?;
    for article in &older {
        // Without topics the reason is worked out when it is shown.
        let feed = match &feeds {
            Some(feeds) => important_feed(tx, article.0, feeds)?,
            None => None,
        };
        let why = feed.map(|feed| Why::new(Reason::ImportantFeed, feed));
        add(
            tx,
            now,
            today,
            article,
            &day,
            &why.transpose()?.unwrap_or_default(),
        )?;
    }
    Ok(older.len() < missing)
}

/// Whether `pick` would find anything.
fn has_candidate(conn: &Connection, now: Timestamp, today: Date) -> rusqlite::Result<bool> {
    let has_recent = match feeds_in_turn(conn, today)? {
        Some(feeds) => !recent(conn, now, today, &feeds, 1)?.is_empty(),
        None => false,
    };
    Ok(has_recent || !candidates(conn, today, 1)?.is_empty())
}

/// What counts of a followed feed when picks are chosen.
struct InTurn {
    is_important: bool,
    /// The chosen topic that it stands for.
    topic: Option<&'static str>,
    last_pick: Option<Date>,
}

/// The feeds that can bring an article into Priority, or `None` when no topics are chosen.
fn feeds_in_turn(
    conn: &Connection,
    today: Date,
) -> rusqlite::Result<Option<HashMap<Uuid, InTurn>>> {
    let chosen: HashSet<_> = chosen(conn)?.into_iter().collect();
    if chosen.is_empty() {
        return Ok(None);
    }
    let last_picks = last_picks(conn, today)?;
    let feeds = followed(conn)?.into_iter().map(|feed| {
        let in_turn = InTurn {
            is_important: feed.is_important,
            topic: stands_for(&feed.topics, &chosen),
            last_pick: last_picks.get(&feed.id).copied(),
        };
        (feed.id, in_turn)
    });
    let feeds = feeds.filter(|(_, feed)| feed.is_important || feed.topic.is_some());
    Ok(Some(feeds.collect()))
}

/// The day of the newest pick of each feed. Those of later days come from a wrong clock.
fn last_picks(conn: &Connection, today: Date) -> rusqlite::Result<HashMap<Uuid, Date>> {
    let mut statement = conn.prepare_cached(
        "SELECT feed_id, max(first_day) FROM daily_pick
         WHERE feed_id IS NOT NULL AND first_day <= ?1 AND deleted_at IS NULL
         GROUP BY feed_id",
    )?;
    let picks = statement.query_map([Day(today)], |row| {
        Ok((row.get::<_, Id>(0)?.0, row.get::<_, Day>(1)?.0))
    })?;
    Ok(collect_readable(picks)?.0.into_iter().collect())
}

/// The turns that the set of a day has used up. A pick from before the topics is one of its important feed.
fn taken(
    conn: &Connection,
    day: Date,
    feeds: &HashMap<Uuid, InTurn>,
) -> rusqlite::Result<Vec<Taken>> {
    let mut statement = conn.prepare_cached(
        "SELECT article_id, reason IS NULL, reason, feed_id FROM daily_pick
         WHERE day = ?1 AND deleted_at IS NULL",
    )?;
    let picks = statement.query_map([Day(day)], |row| {
        let Id(article) = row.get(0)?;
        let (reason, feed) = match row.get(1)? {
            true => (
                Some(Reason::ImportantFeed),
                important_feed(conn, article, feeds)?,
            ),
            false => (
                or_missing(row, 2)?,
                or_missing(row, 3)?.map(|Id(feed)| feed),
            ),
        };
        Ok(reason
            .zip(feed)
            .map(|(reason, feed)| Taken { feed, reason }))
    })?;
    Ok(collect_readable(picks)?.0.into_iter().flatten().collect())
}

/// The oldest important feed of a story.
fn important_feed(
    conn: &Connection,
    story: Uuid,
    feeds: &HashMap<Uuid, InTurn>,
) -> rusqlite::Result<Option<Uuid>> {
    let is_important = |feed: &Uuid| feeds.get(feed).is_some_and(|feed| feed.is_important);
    Ok(feeds_of(conn, story)?.into_iter().find(is_important))
}

/// SQL for a story, by the name of its table, that no day up to `?1` has picked. A pick from more than a day before
/// its article was first seen comes from a clock that was behind, and does not count. When it was first seen is not
/// known if that is in the future.
macro_rules! never_picked {
    ($story:literal) => {
        concat!(
            "NOT EXISTS (
                 SELECT 1 FROM daily_pick
                 WHERE article_id = ",
            $story,
            ".id AND day <= ?1 AND deleted_at IS NULL
                     AND NOT ifnull(
                         date(",
            $story,
            ".first_seen, '-1 day') BETWEEN date(day, '+1 day') AND ?1, 0
                     )
             )"
        )
    };
}

/// A story, while its rows are read.
struct Story {
    id: Uuid,
    shown: Uuid,
    /// The earlier one of when its oldest article was published and first seen. The feed itself says when it was
    /// published, so that alone is not to be trusted.
    date: Timestamp,
    /// Its articles with their feeds, by what sorts them as `merge::members` does.
    members: Vec<(bool, String, Uuid, Uuid)>,
}

impl Story {
    /// What it stands for on either side. `None` when it is on neither.
    fn candidate(mut self, now: Timestamp, feeds: &HashMap<Uuid, InTurn>) -> Option<Candidate> {
        if now.duration_since(self.date) > RECENT {
            return None;
        }
        self.members.sort();
        let shown = self.shown;
        let turn = |id: Uuid, feed: &InTurn| Turn {
            feed: id,
            last_pick: feed.last_pick,
        };
        let members = || {
            let members = self.members.iter();
            members.filter_map(|(.., member, feed)| Some((*member, *feed, feeds.get(feed)?)))
        };
        let important = members()
            .find(|(.., feed)| feed.is_important)
            .map(|(_, id, feed)| turn(id, feed));
        // The feed that is shown goes first, and then the oldest.
        let topic = members()
            .filter(|(member, ..)| *member == shown)
            .chain(members())
            .find_map(|(_, id, feed)| Some((feed.topic?, turn(id, feed))));
        (important.is_some() || topic.is_some()).then_some(Candidate {
            id: self.id,
            important,
            topic,
            date: self.date,
        })
    }
}

/// Up to `most` stories of the last days that could be picked, under the same conditions as in `candidates`. They
/// are found by their place in the lists. A story is left out when that is too old and the date that counts here
/// is not: when only a loaded page, or the date of a change, says that it is older.
fn recent(
    conn: &Connection,
    now: Timestamp,
    today: Date,
    feeds: &HashMap<Uuid, InTurn>,
    most: usize,
) -> rusqlite::Result<Vec<Candidate>> {
    // `CROSS JOIN` keeps the order, in which the rows of a story stand together.
    let mut statement = conn.prepare_cached(concat!(
        "SELECT lead.id, ifnull(lead.shown_id, lead.id) AS shown, lead.first_seen,
             member.id AS member, member.first_seen AS member_seen, feed_id, published
         FROM article AS lead
         CROSS JOIN article AS member ON member.id = lead.id OR member.lead_id = lead.id
         CROSS JOIN item ON item.article_id = member.id
         WHERE lead.lead_id IS NULL AND lead.sort_date >= ?2 AND lead.first_seen >= ?2
             AND NOT EXISTS (
                 SELECT 1 FROM item_state
                 WHERE article_id = lead.id AND deleted_at IS NULL
                     AND (done_at IS NOT NULL OR is_old)
             ) AND ",
        never_picked!("lead"),
        "
         ORDER BY lead.sort_date DESC, lead.id DESC"
    ))?;
    let mut rows = statement.query(params![Day(today), Time(now - RECENT)])?;
    let mut found = vec![];
    let mut story: Option<Story> = None;
    while found.len() < most {
        let Some(row) = rows.next()? else {
            found.extend(story.and_then(|story| story.candidate(now, feeds)));
            break;
        };
        let Some((id, shown, seen, member, feed)) = readable(story_row(row))? else {
            continue;
        };
        if story.as_ref().is_none_or(|story| story.id != id) {
            let new = Story {
                id,
                shown,
                // One from the future was seen by a clock that was ahead.
                date: seen.min(now),
                members: vec![],
            };
            let ended = story.replace(new);
            found.extend(ended.and_then(|story| story.candidate(now, feeds)));
        }
        let Some(story) = &mut story else { continue };
        if member == id
            && let Some(Time(published)) = or_missing(row, "published")?
        {
            story.date = story.date.min(published);
        }
        let member_seen = or_missing(row, "member_seen")?.unwrap_or_default();
        story
            .members
            .push((member != id, member_seen, member, feed));
    }
    Ok(found)
}

fn story_row(row: &Row) -> rusqlite::Result<(Uuid, Uuid, Timestamp, Uuid, Uuid)> {
    let id = |column: &str| row.get(column).map(|Id(id)| id);
    let Time(seen) = row.get("first_seen")?;
    Ok((id("id")?, id("shown")?, seen, id("member")?, id("feed_id")?))
}

/// Why an article was picked, and the feed whose turn it was, as they are stored: a reason that this version does
/// not know goes along too. Both are null for a pick without topics.
#[derive(Default)]
struct Why {
    reason: Option<String>,
    feed: Option<Id>,
}

impl Why {
    fn new(reason: Reason, feed: Uuid) -> rusqlite::Result<Why> {
        Ok(Why {
            reason: Some(serde_json::to_string(&reason).map_err(to_sql_error)?),
            feed: Some(Id(feed)),
        })
    }

    /// From the third and the fourth column. The query has to leave out a feed that does not exist, or the copy
    /// could not be written.
    fn from_row(row: &Row) -> rusqlite::Result<Why> {
        Ok(Why {
            reason: or_missing(row, 2)?,
            feed: or_missing(row, 3)?,
        })
    }
}

/// Only a topic of our list, so that nothing else ever stands there.
impl FromSql for Reason {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Stored {
            ImportantFeed,
            Topic(String),
        }
        match Json::column_result(value)?.0 {
            Stored::ImportantFeed => Ok(Reason::ImportantFeed),
            Stored::Topic(id) => {
                let topic = catalogue::topic(&id).ok_or(FromSqlError::InvalidType)?;
                Ok(Reason::Topic(&topic.id))
            }
        }
    }
}

fn add(
    tx: &Transaction,
    now: Timestamp,
    today: Date,
    article: &Id,
    first_day: &Day,
    why: &Why,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO daily_pick (
             id, article_id, day, first_day, updated_at, device_id, reason, feed_id
         )
         VALUES (?1, ?2, ?3, ?4, ?5, (SELECT id FROM device), ?6, ?7)
         ON CONFLICT (article_id, day) DO UPDATE SET
             first_day = iif(
                 deleted_at IS NULL, min(first_day, excluded.first_day), excluded.first_day
             ),
             reason = iif(deleted_at IS NULL, ifnull(reason, excluded.reason), excluded.reason),
             feed_id = iif(
                 deleted_at IS NULL AND reason IS NOT NULL, feed_id, excluded.feed_id
             ),
             updated_at = excluded.updated_at,
             device_id = excluded.device_id,
             deleted_at = NULL",
    )?
    .execute(params![
        Id(Uuid::now_v7()),
        article,
        Day(today),
        first_day,
        Time(now),
        why.reason,
        why.feed
    ])?;
    Ok(())
}

/// Moves the picks of an article to the one that stands for it now, for the same days. If they stayed,
/// a story would count twice.
pub(super) fn move_picks(tx: &Transaction, from: Uuid, to: Uuid) -> rusqlite::Result<()> {
    let mut picks = tx.prepare_cached(
        "SELECT day, first_day, reason, (SELECT id FROM feed WHERE id = feed_id)
         FROM daily_pick WHERE article_id = ?1 AND deleted_at IS NULL",
    )?;
    let rows = picks.query_map([Id(from)], |row| {
        Ok((row.get(0)?, row.get(1)?, Why::from_row(row)?))
    })?;
    let (picks, _) = collect_readable(rows)?;
    for (Day(day), first_day, why) in &picks {
        add(tx, Timestamp::now(), *day, &Id(to), first_day, why)?;
    }
    drop_picks(tx, from)
}

/// Takes an article out of the daily sets, so that it can be picked again.
pub(super) fn drop_picks(tx: &Transaction, article: Uuid) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE daily_pick SET
             deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE article_id = ?1 AND deleted_at IS NULL",
    )?
    .execute(params![Id(article), Time(Timestamp::now())])?;
    Ok(())
}

/// The newest articles that could be picked: none that was picked before.
fn candidates(conn: &Connection, today: Date, count: u32) -> rusqlite::Result<Vec<Id>> {
    if count == 0 {
        return Ok(vec![]);
    }
    let find = |sql: &str| -> rusqlite::Result<Vec<Id>> {
        conn.prepare_cached(sql)?
            .query_map(params![Day(today), count], |row| row.get(0))?
            .collect()
    };
    // Usually they are among the newest articles, and no other has to be read.
    let newest = find(concat!(
        "SELECT id FROM article_card
         WHERE id IN (
             SELECT id FROM article WHERE lead_id IS NULL
             ORDER BY sort_date DESC, id DESC
             LIMIT 1000
         ) AND NOT done AND important AND ",
        never_picked!("article_card"),
        "
         ORDER BY sort_date DESC, id DESC
         LIMIT ?2"
    ))?;
    if newest.len() == count as usize {
        return Ok(newest);
    }
    // From the important feeds, or every article would be read when none is left. `CROSS JOIN` keeps
    // that order. The view would look for the important feeds of each article once more.
    find(concat!(
        "SELECT id FROM article
         WHERE lead_id IS NULL AND id IN (
             SELECT article_id
             FROM subscription CROSS JOIN item USING (feed_id)
             WHERE important AND deleted_at IS NULL
             UNION ALL
             SELECT lead_id FROM article AS member
             WHERE lead_id IS NOT NULL AND EXISTS (
                 SELECT 1 FROM item JOIN subscription USING (feed_id)
                 WHERE article_id = member.id AND important AND deleted_at IS NULL
             )
         ) AND NOT EXISTS (
             SELECT 1 FROM item_state
             WHERE article_id = article.id AND deleted_at IS NULL
                 AND (done_at IS NOT NULL OR is_old)
         ) AND ",
        never_picked!("article"),
        "
         ORDER BY sort_date DESC, id DESC
         LIMIT ?2"
    ))
}

/// The first parameters of a paged query. Without a cursor they are `NULL`, for which the queries
/// use a blob: SQLite sorts it after every text, so that even damaged dates come before it.
pub(super) fn start_date(cursor: Option<Cursor>) -> Option<Time> {
    cursor.map(|cursor| Time(cursor.sort_date))
}

pub(super) fn start_id(cursor: Option<Cursor>) -> Option<Id> {
    cursor.map(|cursor| Id(cursor.id))
}

/// Reads one page from a query that starts at a cursor, and counts the damaged articles in it.
fn page(conn: &Connection, sql: &str, params: impl Params) -> rusqlite::Result<(Page, usize)> {
    // The extra one tells that there is a next page.
    let (mut items, skipped) = cards(conn, sql, params, PAGE + 1, List::Other)?;
    let has_next = items.len() > PAGE as usize;
    items.truncate(PAGE as usize);
    let last = items.last().filter(|_| has_next);
    let next = last.map(|last| Cursor {
        sort_date: last.sort_date,
        id: last.id,
    });
    let page = Page {
        items,
        next,
        moment: None,
    };
    Ok((page, skipped))
}

/// A date as text, which sorts by time.
pub(super) struct Day(pub Date);

impl ToSql for Day {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        self.0.to_string().to_sql(to)
    }
}

impl FromSql for Day {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        parse(value).map(Day)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;
    use std::time::Instant;

    use super::super::TestStore;
    use super::*;
    use crate::settings::{Interval, Settings};
    use crate::store::ListId;

    /// How many steps of SQLite are counted at once.
    const STEPS: u64 = 100;

    /// 1,000 feeds with 100 articles each, the first of which is there already. 5,000 stories are in
    /// two feeds. All in one write, because Windows is slow at each.
    const LIBRARY: &str = "
        BEGIN;
        INSERT INTO feed (id, url, title)
            WITH RECURSIVE n (n) AS (SELECT 2 UNION ALL SELECT n + 1 FROM n WHERE n < 1000)
            SELECT CAST(printf('%016d', n) AS BLOB), 'https://feed-' || n || '.example/', 'Feed'
            FROM n;
        INSERT INTO subscription (id, feed_id, updated_at, device_id)
            SELECT id, id, '', x'' FROM feed WHERE rowid > 1;
        CREATE TEMP TABLE entry AS
            WITH RECURSIVE n (n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM n WHERE n < 94999)
            SELECT n AS story, n AS number, n % 1000 AS feed FROM n
            UNION ALL
            SELECT n, 100000 + n, (n + 999) % 1000 FROM n WHERE n < 5000;
        INSERT INTO article (id, first_seen, sort_date, title, page_key, lead_id)
            SELECT CAST(printf('%016d', number) AS BLOB), '2026-01-01T00:00:00.000000000Z',
                strftime('%Y-%m-%dT%H:%M:%S.000000000Z', '2026-01-01', story || ' minutes'),
                'Story ' || story, 'https://news.example/' || story,
                iif(number = story, NULL, CAST(printf('%016d', story) AS BLOB))
            FROM entry;
        INSERT INTO item (feed_id, item_key, article_id, fingerprint)
            SELECT feed.id, number, CAST(printf('%016d', number) AS BLOB), 0
            FROM entry JOIN feed ON feed.rowid = entry.feed + 1;
        INSERT INTO article_tag (article_id, source, position, display, key)
            SELECT CAST(printf('%016d', number) AS BLOB), 'feed', value,
                'Tag ' || (story + value * 7) % 500, 'tag ' || (story + value * 7) % 500
            FROM entry, json_each('[0,1,2,3,4]');
        DROP TABLE entry;
        COMMIT;";

    /// The limits are about a tenth above what it took when they were set. The count is always the
    /// same, so more means that a query reads what it did not before. A new version of SQLite can
    /// change it a little. A million steps took about 20 ms in a release build, and 60 ms here.
    #[test]
    fn home_reads_little_of_100_000_articles() {
        static TAKEN: AtomicU64 = AtomicU64::new(0);
        let store = TestStore::new();
        let first = store
            .add_feed(&"https://feed-1.example/".parse().unwrap(), "Feed", None)
            .unwrap();
        let change = |sql: &str| store.conn().execute_batch(sql).unwrap();
        change(LIBRARY);
        let counting = || {
            TAKEN.fetch_add(STEPS, Ordering::Relaxed);
            false
        };
        // `unread` has a connection of its own.
        for mut conn in [store.conn(), store.counts()] {
            conn.progress_handler(STEPS as i32, Some(counting)).unwrap();
        }
        let measure = |what: &str, limit: u64, load: &dyn Fn()| {
            let before = TAKEN.load(Ordering::Relaxed);
            let start = Instant::now();
            load();
            let took = start.elapsed();
            let taken = TAKEN.load(Ordering::Relaxed) - before;
            println!("{what}: {taken} steps, {took:?}");
            assert!(taken <= limit, "{what}: {taken} steps");
        };
        let now = "2026-12-27T12:00:00Z".parse().unwrap();
        let day = "2026-12-27".parse().unwrap();
        let home = || drop(store.home(now, day, None).unwrap());
        measure("no important feed", 950_000, &home);
        store.set_feed_important(first, true).unwrap();
        measure("one important feed", 1_150_000, &home);
        change("UPDATE subscription SET important = 1");
        measure("all feeds important", 875_000, &home);
        // The same, with all feeds in a topic and three days full of news: 1,440 stories for each.
        change(
            "ALTER TABLE article ADD COLUMN seen TEXT;
             UPDATE article SET seen = first_seen, first_seen = sort_date;
             UPDATE subscription SET topic = 'rust', topic_at = ''",
        );
        store.set_topics(&["programming"]).unwrap();
        let end = "2026-03-07T23:00:00Z".parse().unwrap();
        let last = "2026-03-07".parse().unwrap();
        measure("topics chosen", 1_160_000, &|| {
            assert_eq!(store.home(end, last, None).unwrap().priority.len(), 10);
        });
        store.set_topics(&[]).unwrap();
        change(
            "UPDATE article SET first_seen = seen;
             ALTER TABLE article DROP COLUMN seen;
             DELETE FROM daily_pick WHERE day = '2026-03-07';
             DELETE FROM interest",
        );
        change(
            "INSERT INTO daily_pick (id, article_id, day, first_day, updated_at, device_id)
             SELECT randomblob(16), id, '2026-01-01', '2026-01-01', '', x'' FROM article",
        );
        measure("all picked before", 6_450_000, &home);
        measure("nothing saved", 1_000, &|| drop(store.saved(None).unwrap()));
        let list = |what: &str, limit: u64, list: ListId| {
            measure(what, limit, &|| {
                drop(store.articles_in(list, None).unwrap())
            });
        };
        let folder_with = |count: u32| {
            let folder = store.create_folder(None, "Folder").unwrap();
            let places = "INSERT INTO folder_feed
                    (id, folder_id, feed_id, position, updated_at, device_id)
                SELECT randomblob(16), ?1, id, 'V', '', x'' FROM feed WHERE rowid <= ?2";
            let conn = store.conn();
            conn.execute(places, params![Id(folder), count]).unwrap();
            ListId::Folder(folder)
        };
        let (some, all) = (folder_with(50), folder_with(1_000));
        list("list of one feed", 200_000, ListId::Feed(first));
        list("list of 50 feeds", 745_000, some);
        list("list of all feeds", 790_000, all);
        measure("unread", 2_350_000, &|| drop(store.unread().unwrap()));
        measure("feeds", 46_000, &|| drop(store.feed_infos().unwrap()));
        measure("settings", 1_000, &|| {
            let changed = Settings {
                interval: Interval::H24,
                ..Settings::default()
            };
            store.save_settings(&changed).unwrap();
        });
        change(
            "INSERT INTO item_state (id, article_id, done_at, updated_at, device_id)
             SELECT randomblob(16), id, '', '', x'' FROM article WHERE rowid > 1",
        );
        measure("almost everything done", 6_450_000, &home);
        change(
            "INSERT INTO item_state (id, article_id, done_at, updated_at, device_id)
             SELECT randomblob(16), id, '', '', x'' FROM article WHERE rowid = 1",
        );
        measure("everything done", 3_250_000, &home);
        list("list with everything done", 2_325_000, all);
        change("UPDATE item_state SET saved_at = '' WHERE rowid <= 10000");
        measure("10,000 saved", 1_000_000, &|| {
            drop(store.saved(None).unwrap())
        });
    }
}
