//! The feeds that a sync server has, and what was decided about those that only one side has: the table `server_feed`.
//!
//! What is noted is compared with the list of the server, all in one transaction with what follows from it. Whether
//! the user follows a feed is never noted, but read each time. So whatever they do between two syncs, or while one
//! waits for an answer, counts.
//!
//! Each function that writes for a sync or an answer of the user takes the `Server::id` that they began with, and
//! gives `None` when that is not the connection any more.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use rusqlite::types::{FromSql, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::address::spelling_key;
use super::feeds::unfollow;
use super::folders::{add_outlines, shareable};
use super::sync::server;
use super::{Id, Link, NewFeed, Outline, Store, StoreError, Time, collect_readable, or_missing};
use crate::extract::metadata::{host_of, without_login};
use crate::hash::fnv1a;
use crate::opml::shown_name;
use crate::pipeline::has_come;
use crate::store::FeedError;
use crate::sync::protocol::{FeedId, Feeds, Kind, Print, ServerFeed};

/// How many new feeds may come from the server in `WINDOW` without a yes of the user.
const MAX_NEW: usize = 100;
const WINDOW: SignedDuration = SignedDuration::from_hours(7 * 24);
/// After the first time that the server did not take a feed. Each wait is twice the one before.
const FIRST_WAIT: Duration = Duration::from_secs(60 * 60);
const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);
/// After so many times, which is more than a week, a feed stays only here.
const MAX_FAILURES: u32 = 14;
/// How long after it was sent a feed can be found by its title: see `Ours::sent_as`.
const JUST_SENT: SignedDuration = SignedDuration::from_hours(1);

/// What the first sync does with what only this side has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// It goes to the server.
    Both,
    /// It stays only here.
    Take,
}

/// What came from the server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Taken {
    /// How many feeds the user follows since then.
    pub added: usize,
    /// How many are there and wait for the user, because more than 100 came in 7 days.
    pub waiting: usize,
}

/// What both sides have, before the user chooses what the first sync does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    /// How many feeds the user follows, and how many the server has.
    pub here: usize,
    pub there: usize,
    /// How many of ours the server has.
    pub shared: usize,
    /// How many would come from the server with either choice.
    pub new: usize,
    /// Those that `Choice::Both` would send.
    pub to_send: Vec<Uuid>,
    /// Those that it would send later, once they answer.
    pub unanswered: Vec<Uuid>,
    /// How many are never sent, because they are private or at home.
    pub left_out: usize,
}

/// A feed as it is sent. It has no `Debug`, because an address can hold a secret that nobody noticed.
pub struct ToSend {
    pub url: Url,
    pub folder: Option<String>,
}

/// A feed that is only on the server and waits for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingFeed {
    /// Of this feed at this address, so that a yes never counts for another one.
    pub id: String,
    /// Of its address, whose rest may hold a token.
    pub host: String,
}

/// What the user can be told or asked about the feeds of the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerFeeds {
    /// The `Server::id` for which the answers count.
    pub connection: Uuid,
    /// Those that the user follows and that were removed there. They stay until the user answers.
    pub gone: Vec<Uuid>,
    pub waiting: Vec<WaitingFeed>,
    /// Those that are private or at home and that the server has or may have, because they were not so before. They
    /// can only be removed there.
    pub known_private: Vec<Uuid>,
    /// Those that the server did not take, however often they were sent. They stay only here.
    pub not_taken: Vec<Uuid>,
}

/// The column `state`. A row with an ID there is one that the server had in its last list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// The server has it. Without a feed of ours it waits for the user, or has their yes when `taken_at` is set.
    There,
    /// It is to be sent, or was, and is not there yet.
    Sending,
    /// It stays only here.
    Stays,
    /// It was removed there, and the user has not answered.
    Gone,
    /// It stays only there, because it was removed here or never let in. That holds also when it is missing there
    /// for a while.
    Left,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::There => "there",
            State::Sending => "sending",
            State::Stays => "stays",
            State::Gone => "gone",
            State::Left => "left",
        }
    }
}

impl ToSql for State {
    fn to_sql(&self, to: rusqlite::types::Assign) -> rusqlite::Result<()> {
        self.name().to_sql(to)
    }
}

/// One that we do not know sends nothing and brings nothing.
impl FromSql for State {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let name = value.as_str()?;
        let all = [State::There, State::Sending, State::Gone, State::Left];
        let found = all.into_iter().find(|state| state.name() == name);
        Ok(found.unwrap_or(State::Stays))
    }
}

/// A row of `server_feed`.
struct Row {
    id: i64,
    there_id: Option<FeedId>,
    there_url: Option<Url>,
    feed: Option<Uuid>,
    state: State,
    taken_at: Option<Timestamp>,
    sent_at: Option<Timestamp>,
    failures: u32,
    next_at: Option<Timestamp>,
    /// Whether the list has it.
    is_listed: bool,
}

impl Row {
    /// The feeds of others that wait for the user, or have their yes.
    fn is_waiting(&self) -> bool {
        self.state == State::There && self.feed.is_none()
    }

    /// Whether the user, once they do not follow it any more, removed something that the server has or may have.
    fn was_there(&self) -> bool {
        match self.state {
            State::There | State::Left => true,
            State::Sending => self.sent_at.is_some(),
            State::Stays | State::Gone => false,
        }
    }

    fn waiting_id(&self) -> String {
        let id = self.there_id.as_ref().map_or("", FeedId::as_str);
        let url = self.there_url.as_ref().map_or("", Url::as_str);
        format!("{:016x}", fnv1a(format!("{id} {url}").as_bytes()))
    }
}

fn rows(conn: &Connection) -> rusqlite::Result<Vec<Row>> {
    let mut statement = conn.prepare_cached(
        "SELECT id, there_id, there_url, feed_id, state, taken_at, sent_at, failures, next_at
         FROM server_feed ORDER BY id",
    )?;
    let rows = statement.query_map([], |row| {
        let there_id: Option<String> = or_missing(row, "there_id")?;
        let time = |column: &str| super::feeds::time(row, column);
        Ok(Row {
            id: row.get("id")?,
            there_id: there_id.and_then(|id| FeedId::parse(&id)),
            there_url: or_missing(row, "there_url")?.map(|Link(url)| url),
            feed: row.get::<_, Option<Id>>("feed_id")?.map(|Id(id)| id),
            state: row.get("state")?,
            taken_at: time("taken_at")?,
            sent_at: time("sent_at")?,
            failures: or_missing(row, "failures")?.unwrap_or_default(),
            next_at: time("next_at")?,
            is_listed: false,
        })
    })?;
    Ok(collect_readable(rows)?.0)
}

/// Every feed that is stored, and which of them are followed.
struct Ours {
    feeds: HashMap<Uuid, (Url, bool)>,
    /// Those that are followed first, then in the order in which they were added.
    by_url: HashMap<String, Uuid>,
    by_spelling: HashMap<String, Vec<Uuid>>,
}

impl Ours {
    fn load(conn: &Connection) -> rusqlite::Result<Ours> {
        let mut statement = conn.prepare_cached(
            "SELECT feed.id, url, subscription.id IS NOT NULL AND deleted_at IS NULL AS is_followed
             FROM feed LEFT JOIN subscription ON feed_id = feed.id
             ORDER BY is_followed DESC, feed.id",
        )?;
        let all = statement.query_map([], |row| {
            Ok((
                row.get::<_, Id>(0)?.0,
                row.get::<_, Link>(1)?.0,
                row.get(2)?,
            ))
        })?;
        let mut ours = Ours {
            feeds: HashMap::new(),
            by_url: HashMap::new(),
            by_spelling: HashMap::new(),
        };
        for (id, url, is_followed) in collect_readable(all)?.0 {
            ours.by_url.entry(url.as_str().into()).or_insert(id);
            ours.by_spelling
                .entry(spelling_key(&url))
                .or_default()
                .push(id);
            ours.feeds.insert(id, (url, is_followed));
        }
        Ok(ours)
    }

    fn is_followed(&self, feed: Uuid) -> bool {
        self.feeds.get(&feed).is_some_and(|(_, followed)| *followed)
    }

    /// The one with this address, or with another spelling of it. One that is followed comes first. One that is
    /// not must have the same login: with another one it is a feed that somebody else pays for.
    fn at(&self, url: &Url) -> Option<Uuid> {
        let exact = self.by_url.get(url.as_str()).copied();
        if let Some(exact) = exact.filter(|feed| self.is_followed(*feed)) {
            return Some(exact);
        }
        let alike = self
            .by_spelling
            .get(&spelling_key(url))
            .into_iter()
            .flatten();
        let mut alike = alike.copied().filter(|feed| {
            let (own, is_followed) = &self.feeds[feed];
            *is_followed || (own.username(), own.password()) == (url.username(), url.password())
        });
        let first = alike.next();
        // Those that are followed stand first.
        first
            .filter(|feed| self.is_followed(*feed))
            .or(exact)
            .or(first)
    }
}

/// A feed that comes from the server, under each ID and address that it has there.
struct Arrival<'a> {
    theirs: Vec<&'a ServerFeed>,
    /// The address under which it is followed here.
    url: Url,
    /// When the user said yes to it.
    allowed_at: Option<Timestamp>,
}

/// How many new feeds may come in.
#[derive(Clone, Copy)]
enum Room {
    /// As many as the user saw before they chose.
    Seen(usize),
    /// `MAX_NEW` in the time since the user last let some in, or in `WINDOW`.
    Since(Option<Timestamp>),
}

/// Compares the list of the server with what is stored, and does all that follows from it.
struct Taking<'a> {
    tx: &'a Transaction<'a>,
    now: Timestamp,
    feeds: &'a Feeds,
    ours: Ours,
    rows: Vec<Row>,
    /// Which of `rows` are those of a feed.
    by_feed: HashMap<Uuid, Vec<usize>>,
    /// In the order of the list, by the spelling of their addresses.
    arrivals: Vec<Arrival<'a>>,
    arriving: HashMap<String, usize>,
}

impl<'a> Taking<'a> {
    fn new(
        tx: &'a Transaction<'a>,
        now: Timestamp,
        feeds: &'a Feeds,
    ) -> rusqlite::Result<Taking<'a>> {
        let rows = rows(tx)?;
        let mut by_feed: HashMap<_, Vec<_>> = HashMap::new();
        for (at, row) in rows.iter().enumerate() {
            if let Some(feed) = row.feed {
                by_feed.entry(feed).or_default().push(at);
            }
        }
        Ok(Taking {
            tx,
            now,
            feeds,
            ours: Ours::load(tx)?,
            rows,
            by_feed,
            arrivals: vec![],
            arriving: HashMap::new(),
        })
    }

    fn run(mut self, room: Room) -> Result<Taken, StoreError> {
        let mut open = self.known()?;
        // By the address that is noted, also for one whose ID there is another one now.
        let mut noted: HashMap<String, Vec<usize>> = HashMap::new();
        for (at, row) in self.rows.iter().enumerate() {
            if let Some(url) = row.there_url.as_ref().filter(|_| !row.is_listed) {
                noted.entry(spelling_key(url)).or_default().push(at);
            }
        }
        let mut left = vec![];
        for their in open.drain(..) {
            let same = noted.get(&spelling_key(&their.url)).into_iter().flatten();
            let row = same.copied().find(|at| !self.rows[*at].is_listed);
            let noted = row.and_then(|at| self.rows[at].feed);
            let feed = self
                .ours_of(noted, their)
                .or_else(|| self.ours.at(&their.url));
            if !self.settle(their, row, feed)? {
                left.push(their);
            }
        }
        let sent_as = self.sent_as(&left)?;
        for (at, their) in left.into_iter().enumerate() {
            match sent_as.get(&at) {
                Some(row) => self.bind(their, Some(*row), self.rows[*row].feed, State::There)?,
                None => self.arrives(their, None),
            }
        }
        self.end_missing()?;
        self.end_sending()?;
        self.let_in(room)
    }

    /// Finds those whose ID and address are known, and gives the others. An ID with another address is another
    /// feed.
    fn known(&mut self) -> Result<Vec<&'a ServerFeed>, StoreError> {
        let by_id = self.rows.iter().enumerate();
        let by_id = by_id.filter_map(|(at, row)| Some((row.there_id.clone()?, at)));
        let by_id: HashMap<_, _> = by_id.collect();
        // They are there, whatever they are.
        for id in &self.feeds.unusable {
            if let Some(at) = by_id.get(id) {
                self.rows[*at].is_listed = true;
            }
        }
        let mut open = vec![];
        for their in &self.feeds.feeds {
            let Some(at) = by_id.get(&their.id).copied() else {
                open.push(their);
                continue;
            };
            let row = &self.rows[at];
            let is_same = |url: &Url| spelling_key(url) == spelling_key(&their.url);
            if !row.there_url.as_ref().is_some_and(is_same) {
                let sql = "UPDATE server_feed SET there_id = NULL WHERE id = ?1";
                self.tx.prepare_cached(sql)?.execute([row.id])?;
                self.rows[at].there_id = None;
                open.push(their);
                continue;
            }
            let feed = self.ours_of(row.feed, their);
            if !self.settle(their, Some(at), feed)? {
                self.arrives(their, Some(at));
            }
        }
        Ok(open)
    }

    /// Ours for one of theirs: the one in its row, unless the user follows only another spelling of it.
    fn ours_of(&self, noted: Option<Uuid>, their: &ServerFeed) -> Option<Uuid> {
        let is_followed = |feed: &Uuid| self.ours.is_followed(*feed);
        let followed = noted.filter(is_followed);
        let other = || self.ours.at(&their.url).filter(is_followed);
        followed.or_else(other).or(noted)
    }

    /// Notes one of theirs that belongs to what is known. False when it is new here, and nothing is noted then. `row`
    /// is that of this feed there, and `feed` ours.
    fn settle(
        &mut self,
        their: &'a ServerFeed,
        row: Option<usize>,
        feed: Option<Uuid>,
    ) -> Result<bool, StoreError> {
        let of_feed = feed.and_then(|feed| self.by_feed.get(&feed));
        let mut of_feed = of_feed.into_iter().flatten().copied();
        // What says why our feed is not there turns into what says that it is.
        let own = row.or_else(|| of_feed.clone().find(|at| !self.rows[*at].is_listed));
        if feed.is_some_and(|feed| self.ours.is_followed(feed)) {
            self.bind(their, own, feed, State::There)?;
            return Ok(true);
        }
        let is_left = of_feed.any(|at| self.rows[at].was_there())
            || own.is_some_and(|at| self.rows[at].state == State::Left);
        if is_left {
            self.bind(their, own, feed, State::Left)?;
        } else if let Some(at) = own
            && self.rows[at].is_waiting()
        {
            // With another ID. It goes on waiting.
            self.bind(their, own, None, State::There)?;
            self.arrives(their, own);
            return Ok(true);
        }
        Ok(is_left)
    }

    fn bind(
        &mut self,
        their: &ServerFeed,
        row: Option<usize>,
        feed: Option<Uuid>,
        state: State,
    ) -> rusqlite::Result<()> {
        let Some(at) = row else {
            return self.insert(their, feed, state, None);
        };
        let row = &mut self.rows[at];
        row.is_listed = true;
        let is_same = row.there_id.as_ref() == Some(&their.id)
            && row.there_url.as_ref() == Some(&their.url)
            && (row.feed, row.state) == (feed, state);
        if is_same {
            return Ok(());
        }
        row.there_id = Some(their.id.clone());
        row.there_url = Some(their.url.clone());
        (row.feed, row.state) = (feed, state);
        // Only a damaged row, which was not read, can have this ID too.
        let sql = "DELETE FROM server_feed WHERE there_id = ?1 AND id <> ?2";
        self.tx
            .prepare_cached(sql)?
            .execute(params![their.id.as_str(), row.id])?;
        self.tx
            .prepare_cached(
                "UPDATE server_feed SET
                     there_id = ?2, there_url = ?3, feed_id = ?4, state = ?5,
                     seen_at = ifnull(seen_at, ?6), failures = 0, next_at = NULL
                 WHERE id = ?1",
            )?
            .execute(params![
                row.id,
                their.id.as_str(),
                their.url.as_str(),
                feed.map(Id),
                state,
                Time(self.now)
            ])?;
        Ok(())
    }

    fn insert(
        &mut self,
        their: &ServerFeed,
        feed: Option<Uuid>,
        state: State,
        taken_at: Option<Timestamp>,
    ) -> rusqlite::Result<()> {
        self.tx
            .prepare_cached(
                "INSERT INTO server_feed (there_id, there_url, feed_id, state, seen_at, taken_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (there_id) DO UPDATE SET
                     there_url = excluded.there_url, feed_id = excluded.feed_id,
                     state = excluded.state, taken_at = excluded.taken_at",
            )?
            .execute(params![
                their.id.as_str(),
                their.url.as_str(),
                feed.map(Id),
                state,
                Time(self.now),
                taken_at.map(Time)
            ])?;
        if let Some(feed) = feed {
            let rows = self.by_feed.entry(feed).or_default();
            rows.push(self.rows.len());
        }
        self.rows.push(Row {
            id: self.tx.last_insert_rowid(),
            there_id: Some(their.id.clone()),
            there_url: Some(their.url.clone()),
            feed,
            state,
            taken_at,
            sent_at: None,
            failures: 0,
            next_at: None,
            is_listed: true,
        });
        Ok(())
    }

    /// `row` is that of one that waits already.
    fn arrives(&mut self, their: &'a ServerFeed, row: Option<usize>) {
        let mut allowed_at = None;
        if let Some(at) = row {
            self.rows[at].is_listed = true;
            allowed_at = self.rows[at].taken_at;
        }
        let next = self.arrivals.len();
        let at = *self
            .arriving
            .entry(spelling_key(&their.url))
            .or_insert(next);
        if at == next {
            // One that was removed here comes back as itself.
            let own = self
                .ours
                .at(&their.url)
                .map(|feed| &self.ours.feeds[&feed].0);
            self.arrivals.push(Arrival {
                theirs: vec![],
                url: own.unwrap_or(&their.url).clone(),
                allowed_at: None,
            });
        }
        let arrival = &mut self.arrivals[at];
        arrival.theirs.push(their);
        arrival.allowed_at = arrival.allowed_at.or(allowed_at);
    }

    /// Which of these new ones is one of ours that was just sent, by its place in `new`, with the row of ours. A
    /// server follows a redirect and then calls the feed by its new address, and without this both would be here.
    /// It must have the title of ours, and be at the same host or where ours leads. If that is so for several, on
    /// either side, none is meant.
    fn sent_as(&self, new: &[&ServerFeed]) -> rusqlite::Result<HashMap<usize, usize>> {
        let just_sent = |row: &Row| {
            let sent_at = row
                .sent_at
                .filter(|_| row.state == State::Sending && !row.is_listed);
            sent_at.is_some_and(|at| self.now.duration_since(at).abs() < JUST_SENT)
        };
        let mut found: Vec<(usize, usize)> = vec![];
        for (at, row) in self.rows.iter().enumerate() {
            let feed = row
                .feed
                .filter(|feed| just_sent(row) && self.ours.is_followed(*feed));
            let Some(feed) = feed else { continue };
            let sql = "SELECT title, moved_to FROM feed LEFT JOIN fetch_state ON feed_id = id
                WHERE id = ?1";
            let mut statement = self.tx.prepare_cached(sql)?;
            let (title, moved_to): (Option<String>, Option<Link>) = statement
                .query_row([Id(feed)], |row| {
                    Ok((or_missing(row, 0)?, or_missing(row, 1)?))
                })?;
            let own = &self.ours.feeds[&feed].0;
            let title = title.and_then(|title| shown_name(&title, Some(own), |_, _| false));
            let hosts = [
                Some(host_of(own)),
                moved_to.as_ref().map(|Link(url)| host_of(url)),
            ];
            let is_same = |their: &ServerFeed| {
                title.is_some() && their.name == title && hosts.contains(&Some(host_of(&their.url)))
            };
            let same = new.iter().enumerate().filter(|(_, their)| is_same(their));
            found.extend(same.map(|(their, _)| (their, at)));
        }
        let mut times = HashMap::new();
        for (their, row) in &found {
            *times.entry((Some(*their), None)).or_insert(0) += 1;
            *times.entry((None, Some(*row))).or_insert(0) += 1;
        }
        found.retain(|(their, row)| {
            times[&(Some(*their), None)] == 1 && times[&(None, Some(*row))] == 1
        });
        Ok(found.into_iter().collect())
    }

    /// What was there and is not in the list. Only when the list is whole, and never when it is empty: that is
    /// how a server looks that is broken or was installed anew.
    fn end_missing(&mut self) -> rusqlite::Result<()> {
        let is_empty = self.feeds.feeds.is_empty() && self.feeds.unusable.is_empty();
        if !self.feeds.is_whole || is_empty {
            return Ok(());
        }
        let listed = self.rows.iter().filter(|row| row.is_listed);
        let listed: HashSet<_> = listed.filter_map(|row| row.feed).collect();
        for row in &self.rows {
            if row.is_listed || !matches!(row.state, State::There | State::Left) {
                continue;
            }
            let is_followed = row.feed.is_some_and(|feed| self.ours.is_followed(feed));
            let is_waiting = row.is_waiting();
            // The same feed is there under another address too.
            let is_double = row.feed.is_some_and(|feed| listed.contains(&feed));
            if is_waiting || is_double {
                let sql = "DELETE FROM server_feed WHERE id = ?1";
                self.tx.prepare_cached(sql)?.execute([row.id])?;
                continue;
            }
            let state = if is_followed {
                State::Gone
            } else {
                State::Left
            };
            if row.there_id.is_some() || row.state != state {
                let sql = "UPDATE server_feed SET there_id = NULL, state = ?2 WHERE id = ?1";
                self.tx
                    .prepare_cached(sql)?
                    .execute(params![row.id, state])?;
            }
        }
        Ok(())
    }

    /// What was sent since the last list and is not in this one.
    fn end_sending(&self) -> rusqlite::Result<()> {
        let theirs: HashSet<_> = self
            .feeds
            .feeds
            .iter()
            .map(|their| spelling_key(&their.url))
            .collect();
        for row in &self.rows {
            let is_open = row.sent_at.is_some() && row.next_at.is_none();
            if row.is_listed || row.state != State::Sending || !is_open {
                continue;
            }
            // What is there belongs to another one of ours, so this one would be sent for ever.
            let own = row.feed.and_then(|feed| self.ours.feeds.get(&feed));
            let is_double = own.is_some_and(|(url, _)| theirs.contains(&spelling_key(url)));
            let failures = if is_double { 0 } else { row.failures + 1 };
            let is_over = is_double || failures >= MAX_FAILURES;
            let state = if is_over {
                State::Stays
            } else {
                State::Sending
            };
            let wait = FIRST_WAIT.saturating_mul(1 << failures.saturating_sub(1).min(10));
            self.tx
                .prepare_cached(
                    "UPDATE server_feed SET state = ?2, failures = ?3, next_at = ?4 WHERE id = ?1",
                )?
                .execute(params![
                    row.id,
                    state,
                    failures,
                    Time(self.now + wait.min(MAX_WAIT))
                ])?;
        }
        Ok(())
    }

    /// Follows the new ones like those of an imported file, or lets them wait.
    fn let_in(mut self, room: Room) -> Result<Taken, StoreError> {
        let arrivals = std::mem::take(&mut self.arrivals);
        let (allowed, new): (Vec<_>, Vec<_>) = arrivals
            .into_iter()
            .partition(|one| one.allowed_at.is_some());
        let fits = match room {
            Room::Seen(seen) => new.len() <= seen.max(MAX_NEW),
            Room::Since(allowed_at) => {
                // The clock may have been ahead when one of these was noted.
                let allowed_at = allowed_at.filter(|at| *at <= self.now);
                let begin = allowed_at.unwrap_or_default().max(self.now - WINDOW);
                let is_new = |at: Timestamp| at > begin && at <= self.now;
                let came = self
                    .rows
                    .iter()
                    .filter(|row| row.taken_at.is_some_and(is_new));
                let came: HashSet<_> = came.filter_map(|row| row.feed).collect();
                new.len() + came.len() <= MAX_NEW
            }
        };
        let (come, wait) = match fits {
            true => (allowed.into_iter().chain(new).collect(), vec![]),
            false => (allowed, new),
        };
        self.follow(&come)?;
        let known = self.rows.iter().filter(|row| row.is_waiting());
        let known: HashSet<_> = known.filter_map(|row| row.there_id.clone()).collect();
        for their in wait.iter().flat_map(|one| &one.theirs) {
            if !known.contains(&their.id) {
                self.insert(their, None, State::There, None)?;
            }
        }
        Ok(Taken {
            added: come.len(),
            waiting: wait.len(),
        })
    }

    fn follow(&mut self, come: &[Arrival]) -> Result<(), StoreError> {
        if come.is_empty() {
            return Ok(());
        }
        let mut outlines = vec![];
        let mut folders: Vec<(&str, Vec<Outline>)> = vec![];
        let mut places = HashMap::new();
        for one in come {
            let mut names = one.theirs.iter().filter_map(|their| their.name.clone());
            let feed = Outline::Feed(NewFeed {
                url: one.url.clone(),
                name: names.next(),
                site: None,
            });
            let folder = one.theirs.iter().find_map(|their| their.folder.as_deref());
            let Some(folder) = folder else {
                outlines.push(feed);
                continue;
            };
            let at = *places.entry(folder).or_insert(folders.len());
            if at == folders.len() {
                folders.push((folder, vec![]));
            }
            folders[at].1.push(feed);
        }
        outlines.extend(folders.into_iter().map(|(name, children)| Outline::Folder {
            name: name.to_owned(),
            children,
        }));
        add_outlines(self.tx, &outlines)?;
        let ids = Ours::load(self.tx)?.by_url;
        for one in come {
            let feed = ids.get(one.url.as_str()).copied();
            for their in &one.theirs {
                let sql = "DELETE FROM server_feed WHERE there_id = ?1";
                self.tx.prepare_cached(sql)?.execute([their.id.as_str()])?;
                let taken_at = one.allowed_at.unwrap_or(self.now);
                self.insert(their, feed, State::There, Some(taken_at))?;
            }
        }
        Ok(())
    }
}

/// Which feeds may go to the server, and which are only not ready.
struct Sendable {
    /// Whatever an export would have too: neither private nor at home, and without a login.
    feeds: HashMap<Uuid, ToSend>,
    /// Those that never answered, that stopped, or whose name leads home now.
    unanswered: HashSet<Uuid>,
}

impl Sendable {
    fn load(conn: &Connection) -> Result<Sendable, StoreError> {
        // Once it answered, an interval was measured. It did so from a public address, because one at home needs a
        // permission, and with that it is not shareable.
        let mut statement = conn.prepare_cached(
            "SELECT feed_id FROM fetch_state
             WHERE interval_s IS NOT NULL AND stopped_at IS NULL AND last_error IS NOT ?1",
        )?;
        let answered = statement.query_map([FeedError::BlockedAddress], |row| {
            Ok(row.get::<_, Id>(0)?.0)
        })?;
        let answered: HashSet<_> = collect_readable(answered)?.0.into_iter().collect();
        let mut found = Sendable {
            feeds: HashMap::new(),
            unanswered: HashSet::new(),
        };
        for (feed, mut url, folder) in shareable(conn)? {
            if without_login(url.clone()) != url {
                continue;
            }
            if !answered.contains(&feed) {
                found.unanswered.insert(feed);
            }
            // No site ever gets it, so it says nothing that the server needs, and it can be a token.
            url.set_fragment(None);
            found.feeds.insert(feed, ToSend { url, folder });
        }
        Ok(found)
    }

    /// Those that go now, and those that go once they answer.
    fn to_send(&self, rows: &[Row]) -> (Vec<Uuid>, Vec<Uuid>) {
        let now = Timestamp::now();
        let is_due = |row: &Row| match row.sent_at {
            // Without the end of a wait, no list was seen since then.
            Some(_) => row.next_at.is_some() && has_come(row.next_at, now, MAX_WAIT),
            None => true,
        };
        let is_closed = |row: &&Row| row.state != State::Sending || !is_due(row);
        let closed: HashSet<_> = rows
            .iter()
            .filter(is_closed)
            .filter_map(|row| row.feed)
            .collect();
        let mut open: Vec<_> = self.feeds.keys().copied().collect();
        open.retain(|feed| !closed.contains(feed));
        open.sort_unstable();
        open.into_iter()
            .partition(|feed| !self.unanswered.contains(feed))
    }
}

/// Begins what writes for a connection. `None` when it is another one now, or when the user has yet to choose.
fn begin<'a>(
    conn: &'a mut Connection,
    connection: Uuid,
) -> rusqlite::Result<Option<Transaction<'a>>> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let server = server(&tx)?;
    let is_current = server.is_some_and(|server| server.id == connection && !server.needs_choice);
    Ok(is_current.then_some(tx))
}

impl Store {
    /// Takes in what the list of the server says: see `Taking`. Nothing is removed here, whatever is missing there.
    pub fn take_server_feeds(
        &self,
        connection: Uuid,
        feeds: &Feeds,
    ) -> Result<Option<Taken>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let allowed_at = tx.query_row("SELECT feeds_allowed_at FROM server", [], |row| {
            super::feeds::time(row, "feeds_allowed_at")
        })?;
        let taken = Taking::new(&tx, Timestamp::now(), feeds)?.run(Room::Since(allowed_at))?;
        tx.commit()?;
        Ok(Some(taken))
    }

    /// What the user sees before they choose. It is what `Choice::Both` would do, and nothing of it is kept.
    pub fn compare_server_feeds(
        &self,
        connection: Uuid,
        kind: Kind,
        feeds: &Feeds,
    ) -> Result<Option<Comparison>, StoreError> {
        let mut conn = self.conn();
        // It ends without a commit.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ours = Ours::load(&tx)?;
        let Some(taken) = choose(&tx, connection, kind, Choice::Both, usize::MAX, feeds)? else {
            return Ok(None);
        };
        let rows = rows(&tx)?;
        let here = ours.feeds.keys().filter(|feed| ours.is_followed(**feed));
        let here: Vec<_> = here.copied().collect();
        let shared = rows.iter().filter(|row| row.state == State::There);
        let shared: HashSet<_> = shared.filter_map(|row| row.feed).collect();
        let sendable = Sendable::load(&tx)?;
        let (to_send, unanswered) = sendable.to_send(&rows);
        let is_left_out =
            |feed: &&Uuid| !shared.contains(feed) && !sendable.feeds.contains_key(feed);
        Ok(Some(Comparison {
            here: here.len(),
            there: feeds.feeds.len() + feeds.unusable.len(),
            shared: here.iter().filter(|feed| shared.contains(feed)).count(),
            new: taken.added,
            left_out: here.iter().filter(is_left_out).count(),
            to_send,
            unanswered,
        }))
    }

    /// Does the first sync of the feeds after the user chose, all at once or not at all. `kind` is the program that
    /// gave this list, and `seen` how many new feeds the user was told of: when there are more, and more than 100, all
    /// of them wait. `None` also when there is nothing to choose.
    pub fn choose_first_sync(
        &self,
        connection: Uuid,
        kind: Kind,
        choice: Choice,
        seen: usize,
        feeds: &Feeds,
    ) -> Result<Option<Taken>, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let taken = choose(&tx, connection, kind, choice, seen, feeds)?;
        if taken.is_some() {
            tx.commit()?;
        }
        Ok(taken)
    }

    /// Our feeds that the server gets now, in the order in which they were added.
    pub fn feeds_to_send(&self, connection: Uuid) -> Result<Vec<Uuid>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(vec![]);
        };
        Ok(Sendable::load(&tx)?.to_send(&rows(&tx)?).0)
    }

    /// Notes that a feed is sent now, and gives what to send. `None` also when it must not go any more: the user may
    /// have made it private or removed it since `feeds_to_send`.
    pub fn note_sending(&self, connection: Uuid, feed: Uuid) -> Result<Option<ToSend>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let rows = rows(&tx)?;
        let mut sendable = Sendable::load(&tx)?;
        if !sendable.to_send(&rows).0.contains(&feed) {
            return Ok(None);
        }
        let now = Time(Timestamp::now());
        let sql = "UPDATE server_feed SET sent_at = ?2, next_at = NULL WHERE feed_id = ?1";
        if tx.execute(sql, params![Id(feed), now])? == 0 {
            // It is new here, so what was read of it before the server has it is for the server too.
            tx.execute(
                "INSERT INTO server_feed (feed_id, state, sent_at, brings_marks) VALUES (?1, ?2, ?3, 1)",
                params![Id(feed), State::Sending, now],
            )?;
        }
        tx.commit()?;
        Ok(sendable.feeds.remove(&feed))
    }

    /// How many of these the server has.
    pub fn count_sent(&self, connection: Uuid, feeds: &[Uuid]) -> Result<usize, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(0);
        };
        let there = rows(&tx)?.into_iter().filter(|row| row.there_id.is_some());
        let there: HashSet<_> = there.filter_map(|row| row.feed).collect();
        Ok(feeds.iter().filter(|feed| there.contains(feed)).count())
    }

    /// `None` when no server is connected.
    pub fn server_feeds(&self) -> Result<Option<ServerFeeds>, StoreError> {
        let conn = self.conn();
        let Some(server) = server(&conn)? else {
            return Ok(None);
        };
        let ours = Ours::load(&conn)?;
        let sendable = Sendable::load(&conn)?;
        let mut found = ServerFeeds {
            connection: server.id,
            gone: vec![],
            waiting: vec![],
            known_private: vec![],
            not_taken: vec![],
        };
        for row in rows(&conn)? {
            if row.is_waiting() && row.taken_at.is_none() {
                let host = row.there_url.as_ref().map_or("", host_of).to_owned();
                let id = row.waiting_id();
                found.waiting.push(WaitingFeed { id, host });
            }
            let Some(feed) = row.feed.filter(|feed| ours.is_followed(*feed)) else {
                continue;
            };
            let may_be_known = row.there_id.is_some() || row.sent_at.is_some();
            if row.state != State::Gone && may_be_known && !sendable.feeds.contains_key(&feed) {
                found.known_private.push(feed);
            }
            match row.state {
                State::Gone => found.gone.push(feed),
                State::Stays if row.failures >= MAX_FAILURES => found.not_taken.push(feed),
                _ => {}
            }
        }
        for feeds in [
            &mut found.gone,
            &mut found.known_private,
            &mut found.not_taken,
        ] {
            feeds.sort_unstable();
            feeds.dedup();
        }
        Ok(Some(found))
    }

    /// "Remove here too": stops following those of these that are still gone there, and gives how many. As with
    /// `remove_feed`, nothing is deleted, and `restore_feed` brings one back, with the question.
    pub fn remove_gone_feeds(
        &self,
        connection: Uuid,
        feeds: &[Uuid],
    ) -> Result<Option<usize>, StoreError> {
        let now = Time(Timestamp::now());
        self.answer(connection, |tx, row| {
            let feed = row
                .feed
                .filter(|feed| row.state == State::Gone && feeds.contains(feed));
            feed.map_or(Ok(0), |feed| unfollow(tx, feed, &now))
        })
    }

    /// "Keep": those of these that are still gone there stay only here, and are not sent again.
    pub fn keep_gone_feeds(
        &self,
        connection: Uuid,
        feeds: &[Uuid],
    ) -> Result<Option<usize>, StoreError> {
        self.answer(connection, |tx, row| {
            let is_meant =
                row.state == State::Gone && row.feed.is_some_and(|feed| feeds.contains(&feed));
            match is_meant {
                true => tx.execute(
                    "UPDATE server_feed SET state = ?2, failures = 0 WHERE id = ?1",
                    params![row.id, State::Stays],
                ),
                false => Ok(0),
            }
        })
    }

    /// Lets in those of these that still wait, by `WaitingFeed::id`. They come with the next list, which has their
    /// names and folders. The count of new feeds begins again.
    pub fn let_feeds_in(
        &self,
        connection: Uuid,
        ids: &[String],
    ) -> Result<Option<usize>, StoreError> {
        let ids: HashSet<_> = ids.iter().collect();
        let now = Time(Timestamp::now());
        self.answer(connection, |tx, row| {
            if !row.is_waiting() || row.taken_at.is_some() || !ids.contains(&row.waiting_id()) {
                return Ok(0);
            }
            tx.execute("UPDATE server SET feeds_allowed_at = ?1", [&now])?;
            let sql = "UPDATE server_feed SET taken_at = ?2 WHERE id = ?1";
            tx.execute(sql, params![row.id, now])
        })
    }

    /// Those of these that still wait stay only there, and are not asked about again.
    pub fn leave_feeds_there(
        &self,
        connection: Uuid,
        ids: &[String],
    ) -> Result<Option<usize>, StoreError> {
        let ids: HashSet<_> = ids.iter().collect();
        self.answer(connection, |tx, row| {
            match row.is_waiting() && ids.contains(&row.waiting_id()) {
                true => tx.execute(
                    "UPDATE server_feed SET state = ?2, taken_at = NULL WHERE id = ?1",
                    params![row.id, State::Left],
                ),
                false => Ok(0),
            }
        })
    }

    /// Runs an answer of the user for each row, and gives the sum.
    fn answer(
        &self,
        connection: Uuid,
        mut answer: impl FnMut(&Transaction, &Row) -> rusqlite::Result<usize>,
    ) -> Result<Option<usize>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let mut count = 0;
        for row in rows(&tx)? {
            count += answer(&tx, &row)?;
        }
        tx.commit()?;
        Ok(Some(count))
    }
}

/// `Store::choose_first_sync` in a transaction. All that was known of the feeds there is forgotten first, because it
/// was that of another program, or from before a backup.
fn choose(
    tx: &Transaction,
    connection: Uuid,
    kind: Kind,
    choice: Choice,
    seen: usize,
    feeds: &Feeds,
) -> Result<Option<Taken>, StoreError> {
    let server = server(tx)?.filter(|server| {
        let is_same = server.new_kind.unwrap_or(server.kind) == kind;
        server.id == connection && is_same && server.needs_choice
    });
    if server.is_none() {
        return Ok(None);
    }
    // One moment, so that what comes with the choice does not count as new after it.
    let now = Timestamp::now();
    let (name, state) = match choice {
        Choice::Both => ("both", State::Sending),
        Choice::Take => ("take", State::Stays),
    };
    tx.execute("DELETE FROM server_feed", [])?;
    tx.execute(
        "UPDATE server SET kind = ?1, new_kind = NULL, was_restored = 0, choice = ?2, chosen_at = ?3,
             feeds_allowed_at = ?3, print_form = ?4",
        params![kind, name, Time(now), Print::FORM],
    )?;
    // Those that the server has already are found in its list, whatever stands here.
    tx.execute(
        "INSERT INTO server_feed (feed_id, state, brings_marks)
         SELECT feed_id, ?1, ?2 FROM subscription WHERE deleted_at IS NULL ORDER BY feed_id",
        params![state, choice == Choice::Both],
    )?;
    Ok(Some(Taking::new(tx, now, feeds)?.run(Room::Seen(seen))?))
}

/// To be called when a removed feed is followed anew: what was decided about it ends with all else that was chosen
/// for it. That the server has it stays.
pub(super) fn forget_decision(conn: &Connection, feed: Uuid) -> rusqlite::Result<usize> {
    let sql = "DELETE FROM server_feed WHERE feed_id = ?1 AND there_id IS NULL";
    conn.prepare_cached(sql)?.execute([Id(feed)])
}

/// Gives `other` the rows of `feed`, which became one with it. If the server has one of the two, it has both. Otherwise
/// one row says why not, and what the user wants comes before what is only not done yet.
pub(super) fn merge_rows(tx: &Transaction, feed: Uuid, other: Uuid) -> rusqlite::Result<()> {
    let sql = "UPDATE server_feed SET feed_id = ?2 WHERE feed_id = ?1";
    if tx.execute(sql, params![Id(feed), Id(other)])? == 0 {
        return Ok(());
    }
    tx.execute(
        "UPDATE server_feed SET (brings_marks, sent_at) =
             (SELECT max(brings_marks), max(sent_at) FROM server_feed WHERE feed_id = ?1)
         WHERE feed_id = ?1",
        [Id(other)],
    )?;
    tx.execute(
        "DELETE FROM server_feed WHERE feed_id = ?1 AND there_id IS NULL AND id <> (
             SELECT id FROM server_feed WHERE feed_id = ?1
             ORDER BY there_id IS NULL, state = 'stays' DESC, state = 'gone' DESC, state = 'left' DESC, id
             LIMIT 1
         )",
        [Id(other)],
    )?;
    Ok(())
}
