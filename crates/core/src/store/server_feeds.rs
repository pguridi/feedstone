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
use rusqlite::types::{FromSql, FromSqlResult, ToSql, Value, ValueRef};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::address::{followed, spelling_key};
use super::feeds::unfollow;
use super::folders::{PrivateAddresses, add_outlines, first_folder, shareable};
use super::server_items::{forget_items, forget_items_of};
use super::sync::server;
use super::{Id, Link, NewFeed, Outline, Store, StoreError, Time, collect_readable, or_missing};
use crate::extract::metadata::{host_of, owner_key, site_key, without_login};
use crate::hash::fnv1a;
use crate::opml::shown_name;
use crate::pipeline::has_come;
use crate::sync::protocol::{FeedId, Feeds, Kind, Print, ServerFeed};

/// How many new feeds may come from the server in `WINDOW` without a yes of the user.
const MAX_NEW: usize = 100;
const WINDOW: SignedDuration = SignedDuration::from_hours(7 * 24);
/// After the first time that the server did not take a feed. Each wait is twice the one before.
const FIRST_WAIT: Duration = Duration::from_secs(60 * 60);
const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);
/// After so many times, which is more than a week, a feed stays only here.
const MAX_FAILURES: u32 = 14;
/// How long after it was sent a feed can be found by its title: see `Taking::by_title`. The computer may sleep
/// meanwhile.
const JUST_SENT: SignedDuration = SignedDuration::from_hours(24);
/// When more than half of the feeds and at least so many are missing at once, or all of several, no user did that.
const MANY_MISSING: usize = 10;
/// How many feeds are kept that waited and are not in the list now, so that a server cannot fill the disk.
const MAX_KEPT: usize = 5_000;
/// How many feeds are named that may be the same as one of ours.
const MAX_MAYBE_SAME: usize = 3;

/// What the first sync does with what only this side has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstChoice {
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
    /// Those of them that were found only by their title and site.
    pub by_title: Vec<Uuid>,
    /// How many would come from the server with either choice.
    pub new: usize,
    /// Those that `FirstChoice::Both` would send.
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
    /// Those that are private or at home here, and that the server has or may have: they came from there, or were not
    /// private when they were sent. They can only be removed there.
    pub known_private: Vec<Uuid>,
    /// Those that the server did not take, however often they were sent. They stay only here.
    pub not_taken: Vec<Uuid>,
    /// Those that the server seems to lack, though it has one with the same title at the same site, which the user
    /// follows too. Nobody can tell whether the two are one, so both are here until the user removes one.
    pub maybe_same: Vec<MaybeSame>,
    /// Those that were taken for one of theirs only by title and site, though it has another address there. When that
    /// is wrong, following the one of theirs by hand puts both right.
    pub by_title: Vec<Uuid>,
}

/// What became of a list of the server.
#[derive(Debug, PartialEq, Eq)]
pub enum ListTaken {
    Taken(Taken),
    /// It is not of the connection or program that the user chose. Nothing was taken.
    Outdated,
    /// The server lost most of its feeds at once, so the user has to choose again, as for one that was restored.
    /// Nothing else was noted.
    MustChoose,
}

/// A feed that the server seems to lack, and some of those that it has and that may be the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaybeSame {
    pub feed: Uuid,
    pub others: Vec<Uuid>,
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
    there_title: Option<String>,
    feed: Option<Uuid>,
    state: State,
    seen_at: Option<Timestamp>,
    taken_at: Option<Timestamp>,
    sent_at: Option<Timestamp>,
    failures: u32,
    next_at: Option<Timestamp>,
    is_aside: bool,
    /// Whether the list has it.
    is_listed: bool,
}

impl Row {
    /// The feeds of others that wait for the user, or have their yes.
    fn is_waiting(&self) -> bool {
        self.state == State::There && self.feed.is_none()
    }

    /// Whether the user, once they do not follow it any more, removed something that the server has or may have. Mostly
    /// `Own::is_removed` says the same. This holds also for an earlier choice, and when the clock was changed.
    fn was_there(&self) -> bool {
        match self.state {
            State::There | State::Left => true,
            State::Sending => self.sent_at.is_some(),
            State::Stays | State::Gone => false,
        }
    }

    /// Whether the server had it at this address.
    fn is_at(&self, url: &Url) -> bool {
        let is_same = |own: &Url| own == url || spelling_key(own) == spelling_key(url);
        self.there_url.as_ref().is_some_and(is_same)
    }

    fn is_gone_of(&self, feeds: &HashSet<Uuid>) -> bool {
        self.state == State::Gone && self.feed.is_some_and(|feed| feeds.contains(&feed))
    }

    fn waiting_id(&self) -> String {
        let id = self.there_id.as_ref().map_or("", FeedId::as_str);
        let url = self.there_url.as_ref().map_or("", Url::as_str);
        format!("{:016x}", fnv1a(format!("{id} {url}").as_bytes()))
    }
}

fn rows(conn: &Connection) -> rusqlite::Result<Vec<Row>> {
    let mut statement = conn.prepare_cached(
        "SELECT id, there_id, there_url, there_title, feed_id, state, seen_at, taken_at, sent_at, failures, next_at,
             is_aside
         FROM server_feed ORDER BY id",
    )?;
    let rows = statement.query_map([], |row| {
        let there_id: Option<String> = or_missing(row, "there_id")?;
        let time = |column: &str| super::feeds::time(row, column);
        Ok(Row {
            id: row.get("id")?,
            there_id: there_id.and_then(|id| FeedId::parse(&id)),
            there_url: or_missing(row, "there_url")?.map(|Link(url)| url),
            there_title: or_missing(row, "there_title")?,
            feed: row.get::<_, Option<Id>>("feed_id")?.map(|Id(id)| id),
            state: row.get("state")?,
            seen_at: time("seen_at")?,
            taken_at: time("taken_at")?,
            sent_at: time("sent_at")?,
            failures: or_missing(row, "failures")?.unwrap_or_default(),
            next_at: time("next_at")?,
            is_aside: row.get("is_aside")?,
            is_listed: false,
        })
    })?;
    Ok(collect_readable(rows)?.0)
}

/// One of the feeds that are stored.
struct Own {
    url: Url,
    is_followed: bool,
    /// Whether the user removed it since they chose what the first sync does. Then it stays away, whatever the
    /// server says later: nobody can tell a feed that is added again from one that was only missing.
    is_removed: bool,
}

/// Every feed that is stored.
struct Ours {
    feeds: HashMap<Uuid, Own>,
    by_spelling: HashMap<String, Vec<Uuid>>,
}

impl Ours {
    fn load(conn: &Connection) -> rusqlite::Result<Ours> {
        let mut statement = conn.prepare_cached(
            "SELECT feed.id, url, subscription.id IS NOT NULL AND deleted_at IS NULL,
                 coalesce(deleted_at > (SELECT chosen_at FROM server), 0)
             FROM feed LEFT JOIN subscription ON feed_id = feed.id
             ORDER BY feed.id",
        )?;
        let all = statement.query_map([], |row| {
            let own = Own {
                url: row.get::<_, Link>(1)?.0,
                is_followed: row.get(2)?,
                is_removed: row.get(3)?,
            };
            Ok((row.get::<_, Id>(0)?.0, own))
        })?;
        let mut ours = Ours {
            feeds: HashMap::new(),
            by_spelling: HashMap::new(),
        };
        for (id, own) in collect_readable(all)?.0 {
            ours.by_spelling
                .entry(spelling_key(&own.url))
                .or_default()
                .push(id);
            ours.feeds.insert(id, own);
        }
        Ok(ours)
    }

    fn is_followed(&self, feed: Uuid) -> bool {
        self.feeds.get(&feed).is_some_and(|own| own.is_followed)
    }

    /// The one with this address, or with another spelling of it. One that is followed comes first. One that is
    /// not must have the same login: with another one it is a feed that somebody else pays for.
    fn at(&self, url: &Url) -> Option<Uuid> {
        let alike = self.by_spelling.get(&spelling_key(url));
        let login = |url: &Url| (url.username().to_owned(), url.password().map(str::to_owned));
        let fits = |feed: &Uuid| {
            let own = &self.feeds[feed];
            own.is_followed || login(&own.url) == login(url)
        };
        let alike = alike.into_iter().flatten().copied().filter(fits);
        alike.min_by_key(|feed| {
            let own = &self.feeds[feed];
            (!own.is_followed, own.url != *url)
        })
    }

    /// The names and the places of each feed that has a name.
    fn looks(&self, conn: &Connection) -> rusqlite::Result<HashMap<Uuid, Look>> {
        let mut statement = conn.prepare_cached(
            "SELECT feed.id, feed.title, subscription.name, moved_to FROM feed
             LEFT JOIN subscription ON subscription.feed_id = feed.id
             LEFT JOIN fetch_state ON fetch_state.feed_id = feed.id",
        )?;
        let all = statement.query_map([], |row| {
            let titles: [Option<String>; 2] = [or_missing(row, 1)?, or_missing(row, 2)?];
            Ok((row.get::<_, Id>(0)?.0, titles, or_missing(row, 3)?))
        })?;
        let looks = collect_readable(all)?.0.into_iter();
        let looks = looks.filter_map(|(id, titles, moved_to): (_, _, Option<Link>)| {
            let url = &self.feeds.get(&id)?.url;
            let titles = titles.iter().flatten();
            let titles = titles.filter_map(|title| shown_name(title, Some(url), |_, _| false));
            let mut titles: Vec<_> = titles.collect();
            titles.dedup();
            let moved_to = moved_to.map(|Link(url)| url);
            let urls = [url.clone()].into_iter().chain(moved_to).collect();
            (!titles.is_empty()).then_some((id, Look { titles, urls }))
        });
        Ok(looks.collect())
    }
}

/// By what a feed is known when its address changed. It is weak: a site can have several with one title.
struct Look {
    /// Its own, and the one that it has here. Of a feed that came from the server that is the name there, and until
    /// it is fetched the only one.
    titles: Vec<String>,
    /// Its own address, and where it leads, as our own fetch found.
    urls: Vec<Url>,
}

/// Where a feed belongs: its site, and on a host that many people share, its owner there. `None` when nobody knows the
/// owner.
fn place(url: &Url) -> Option<String> {
    // Not in the list of `owner_key`, because for articles it is a source of its own.
    if host_of(url).trim_start_matches("www.") == "github.com" {
        let owner = url
            .path_segments()?
            .next()
            .filter(|name| !name.is_empty())?;
        return Some(format!("{}/{}", site_key(url), owner.to_ascii_lowercase()));
    }
    owner_key(url)
}

impl Look {
    /// Each title with each place. `place` is `place`, or less strict.
    fn keys(&self, place: impl Fn(&Url) -> Option<String>) -> HashSet<(&str, String)> {
        let places: Vec<_> = self.urls.iter().filter_map(place).collect();
        let titles = self.titles.iter();
        let keys = titles.flat_map(|title| places.iter().map(|place| (&**title, place.clone())));
        keys.collect()
    }

    fn has_title(&self, name: Option<&str>) -> bool {
        name.is_some_and(|name| self.titles.iter().any(|title| title == name))
    }
}

/// A feed that comes from the server, under each ID and address that it has there.
struct Arrival<'a> {
    theirs: Vec<&'a ServerFeed>,
    /// The address under which it is followed here.
    url: Url,
    /// Since when it waits for the user. Then only a yes of its own lets it in.
    waits_since: Option<Timestamp>,
    /// When the user said yes to it.
    allowed_at: Option<Timestamp>,
}

/// How many new feeds may come in.
#[derive(Clone, Copy)]
enum Room {
    /// As many as the user saw before they chose.
    Seen(usize),
    /// `MAX_NEW` in the time since the user last answered, or in `WINDOW`.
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
    /// Those of ours that the server had in its last list, and that are still followed.
    were_there: HashSet<Uuid>,
    /// The IDs that meant a feed which the user removed, refused or was not asked about, and now have another address.
    /// It can be that feed or another one, so only the user can let it in.
    unclear: HashSet<&'a FeedId>,
    /// In the order of the list, by the spelling of their addresses.
    arrivals: Vec<Arrival<'a>>,
    arriving: HashMap<String, usize>,
    /// Whether the user said that nothing was restored. Then what is missing was removed there.
    is_trusted: bool,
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
        let ours = Ours::load(tx)?;
        let were_there = rows.iter().filter(|row| row.state == State::There);
        let were_there = were_there.filter_map(|row| row.feed);
        let were_there = were_there.filter(|feed| ours.is_followed(*feed)).collect();
        Ok(Taking {
            tx,
            now,
            feeds,
            ours,
            rows,
            by_feed,
            were_there,
            unclear: HashSet::new(),
            arrivals: vec![],
            arriving: HashMap::new(),
            is_trusted: false,
        })
    }

    /// `None` when so much is missing that the server was emptied or restored. Then nothing of this may be kept.
    fn run(mut self, room: Room) -> Result<Option<Taken>, StoreError> {
        let open = self.known()?;
        // By the address that is noted, also for one whose ID there is another one now.
        let mut noted: HashMap<String, Vec<usize>> = HashMap::new();
        for (at, row) in self.rows.iter().enumerate() {
            if let Some(url) = row.there_url.as_ref().filter(|_| !row.is_listed) {
                noted.entry(spelling_key(url)).or_default().push(at);
            }
        }
        let mut left = vec![];
        for their in open {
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
        let by_title = self.by_title(&left, matches!(room, Room::Seen(_)))?;
        for (at, their) in left.into_iter().enumerate() {
            match by_title.get(&at) {
                Some(row) => {
                    let feed = self.rows[*row].feed;
                    let is_followed = feed.is_some_and(|feed| self.ours.is_followed(feed));
                    let state = if is_followed {
                        State::There
                    } else {
                        State::Left
                    };
                    self.bind(their, Some(*row), feed, state)?;
                }
                None => self.arrives(their, None),
            }
        }
        if matches!(room, Room::Since(_)) && !self.is_trusted && self.has_lost_most() {
            return Ok(None);
        }
        self.end_missing()?;
        self.end_sending()?;
        self.let_in(room).map(Some)
    }

    /// Finds those whose ID and address are known, and gives the others. An ID with another address is another
    /// feed, except for those in `renamed`.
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
        let renamed = self.renamed(&by_id)?;
        let mut open = vec![];
        for their in &self.feeds.feeds {
            let Some(at) = by_id.get(&their.id).copied() else {
                open.push(their);
                continue;
            };
            let row = &self.rows[at];
            if !row.is_at(&their.url) && !renamed.contains(&at) {
                let sql = "UPDATE server_feed SET there_id = NULL WHERE id = ?1";
                self.tx.prepare_cached(sql)?.execute([row.id])?;
                // They are those of another feed now.
                forget_items_of(self.tx, their.id.as_str())?;
                let row = &mut self.rows[at];
                row.there_id = None;
                if !row.feed.is_some_and(|feed| self.ours.is_followed(feed)) {
                    self.unclear.insert(&their.id);
                }
                open.push(their);
                continue;
            }
            if renamed.contains(&at) {
                // Until one of its articles shows that it is the same: see `Store::is_as_known`.
                let sql = "UPDATE server_feed SET renamed_from = ifnull(renamed_from, there_url)
                    WHERE id = ?1 AND feed_id IS NOT NULL";
                self.tx.prepare_cached(sql)?.execute([row.id])?;
            }
            let feed = self.ours_of(row.feed, their);
            if !self.settle(their, Some(at), feed)? {
                self.arrives(their, Some(at));
            }
        }
        Ok(open)
    }

    /// The rows whose feed has another address there now. FreshRSS writes the new one when a feed answers from it for
    /// good, and keeps the ID.
    ///
    /// A server that was restored gives old IDs to other feeds, which can be of the same site and have the same title.
    /// So the feed must fit, and nothing in the list may look like a restored server: no ID that means a feed that
    /// does not fit, and no known address with another ID. Last, a later ID must stand for the same feed as before,
    /// because a backup from before this feed lacks all later ones too. So the newest feed there is never renamed.
    fn renamed(&self, by_id: &HashMap<FeedId, usize>) -> rusqlite::Result<HashSet<usize>> {
        let known = self.feeds.feeds.iter();
        let known = known.filter_map(|their| Some((their, *by_id.get(&their.id)?)));
        let (same, changed): (Vec<_>, Vec<_>) =
            known.partition(|(their, at)| self.rows[*at].is_at(&their.url));
        if changed.is_empty() {
            return Ok(HashSet::new());
        }
        let newest = same.iter().filter_map(|(their, _)| number(&their.id)).max();
        let key = |url: &Option<Url>| url.as_ref().map(spelling_key);
        let noted: HashSet<_> = self
            .rows
            .iter()
            .filter_map(|row| key(&row.there_url))
            .collect();
        let listed = self.their_spellings();
        let looks = self.ours.looks(self.tx)?;
        let fits = |their: &ServerFeed, at: usize| {
            let row = &self.rows[at];
            let is_new = !noted.contains(&spelling_key(&their.url));
            let is_ours = self
                .ours
                .at(&their.url)
                .is_none_or(|feed| row.feed == Some(feed));
            let is_left = key(&row.there_url).is_some_and(|old| !listed.contains(&old));
            let new = place(&their.url);
            let is_there = |url: &Url| new.is_some() && place(url) == new;
            let was_there = row.there_url.as_ref().is_some_and(is_there);
            // Of a feed that never came here no title is known.
            let looks_the_same = match row.feed {
                None => was_there,
                // The user can have given it another name there.
                Some(feed) => looks.get(&feed).is_some_and(|look| {
                    let is_title_there = their.name.is_some() && their.name == row.there_title;
                    (is_title_there || look.has_title(their.name.as_deref()))
                        && (was_there || look.urls.iter().any(is_there))
                }),
            };
            is_new && is_ours && is_left && looks_the_same
        };
        if !changed.iter().all(|(their, at)| fits(their, *at)) {
            return Ok(HashSet::new());
        }
        let is_older = |id: &FeedId| number(id).is_some_and(|number| Some(number) < newest);
        let renamed = changed.iter().filter(|(their, _)| is_older(&their.id));
        Ok(renamed.map(|(_, at)| *at).collect())
    }

    /// Whether the server lost what no user removes at once. Half of a list says nothing.
    fn has_lost_most(&self) -> bool {
        if !self.feeds.is_whole {
            return false;
        }
        let listed = self.listed();
        let known = self.were_there.len();
        let missing = self.were_there.difference(&listed).count();
        (missing > 1 && missing == known) || (missing >= MANY_MISSING && missing * 2 > known)
    }

    /// Only a whole list does, and never an empty one: that is how a server looks that is broken or was installed
    /// anew. With more than one feed missing, `has_lost_most` comes first.
    fn tells_what_is_missing(&self) -> bool {
        let is_empty = self.feeds.feeds.is_empty() && self.feeds.unusable.is_empty();
        self.feeds.is_whole && !is_empty
    }

    /// The addresses in the list, by `spelling_key`.
    fn their_spellings(&self) -> HashSet<String> {
        let feeds = self.feeds.feeds.iter();
        feeds.map(|their| spelling_key(&their.url)).collect()
    }

    /// Those of ours that the list has.
    fn listed(&self) -> HashSet<Uuid> {
        let listed = self.rows.iter().filter(|row| row.is_listed);
        listed.filter_map(|row| row.feed).collect()
    }

    /// Ours for one of theirs: the one that is followed at this address, and then the one in its row. That one can be a
    /// wrong match by the title, which following the right one by hand repairs.
    fn ours_of(&self, noted: Option<Uuid>, their: &ServerFeed) -> Option<Uuid> {
        let is_followed = |feed: &Uuid| self.ours.is_followed(*feed);
        let at_address = self.ours.at(&their.url).filter(is_followed);
        at_address.or(noted.filter(is_followed)).or(noted)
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
            || own.is_some_and(|at| self.rows[at].state == State::Left)
            || feed
                .is_some_and(|feed| self.ours.feeds.get(&feed).is_some_and(|own| own.is_removed));
        if is_left {
            self.bind(their, own, feed, State::Left)?;
            return Ok(true);
        }
        if own.is_some_and(|at| self.rows[at].is_waiting()) {
            // With another ID. It goes on waiting.
            self.bind(their, own, None, State::There)?;
            self.arrives(their, own);
            return Ok(true);
        }
        Ok(false)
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
            && row.there_title == their.name
            && row.is_aside == their.is_aside
            && (row.feed, row.state) == (feed, state);
        if is_same {
            return Ok(());
        }
        if row.there_id.as_ref() != Some(&their.id) {
            // What is known under this ID can be of another feed.
            forget_items_of(self.tx, their.id.as_str())?;
        }
        row.is_aside = their.is_aside;
        row.there_id = Some(their.id.clone());
        row.there_url = Some(their.url.clone());
        row.there_title.clone_from(&their.name);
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
                     seen_at = ifnull(seen_at, ?6), there_title = ?7, is_aside = ?8,
                     failures = 0, next_at = NULL
                 WHERE id = ?1",
            )?
            .execute(params![
                row.id,
                their.id.as_str(),
                their.url.as_str(),
                feed.map(Id),
                state,
                Time(self.now),
                their.name,
                their.is_aside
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
        // That of a feed that waited, or a damaged one.
        let sql = "DELETE FROM server_feed WHERE there_id = ?1";
        self.tx.prepare_cached(sql)?.execute([their.id.as_str()])?;
        forget_items_of(self.tx, their.id.as_str())?;
        self.tx
            .prepare_cached(
                "INSERT INTO server_feed (there_id, there_url, feed_id, state, seen_at, taken_at, there_title, is_aside)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
            .execute(params![
                their.id.as_str(),
                their.url.as_str(),
                feed.map(Id),
                state,
                Time(self.now),
                taken_at.map(Time),
                their.name,
                their.is_aside
            ])?;
        if let Some(feed) = feed {
            let rows = self.by_feed.entry(feed).or_default();
            rows.push(self.rows.len());
        }
        self.rows.push(Row {
            id: self.tx.last_insert_rowid(),
            there_id: Some(their.id.clone()),
            there_url: Some(their.url.clone()),
            there_title: their.name.clone(),
            feed,
            state,
            seen_at: Some(self.now),
            taken_at,
            sent_at: None,
            failures: 0,
            next_at: None,
            is_aside: their.is_aside,
            is_listed: true,
        });
        Ok(())
    }

    /// `row` is that of one that waits already.
    fn arrives(&mut self, their: &'a ServerFeed, row: Option<usize>) {
        let (mut waits_since, mut allowed_at) = (None, None);
        if let Some(at) = row {
            let row = &mut self.rows[at];
            row.is_listed = true;
            waits_since = row.seen_at.or(Some(self.now));
            allowed_at = row.taken_at;
        }
        if self.unclear.contains(&their.id) {
            waits_since = waits_since.or(Some(self.now));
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
                .map(|feed| &self.ours.feeds[&feed].url);
            self.arrivals.push(Arrival {
                theirs: vec![],
                url: own.unwrap_or(&their.url).clone(),
                waits_since: None,
                allowed_at: None,
            });
        }
        let arrival = &mut self.arrivals[at];
        arrival.theirs.push(their);
        arrival.waits_since = arrival.waits_since.or(waits_since);
        arrival.allowed_at = arrival.allowed_at.or(allowed_at);
    }

    /// Which of these new ones is one of ours, by its place in `new`, with the row of ours. A server follows a redirect
    /// and then calls the feed by its new address, and without this both would be here. That counts for what was just
    /// sent, also when it was removed here since then, or it would come back. When the user chooses, it counts for all
    /// of ours, because both sides can have had a feed for years, each by another address.
    ///
    /// Such a match is weak, so on a host that many people share the owner must be the same too, and exactly one of ours and one of theirs may fit, also among those whose place is known.
    /// Otherwise the user has both: see `ServerFeeds::maybe_same`.
    fn by_title(
        &self,
        new: &[&'a ServerFeed],
        is_choosing: bool,
    ) -> rusqlite::Result<HashMap<usize, usize>> {
        if new.is_empty() {
            return Ok(HashMap::new());
        }
        let listed = self.listed();
        let is_meant = |row: &Row, feed: Uuid| {
            // Without the end of a wait, this is the first list since then, however late.
            let is_recent =
                |at| row.next_at.is_none() || self.now.duration_since(at).abs() < JUST_SENT;
            let is_sent = row.state == State::Sending && row.sent_at.is_some_and(is_recent);
            let is_chosen = is_choosing && self.ours.is_followed(feed);
            !listed.contains(&feed) && (is_sent || is_chosen)
        };
        let rows = self.rows.iter().enumerate();
        let rows =
            rows.filter_map(|(at, row)| Some((at, row.feed.filter(|feed| is_meant(row, *feed))?)));
        let rows: HashMap<Uuid, usize> = rows.map(|(at, feed)| (feed, at)).collect();
        if rows.is_empty() {
            return Ok(HashMap::new());
        }
        let looks = self.ours.looks(self.tx)?;
        let followed = looks.keys().copied();
        let followed =
            followed.filter(|feed| self.ours.is_followed(*feed) || rows.contains_key(feed));
        let ours = by_look(&looks, followed, place);
        let key = |their: &'a ServerFeed| Some((their.name.as_deref()?, place(&their.url)?));
        let mut theirs: HashMap<_, usize> = HashMap::new();
        for key in self.feeds.feeds.iter().filter_map(key) {
            *theirs.entry(key).or_default() += 1;
        }
        let mut found = HashMap::new();
        for (at, their) in new.iter().enumerate() {
            let fits = key(their).and_then(|key| ours.get(&key));
            let Some([feed]) = fits.map(Vec::as_slice) else {
                continue;
            };
            // Also at the other site of ours.
            let fitting = looks[feed].keys(place).into_iter();
            let fitting = fitting.filter_map(|key| theirs.get(&key));
            if let Some(row) = rows.get(feed)
                && fitting.sum::<usize>() == 1
            {
                found.insert(at, *row);
            }
        }
        Ok(found)
    }

    /// What was there and is not in the list.
    fn end_missing(&mut self) -> rusqlite::Result<()> {
        if !self.tells_what_is_missing() {
            return Ok(());
        }
        let listed = self.listed();
        let choice: Option<String> = self
            .tx
            .query_row("SELECT choice FROM server", [], |row| row.get(0))?;
        let mut doubles: HashMap<Uuid, Vec<i64>> = HashMap::new();
        for row in &self.rows {
            if row.is_listed {
                continue;
            }
            // The same feed is there under another address or ID, so nothing else that is noted of it holds.
            if let Some(feed) = row.feed.filter(|feed| listed.contains(feed)) {
                doubles.entry(feed).or_default().push(row.id);
                continue;
            }
            if !matches!(row.state, State::There | State::Left) {
                continue;
            }
            let is_followed = row.feed.is_some_and(|feed| self.ours.is_followed(feed));
            let state = match is_followed {
                // If it comes back, it goes on waiting, or has the yes that it got.
                false if row.is_waiting() => State::There,
                false => State::Left,
                // It was removed before a choice and never was there, and an Undo brought it back.
                true if row.state == State::Left && row.there_url.is_none() => {
                    match choice.as_deref() {
                        Some("take") => State::Stays,
                        _ => State::Sending,
                    }
                }
                true => State::Gone,
            };
            if row.there_id.is_some() || row.state != state {
                // One that is sent now for the first time brings what was read in it before.
                let sql = "UPDATE server_feed SET there_id = NULL, state = ?2,
                    brings_marks = max(brings_marks, ?3) WHERE id = ?1";
                self.tx.prepare_cached(sql)?.execute(params![
                    row.id,
                    state,
                    state == State::Sending
                ])?;
            }
        }
        for (feed, rows) in doubles {
            self.end_doubles(feed, &rows)?;
        }
        let sql = "DELETE FROM server_feed WHERE id IN (
            SELECT id FROM server_feed WHERE there_id IS NULL AND feed_id IS NULL AND state = 'there'
            ORDER BY id DESC LIMIT -1 OFFSET ?1
        )";
        self.tx.prepare_cached(sql)?.execute([MAX_KEPT as i64])?;
        Ok(())
    }

    /// Deletes these rows of a feed, and gives the others what must not be lost with them: what was read here before,
    /// and that the feed counts as new.
    fn end_doubles(&self, feed: Uuid, rows: &[i64]) -> rusqlite::Result<()> {
        self.tx
            .prepare_cached(
                "UPDATE server_feed SET (brings_marks, taken_at) =
                     (SELECT max(brings_marks), max(taken_at) FROM server_feed WHERE feed_id = ?1)
                 WHERE feed_id = ?1",
            )?
            .execute([Id(feed)])?;
        let mut delete = self
            .tx
            .prepare_cached("DELETE FROM server_feed WHERE id = ?1")?;
        for row in rows {
            delete.execute([row])?;
        }
        Ok(())
    }

    /// What was sent and is not in this list. Only what was sent since the last one counts as a failure.
    fn end_sending(&self) -> rusqlite::Result<()> {
        let is_open =
            |row: &&Row| !row.is_listed && row.state == State::Sending && row.sent_at.is_some();
        let mut open = self.rows.iter().filter(is_open).peekable();
        if open.peek().is_none() {
            return Ok(());
        }
        let theirs = self.their_spellings();
        for row in open {
            // What is there belongs to another one of ours, so this one would be sent for ever.
            let own = row.feed.and_then(|feed| self.ours.feeds.get(&feed));
            if own.is_some_and(|own| theirs.contains(&spelling_key(&own.url))) {
                let sql = "UPDATE server_feed SET state = ?2, failures = 0 WHERE id = ?1";
                self.tx
                    .prepare_cached(sql)?
                    .execute(params![row.id, State::Stays])?;
            } else if row.next_at.is_none() {
                postpone(self.tx, row, self.now)?;
            }
        }
        Ok(())
    }

    /// Follows the new ones like those of an imported file, or lets them wait.
    fn let_in(mut self, room: Room) -> Result<Taken, StoreError> {
        let arrivals = std::mem::take(&mut self.arrivals);
        let (allowed, open): (Vec<_>, Vec<_>) = arrivals
            .into_iter()
            .partition(|one| one.allowed_at.is_some());
        let (mut wait, new): (Vec<_>, Vec<_>) =
            open.into_iter().partition(|one| one.waits_since.is_some());
        let fits = match room {
            Room::Seen(seen) => new.len() <= seen.max(MAX_NEW),
            Room::Since(answered_at) => {
                // The clock may have been ahead when one of these was noted.
                let answered_at = answered_at.filter(|at| *at <= self.now);
                let begin = answered_at.unwrap_or_default().max(self.now - WINDOW);
                let is_new = |at: Timestamp| at > begin && at <= self.now;
                let came = self
                    .rows
                    .iter()
                    .filter(|row| row.taken_at.is_some_and(is_new));
                let came: HashSet<_> = came.filter_map(|row| row.feed).collect();
                let waiting = wait
                    .iter()
                    .filter(|one| one.waits_since.is_some_and(is_new));
                new.len() + came.len() + waiting.count() <= MAX_NEW
            }
        };
        let mut come = allowed;
        match fits {
            true => come.extend(new),
            false => wait.extend(new),
        }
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
        for one in come {
            let feed = self
                .tx
                .prepare_cached("SELECT id FROM feed WHERE url = ?1")?
                .query_row([one.url.as_str()], |row| Ok(row.get::<_, Id>(0)?.0))
                .optional()?;
            for their in &one.theirs {
                let taken_at = one.allowed_at.unwrap_or(self.now);
                self.insert(their, feed, State::There, Some(taken_at))?;
            }
        }
        Ok(())
    }
}

/// Servers count their feeds.
fn number(id: &FeedId) -> Option<u64> {
    id.as_str().strip_prefix("feed/")?.parse().ok()
}

/// The server did not take a feed, so it waits longer each time, and stays here in the end.
fn postpone(conn: &Connection, row: &Row, now: Timestamp) -> rusqlite::Result<usize> {
    let failures = row.failures + 1;
    let state = if failures >= MAX_FAILURES {
        State::Stays
    } else {
        State::Sending
    };
    let wait = FIRST_WAIT.saturating_mul(1 << (failures - 1).min(10));
    let sql = "UPDATE server_feed SET state = ?2, failures = ?3, next_at = ?4 WHERE id = ?1";
    let next_at = Time(now + wait.min(MAX_WAIT));
    conn.prepare_cached(sql)?
        .execute(params![row.id, state, failures, next_at])
}

/// Which feeds may go to the server, and which are only not ready.
struct Sendable {
    /// Whatever an export would have too: neither private nor at home, and without a login.
    feeds: HashMap<Uuid, Url>,
    /// Those that never answered, that stopped, or that do not answer now. Such a name may lead home by now, which
    /// a later error of another kind would hide.
    unanswered: HashSet<Uuid>,
    private: PrivateAddresses,
}

impl Sendable {
    fn load(conn: &Connection) -> Result<Sendable, StoreError> {
        // Once it answered, an interval was measured. It did so from a public address, because one at home needs a
        // permission, and with that it is not shareable.
        let mut statement = conn.prepare_cached(
            "SELECT feed_id FROM fetch_state
             WHERE interval_s IS NOT NULL AND stopped_at IS NULL AND last_error IS NULL",
        )?;
        let answered = statement.query_map([], |row| Ok(row.get::<_, Id>(0)?.0))?;
        let answered: HashSet<_> = collect_readable(answered)?.0.into_iter().collect();
        let (feeds, private) = shareable(conn)?;
        let mut found = Sendable {
            feeds: HashMap::new(),
            unanswered: HashSet::new(),
            private,
        };
        for (feed, mut url) in feeds {
            if without_login(url.clone()) != url {
                continue;
            }
            if !answered.contains(&feed) {
                found.unanswered.insert(feed);
            }
            // No site ever gets it, so it says nothing that the server needs, and it can be a token.
            url.set_fragment(None);
            found.feeds.insert(feed, url);
        }
        Ok(found)
    }

    /// Those that go now, and those that go once they answer.
    fn to_send(&self, rows: &[Row]) -> (Vec<Uuid>, Vec<Uuid>) {
        let now = Timestamp::now();
        let is_due = |row: &Row| match row.next_at {
            Some(_) => has_come(row.next_at, now, MAX_WAIT),
            // Once it is sent, it is not sent again before a list was seen.
            None => row.sent_at.is_none(),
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
pub(super) fn begin<'a>(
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
    /// `kind` is the program that gave this list.
    pub fn take_server_feeds(
        &self,
        connection: Uuid,
        kind: Kind,
        feeds: &Feeds,
    ) -> Result<ListTaken, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(ListTaken::Outdated);
        };
        // The user can have chosen for another program since it was asked.
        if server(&tx)?.is_none_or(|server| server.kind != kind) {
            return Ok(ListTaken::Outdated);
        }
        let allowed_at = tx.query_row("SELECT feeds_allowed_at FROM server", [], |row| {
            super::feeds::time(row, "feeds_allowed_at")
        })?;
        let taken = Taking::new(&tx, Timestamp::now(), feeds)?.run(Room::Since(allowed_at))?;
        if let Some(taken) = taken {
            tx.commit()?;
            return Ok(ListTaken::Taken(taken));
        }
        // In a transaction of its own, because nothing of this list may stay.
        drop(tx);
        let sql = "UPDATE server SET was_restored = 1 WHERE id = ?1";
        conn.execute(sql, [Id(connection)])?;
        Ok(ListTaken::MustChoose)
    }

    /// What the user sees before they choose. It is what `FirstChoice::Both` would do, and nothing of it is kept.
    pub fn compare_server_feeds(
        &self,
        connection: Uuid,
        kind: Kind,
        feeds: &Feeds,
    ) -> Result<Option<Comparison>, StoreError> {
        let mut conn = self.conn();
        // It ends without a commit.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let here = followed(&tx)?;
        let Some(taken) = choose(&tx, connection, kind, FirstChoice::Both, usize::MAX, feeds)?
        else {
            return Ok(None);
        };
        let rows = rows(&tx)?;
        let shared = rows.iter().filter(|row| row.state == State::There);
        let shared: HashSet<_> = shared.filter_map(|row| row.feed).collect();
        let by_title = by_title(&Ours::load(&tx)?, &tx, &rows)?;
        let sendable = Sendable::load(&tx)?;
        let (to_send, unanswered) = sendable.to_send(&rows);
        let is_left_out =
            |feed: &&Uuid| !shared.contains(feed) && !sendable.feeds.contains_key(feed);
        Ok(Some(Comparison {
            here: here.len(),
            there: feeds.feeds.len() + feeds.unusable.len(),
            shared: here.iter().filter(|feed| shared.contains(feed)).count(),
            by_title,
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
        choice: FirstChoice,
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

    /// "Nothing was restored, go on": what is noted stays, and what is missing in this list was removed there. What was
    /// known before is no sign of a restored server any more. `None` when this was not the question, as for another
    /// program, whose IDs mean something else.
    pub fn trust_server(
        &self,
        connection: Uuid,
        kind: Kind,
        feeds: &Feeds,
    ) -> Result<Option<Taken>, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = Timestamp::now();
        let sql = "UPDATE server SET was_restored = 0, trusted_at = ?3
            WHERE id = ?1 AND kind = ?2 AND new_kind IS NULL AND choice IS NOT NULL AND was_restored
            RETURNING feeds_allowed_at";
        let allowed_at = tx
            .query_row(sql, params![Id(connection), kind, Time(now)], |row| {
                super::feeds::time(row, "feeds_allowed_at")
            })
            .optional()?;
        let Some(allowed_at) = allowed_at else {
            return Ok(None);
        };
        let mut taking = Taking::new(&tx, now, feeds)?;
        taking.is_trusted = true;
        let taken = taking.run(Room::Since(allowed_at))?;
        tx.commit()?;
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
        let folder = first_folder(&tx, feed, &sendable.private)?;
        tx.commit()?;
        let url = sendable.feeds.remove(&feed);
        Ok(url.map(|url| ToSend { url, folder }))
    }

    /// Notes that the server said no to a feed that was sent, so it does not count as sent. It is tried again later, but
    /// no other feed of that name is taken for it: see `Taking::by_title`.
    pub fn note_refused(&self, connection: Uuid, feed: Uuid) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(());
        };
        let now = Timestamp::now();
        for row in rows(&tx)?.iter().filter(|row| row.feed == Some(feed)) {
            if row.state == State::Sending && row.sent_at.is_some() && row.next_at.is_none() {
                postpone(&tx, row, now)?;
                let sql = "UPDATE server_feed SET sent_at = NULL WHERE id = ?1";
                tx.execute(sql, [row.id])?;
            }
        }
        Ok(tx.commit()?)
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
        let (mut there, mut lacking) = (HashSet::new(), vec![]);
        let sendable = Sendable::load(&conn)?;
        let mut found = ServerFeeds {
            connection: server.id,
            gone: vec![],
            waiting: vec![],
            known_private: vec![],
            not_taken: vec![],
            maybe_same: vec![],
            by_title: vec![],
        };
        let rows = rows(&conn)?;
        found.by_title = by_title(&ours, &conn, &rows)?;
        for row in rows {
            if row.is_waiting() && row.taken_at.is_none() && row.there_id.is_some() {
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
            if row.there_id.is_some() {
                there.insert(feed);
            } else if row.state != State::Sending || row.sent_at.is_some() || row.failures > 0 {
                lacking.push(feed);
            }
            match row.state {
                State::Gone => found.gone.push(feed),
                State::Stays if row.failures >= MAX_FAILURES => found.not_taken.push(feed),
                _ => {}
            }
        }
        if !there.is_empty() && !lacking.is_empty() {
            found.maybe_same = maybe_same(&ours.looks(&conn)?, &there, &lacking);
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
        let feeds: HashSet<_> = feeds.iter().copied().collect();
        self.answer(
            connection,
            |row| row.is_gone_of(&feeds),
            |tx, row| row.feed.map_or(Ok(0), |feed| unfollow(tx, feed, &now)),
        )
    }

    /// "Keep": those of these that are still gone there stay only here, and are not sent again.
    pub fn keep_gone_feeds(
        &self,
        connection: Uuid,
        feeds: &[Uuid],
    ) -> Result<Option<usize>, StoreError> {
        let feeds: HashSet<_> = feeds.iter().copied().collect();
        self.answer(
            connection,
            |row| row.is_gone_of(&feeds),
            |tx, row| {
                let sql = "UPDATE server_feed SET state = ?2, failures = 0 WHERE id = ?1";
                tx.prepare_cached(sql)?
                    .execute(params![row.id, State::Stays])
            },
        )
    }

    /// Lets in those of these that still wait, by `WaitingFeed::id`. They come with the next list, which has their
    /// names and folders. Those that got no answer go on waiting, and the count of new feeds begins again.
    pub fn let_feeds_in(
        &self,
        connection: Uuid,
        ids: &[String],
    ) -> Result<Option<usize>, StoreError> {
        let ids: HashSet<_> = ids.iter().collect();
        let now = Time(Timestamp::now());
        self.answer(
            connection,
            |row| row.is_waiting() && row.taken_at.is_none() && ids.contains(&row.waiting_id()),
            |tx, row| {
                note_answer(tx, &now)?;
                let sql = "UPDATE server_feed SET taken_at = ?2 WHERE id = ?1";
                tx.prepare_cached(sql)?.execute(params![row.id, now])
            },
        )
    }

    /// Those of these that still wait stay only there, and are not asked about again. The count begins again too.
    pub fn leave_feeds_there(
        &self,
        connection: Uuid,
        ids: &[String],
    ) -> Result<Option<usize>, StoreError> {
        let ids: HashSet<_> = ids.iter().collect();
        let now = Time(Timestamp::now());
        self.answer(
            connection,
            |row| row.is_waiting() && ids.contains(&row.waiting_id()),
            |tx, row| {
                note_answer(tx, &now)?;
                let sql = "UPDATE server_feed SET state = ?2, taken_at = NULL WHERE id = ?1";
                tx.prepare_cached(sql)?
                    .execute(params![row.id, State::Left])
            },
        )
    }

    /// Does what the user answered for each row that they meant, and gives the sum.
    fn answer(
        &self,
        connection: Uuid,
        is_meant: impl Fn(&Row) -> bool,
        act: impl Fn(&Transaction, &Row) -> rusqlite::Result<usize>,
    ) -> Result<Option<usize>, StoreError> {
        let mut conn = self.conn();
        let Some(tx) = begin(&mut conn, connection)? else {
            return Ok(None);
        };
        let mut count = 0;
        for row in rows(&tx)?.iter().filter(|row| is_meant(row)) {
            count += act(&tx, row)?;
        }
        tx.commit()?;
        Ok(Some(count))
    }
}

/// The user answered about new feeds.
fn note_answer(tx: &Transaction, now: &Time) -> rusqlite::Result<usize> {
    let sql = "UPDATE server SET feeds_allowed_at = ?1";
    tx.prepare_cached(sql)?.execute([now])
}

/// These feeds by title and place: see `Look::keys`.
fn by_look(
    looks: &HashMap<Uuid, Look>,
    feeds: impl Iterator<Item = Uuid>,
    place: impl Fn(&Url) -> Option<String>,
) -> HashMap<(&str, String), Vec<Uuid>> {
    let mut found: HashMap<_, Vec<_>> = HashMap::new();
    for feed in feeds {
        for key in looks
            .get(&feed)
            .into_iter()
            .flat_map(|look| look.keys(&place))
        {
            found.entry(key).or_default().push(feed);
        }
    }
    found
}

/// Those of ours that the server has at another address, to which our own fetch did not lead. Only the title and the
/// site tell then that they are one.
fn by_title(ours: &Ours, conn: &Connection, rows: &[Row]) -> rusqlite::Result<Vec<Uuid>> {
    let elsewhere = rows.iter().filter_map(|row| {
        let (feed, there) = (row.feed?, row.there_url.as_ref()?);
        let is_elsewhere = row.state == State::There
            && ours.is_followed(feed)
            && spelling_key(&ours.feeds[&feed].url) != spelling_key(there);
        is_elsewhere.then_some((feed, there))
    });
    let mut elsewhere: Vec<_> = elsewhere.collect();
    if elsewhere.is_empty() {
        return Ok(vec![]);
    }
    let mut leads = conn.prepare_cached("SELECT moved_to FROM fetch_state WHERE feed_id = ?1")?;
    let mut found = vec![];
    elsewhere.sort_unstable_by_key(|(feed, _)| *feed);
    for (feed, there) in elsewhere {
        let moved_to = leads.query_row([Id(feed)], |row| or_missing(row, 0));
        let moved_to = moved_to.optional()?.flatten();
        // Only the site of where it leads is stored.
        let there = place(there);
        if !moved_to.is_some_and(|Link(site)| there.is_some() && place(&site) == there) {
            found.push(feed);
        }
    }
    found.dedup();
    Ok(found)
}

/// For each feed that the server lacks, those there with the same title at the same site, whoever is the owner.
fn maybe_same(
    looks: &HashMap<Uuid, Look>,
    there: &HashSet<Uuid>,
    lacking: &[Uuid],
) -> Vec<MaybeSame> {
    let site = |url: &Url| Some(site_key(url));
    let mut by_site = by_look(looks, there.iter().copied(), site);
    for feeds in by_site.values_mut() {
        feeds.sort_unstable();
        // One more, because the feed itself can be among them.
        feeds.truncate(MAX_MAYBE_SAME + 1);
    }
    let same = lacking.iter().filter_map(|feed| {
        let keys = looks.get(feed)?.keys(site).into_iter();
        let others = keys.filter_map(|key| by_site.get(&key)).flatten();
        let mut others: Vec<_> = others.filter(|other| *other != feed).copied().collect();
        others.sort_unstable();
        others.dedup();
        others.truncate(MAX_MAYBE_SAME);
        (!others.is_empty()).then_some(MaybeSame {
            feed: *feed,
            others,
        })
    });
    same.collect()
}

/// `Store::choose_first_sync` in a transaction. What was known of the feeds there is forgotten, because it was that
/// of another program, or from before a backup. What the user removed or refused since the choice before stays so,
/// and so does the address under which a server had one of ours.
fn choose(
    tx: &Transaction,
    connection: Uuid,
    kind: Kind,
    choice: FirstChoice,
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
        FirstChoice::Both => ("both", State::Sending),
        FirstChoice::Take => ("take", State::Stays),
    };
    let chosen_at: Option<String> =
        tx.query_row("SELECT chosen_at FROM server", [], |row| row.get(0))?;
    tx.execute(
        "UPDATE server SET kind = ?1, new_kind = NULL, was_restored = 0, choice = ?2, chosen_at = ?3,
             feeds_allowed_at = ?3, print_form = ?4",
        params![kind, name, Time(now), Print::FORM],
    )?;
    let before: Option<i64> =
        tx.query_row("SELECT max(id) FROM server_feed", [], |row| row.get(0))?;
    // Their IDs can mean others now. What the user did stays in the list of changes.
    forget_items(tx)?;
    // Those that the server has already are found in its list, whatever stands here. Those that are removed at the
    // moment stay here too, if an Undo brings them back.
    tx.execute(
        "WITH removed AS (
             SELECT feed_id FROM subscription WHERE deleted_at > ?3
             UNION
             SELECT feed_id FROM server_feed JOIN subscription USING (feed_id)
             WHERE state = 'left' AND deleted_at IS NOT NULL
         )
         INSERT INTO server_feed (feed_id, state, brings_marks, there_url)
         SELECT feed_id, iif(feed_id IN removed, 'left', ?1), ?2 AND deleted_at IS NULL, (
             SELECT there_url FROM server_feed AS old JOIN feed ON feed.id = old.feed_id
             WHERE old.feed_id = subscription.feed_id AND there_url IS NOT NULL
             ORDER BY there_url = url LIMIT 1
         )
         FROM subscription WHERE deleted_at IS NULL OR feed_id IN removed OR NOT ?2 ORDER BY feed_id",
        params![state, choice == FirstChoice::Both, chosen_at],
    )?;
    // What the user refused has no feed of ours.
    let sql = "DELETE FROM server_feed WHERE id <= ?1 AND NOT (state = 'left' AND feed_id IS NULL)";
    tx.execute(sql, [before])?;
    tx.execute("UPDATE server_feed SET there_id = NULL", [])?;
    Taking::new(tx, now, feeds)?.run(Room::Seen(seen))
}

/// To be called when a removed feed is followed anew: what was decided about it ends with all else that was chosen
/// for it. That the server has it stays.
pub(super) fn forget_decision(conn: &Connection, feed: Uuid) -> rusqlite::Result<usize> {
    let sql = "DELETE FROM server_feed WHERE feed_id = ?1 AND there_id IS NULL";
    conn.prepare_cached(sql)?.execute([Id(feed)])
}

/// What `forget_decision` deletes, for the Undo of a replacement.
#[derive(Clone)]
pub(super) struct Decision {
    /// The `Server::id` for which it holds.
    connection: Id,
    /// State, address there and when it was sent, as they are stored.
    values: [Value; 3],
}

pub(super) fn decision(conn: &Connection, feed: Uuid) -> rusqlite::Result<Option<Decision>> {
    let sql = "SELECT server.id, state, there_url, sent_at FROM server_feed, server
        WHERE feed_id = ?1 AND there_id IS NULL ORDER BY server_feed.id LIMIT 1";
    let mut statement = conn.prepare_cached(sql)?;
    let decision = statement.query_row([Id(feed)], |row| {
        Ok(Decision {
            connection: row.get(0)?,
            values: [row.get(1)?, row.get(2)?, row.get(3)?],
        })
    });
    decision.optional()
}

/// Puts back what was decided, unless the server has the feed since then.
pub(super) fn give_decision_back(
    conn: &Connection,
    feed: Uuid,
    was: Option<&Decision>,
) -> rusqlite::Result<()> {
    forget_decision(conn, feed)?;
    if let Some(Decision { connection, values }) = was {
        let [state, there_url, sent_at] = values;
        conn.execute(
            "INSERT INTO server_feed (feed_id, state, there_url, sent_at)
             SELECT ?1, ?3, ?4, ?5 FROM server
             WHERE id = ?2 AND NOT EXISTS (SELECT 1 FROM server_feed WHERE feed_id = ?1)",
            params![Id(feed), connection, state, there_url, sent_at],
        )?;
    }
    Ok(())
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
