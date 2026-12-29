//! What the gate remembers until the app ends: what is on its way, and what waits. Nothing of it is about money
//! that was used, because only the ledger knows that.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Weak};

use jiff::{SignedDuration, Timestamp};
use tokio::sync::{Mutex, Notify};
use uuid::Uuid;

use super::{Amount, Why};
use crate::ai::job::Start;
use crate::fetch::KeyFetcher;
use crate::store::ai::{AiConnection, AiSession, JobKind, Key};

pub(super) const DAY: SignedDuration = SignedDuration::from_hours(24);

/// The most requests at a time for one connection.
const PLACES: usize = 2;
/// So many of the user go ahead of the background, and then it has its turn.
const AHEAD: usize = 3;
/// So many in a row are no accident: of lost answers, of refusals by a policy, of requests that are too dear, and
/// of 429s for one article.
pub(super) const IN_A_ROW: usize = 3;
/// So many final questions in a row, from so many feeds, pause a job.
const FINAL_IN_A_ROW: usize = 20;
const FEEDS_IN_A_ROW: usize = 5;
/// One feed alone cannot make all refusals look like one of the account.
const REFUSED_FEEDS: usize = 2;
/// So many refusals of a job are remembered.
const MOST_REFUSED: usize = 1_000;

#[derive(Default)]
pub(super) struct Memory {
    /// The fetchers have the keys.
    pub keys: HashMap<Uuid, (AiSession, Arc<KeyFetcher>)>,
    lines: HashMap<Uuid, Line>,
    /// The questions that somebody asks now.
    turns: HashMap<Key, Weak<Mutex<()>>>,
    finals: HashMap<JobKind, Finals>,
    /// The models that refused a field, by connection.
    pub bare: HashSet<(Uuid, String)>,
    /// Counts what happened, so that it is known what came first.
    events: u64,
    /// How often reserved money came back, and whether somebody waits for that.
    pub came_back: u64,
    lacks_room: bool,
}

/// What is known of a session of a connection beside the ledger. Only its places outlive the session.
#[derive(Default)]
struct Line {
    /// Whose news these are, see `AiSession`.
    number: i64,
    places: Places,
    /// The pauses that the ledger counted when it was last asked.
    failures: u32,
    lost: Lost,
    /// Those that were too dear since the last answer.
    too_dear: HashSet<Key>,
    /// The articles that go behind the others.
    behind: HashMap<Key, Behind>,
    /// Those that a policy refused.
    refused: HashMap<JobKind, Vec<Refusal>>,
}

/// Who has a place, and who waits for one: each with its number, the smallest first.
#[derive(Default)]
struct Places {
    running: usize,
    by_user: VecDeque<(u64, Arc<Notify>)>,
    background: VecDeque<(u64, Arc<Notify>)>,
    /// How many of the user went ahead of the background since its last turn.
    ahead: usize,
}

impl Places {
    fn waiting(&mut self, start: Start) -> &mut VecDeque<(u64, Arc<Notify>)> {
        match start {
            Start::ByUser => &mut self.by_user,
            Start::Automatic => &mut self.background,
        }
    }
}

impl Line {
    /// Whose turn it is, when a place is free. After a failure there is only one until something gets through.
    fn next(&self) -> Option<Start> {
        let is_well = self.failures == 0 && self.lost.count == 0;
        let places = &self.places;
        if places.running >= if is_well { PLACES } else { 1 } {
            return None;
        }
        let has_user = !places.by_user.is_empty();
        if !places.background.is_empty() && (!has_user || places.ahead >= AHEAD) {
            return Some(Start::Automatic);
        }
        has_user.then_some(Start::ByUser)
    }

    /// Lets the next one look for its place.
    fn call(&mut self) {
        if let Some(start) = self.next()
            && let Some((_, called)) = self.places.waiting(start).front()
        {
            called.notify_one();
        }
    }

    fn put_behind(&mut self, key: Key, now: Timestamp) -> &mut Behind {
        // Those that nobody asked for again.
        self.behind.retain(|_, one| one.until > now - 7 * DAY);
        self.behind.entry(key).or_insert(Behind {
            until: now,
            why: Why::Busy,
            busy: 0,
            size: 0,
            others: None,
        })
    }
}

/// Answers in a row that never came, and what was reserved for them.
#[derive(Clone, Copy, Default)]
pub(super) struct Lost {
    pub count: usize,
    pub cost: u64,
    pub tokens: u64,
}

struct Behind {
    until: Timestamp,
    why: Why,
    /// How often it got a 429, and how long its request is.
    busy: usize,
    size: usize,
    /// The longest request of another article that got through since then.
    others: Option<usize>,
}

/// A question that a policy refused. That can be the fault of the account, so when another one gets through that began
/// later, it is asked once more. When it is refused again, the next one that gets through ends it.
pub(super) struct Refusal {
    pub key: Key,
    pub feed: Option<Uuid>,
    event: u64,
    tried: Tried,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tried {
    /// It waits until another one gets through.
    Once,
    /// Another one got through, so it may be asked once more.
    MayAgain,
    /// Refused again. The next one that gets through ends it.
    Twice,
}

impl Refusal {
    fn waits(&self) -> bool {
        self.tried != Tried::MayAgain
    }
}

#[derive(Default)]
struct Finals {
    count: usize,
    feeds: HashSet<Option<Uuid>>,
}

impl Memory {
    /// Whoever holds it is the only one to ask this question.
    pub fn turn(&mut self, key: Key) -> Arc<Mutex<()>> {
        self.turns.retain(|_, turn| turn.strong_count() > 0);
        if let Some(turn) = self.turns.get(&key).and_then(Weak::upgrade) {
            return turn;
        }
        let turn = Arc::new(Mutex::new(()));
        self.turns.insert(key, Arc::downgrade(&turn));
        turn
    }

    /// The news of the ledger. When there were no pauses since the last success, or the user ended them, the count
    /// of lost answers begins again. After a restart some may have been lost, so the next one counts as the third.
    pub fn note(&mut self, connection: &AiConnection) {
        let line = self.lines.entry(connection.id).or_default();
        if line.number != connection.number {
            *line = Line {
                number: connection.number,
                places: std::mem::take(&mut line.places),
                ..Line::default()
            };
            line.lost.count = (connection.failures as usize).min(IN_A_ROW - 1);
        }
        line.failures = connection.failures;
        if line.failures == 0 {
            line.lost = Lost::default();
        }
    }

    /// What is known of the connection, unless that is another session now: then the news is about an earlier key or
    /// account.
    fn line(&mut self, session: AiSession) -> Option<&mut Line> {
        let line = self.lines.get_mut(&session.connection)?;
        (line.number == session.number).then_some(line)
    }

    /// Stands in line for a place. Gives its number there, and what tells when to look again.
    pub fn stand_in_line(&mut self, connection: Uuid, start: Start) -> (u64, Arc<Notify>) {
        let number = self.now();
        let called = Arc::new(Notify::new());
        let line = self.lines.entry(connection).or_default();
        let waiter = (number, called.clone());
        line.places.waiting(start).push_back(waiter);
        (number, called)
    }

    /// Takes a place when there is one and it is the turn of this one.
    pub fn take_place(&mut self, connection: Uuid, number: u64) -> bool {
        let Some(line) = self.lines.get_mut(&connection) else {
            return false;
        };
        let Some(start) = line.next() else {
            return false;
        };
        let places = &mut line.places;
        if places.waiting(start).front().map(|one| one.0) != Some(number) {
            return false;
        }
        places.waiting(start).pop_front();
        places.running += 1;
        let is_ahead = start == Start::ByUser && !places.background.is_empty();
        places.ahead = if is_ahead { places.ahead + 1 } else { 0 };
        true
    }

    /// Leaves the line, if it still stands there, and calls the next one.
    pub fn leave_line(&mut self, connection: Uuid, number: u64) {
        if let Some(line) = self.lines.get_mut(&connection) {
            for waiting in [&mut line.places.by_user, &mut line.places.background] {
                if let Ok(at) = waiting.binary_search_by_key(&number, |one| one.0) {
                    waiting.remove(at);
                }
            }
            line.call();
        }
    }

    pub fn leave_place(&mut self, connection: Uuid) {
        if let Some(line) = self.lines.get_mut(&connection) {
            line.places.running -= 1;
            line.call();
        }
    }

    /// Money came back. Tells whether somebody was refused for want of it since the last time.
    pub fn money_came_back(&mut self) -> bool {
        self.came_back += 1;
        std::mem::take(&mut self.lacks_room)
    }

    /// Somebody hears that there is no room until another day. `false` when money came back since `before`, so that it
    /// is worth another look.
    pub fn has_no_room(&mut self, before: u64) -> bool {
        let holds = self.came_back == before;
        self.lacks_room |= holds;
        holds
    }

    pub fn now(&mut self) -> u64 {
        self.events += 1;
        self.events
    }

    /// Why this question waits, if it does. A wait of more than a day is of a wrong clock.
    pub fn wait_of(
        &mut self,
        session: AiSession,
        key: Key,
        now: Timestamp,
    ) -> Option<(Timestamp, Why)> {
        let line = self.line(session)?;
        let mut refused = line.refused.values().flatten();
        if refused.any(|one| one.waits() && one.key == key) {
            // Nobody knows when another one gets through.
            return Some((now + SignedDuration::from_hours(1), Why::Policy));
        }
        let behind = line.behind.get(&key)?;
        (now < behind.until && behind.until <= now + DAY).then_some((behind.until, behind.why))
    }

    /// A question got a 429. Tells whether it is the question's fault: at the third time, when others got through
    /// meanwhile and all of them were smaller.
    pub fn is_too_large(
        &mut self,
        session: AiSession,
        key: Key,
        size: usize,
        now: Timestamp,
    ) -> bool {
        let Some(line) = self.line(session) else {
            return false;
        };
        let one = line.put_behind(key, now);
        one.busy += 1;
        one.size = size;
        let is_too_large = one.busy >= IN_A_ROW && one.others.is_some();
        if is_too_large {
            line.behind.remove(&key);
        }
        is_too_large
    }

    /// Lets a question wait longer than its connection, so that others go first.
    pub fn go_behind(&mut self, session: AiSession, key: Key, until: Timestamp, now: Timestamp) {
        if let Some(line) = self.line(session) {
            let one = line.put_behind(key, now);
            (one.until, one.why) = (until.min(now + DAY), Why::Busy);
        }
    }

    /// Lets a question wait for a day. Tells whether nothing else got through either.
    pub fn is_all_too_dear(&mut self, session: AiSession, key: Key, now: Timestamp) -> bool {
        let Some(line) = self.line(session) else {
            return false;
        };
        let one = line.put_behind(key, now);
        (one.until, one.why) = (now + DAY, Why::TooDear);
        line.too_dear.insert(key);
        let is_all = line.too_dear.len() >= IN_A_ROW;
        if is_all {
            line.too_dear.clear();
        }
        is_all
    }

    /// An answer of any kind came, so the connection works.
    pub fn heard(&mut self, session: AiSession) {
        if let Some(line) = self.line(session) {
            line.lost = Lost::default();
        }
    }

    /// The AI worked on a question of this size.
    pub fn got_through(&mut self, session: AiSession, key: Key, size: usize) {
        let Some(line) = self.line(session) else {
            return;
        };
        line.too_dear.clear();
        line.behind.remove(&key);
        for one in line.behind.values_mut().filter(|one| one.busy > 0) {
            if size >= one.size {
                // So it was not its size.
                (one.busy, one.others) = (0, None);
            } else {
                one.others = one.others.max(Some(size));
            }
        }
    }

    pub fn lose(&mut self, session: AiSession, most: Amount) -> Lost {
        let Some(Line { lost, .. }) = self.line(session) else {
            return Lost::default();
        };
        lost.count += 1;
        lost.cost = lost.cost.saturating_add(most.cost.unwrap_or(0));
        lost.tokens = lost.tokens.saturating_add(most.tokens);
        *lost
    }

    /// A policy refused a question, which waits now. Tells whether it is probably the account: then none of them
    /// is final.
    pub fn is_refused_everywhere(
        &mut self,
        session: AiSession,
        job: JobKind,
        key: Key,
        feed: Option<Uuid>,
    ) -> bool {
        let event = self.now();
        let Some(line) = self.line(session) else {
            return false;
        };
        let refused = line.refused.entry(job).or_default();
        let before = refused.extract_if(.., |one| one.key == key).next();
        let is_second = before.is_some_and(|one| one.tried != Tried::Once);
        let tried = if is_second { Tried::Twice } else { Tried::Once };
        if refused.len() >= MOST_REFUSED {
            // As after a restart. Nobody may ask for the oldest one any more, because its article changed.
            refused.remove(0);
        }
        refused.push(Refusal {
            key,
            feed,
            event,
            tried,
        });
        // Between two refusals of the same one another got through, so the second tells nothing about the account.
        let waiting = || refused.iter().filter(|one| one.tried == Tried::Once);
        let feeds: HashSet<_> = waiting().map(|one| one.feed).collect();
        let is_all = waiting().count() >= IN_A_ROW && feeds.len() >= REFUSED_FEEDS;
        if is_all {
            refused.clear();
        }
        is_all
    }

    /// This question got through, and it began at `started`. Gives back the refusals from before that are final now,
    /// and tells whether others may be asked once more.
    pub fn end_refusals(
        &mut self,
        session: AiSession,
        job: JobKind,
        key: Key,
        started: u64,
    ) -> (Vec<Refusal>, bool) {
        let refused = self
            .line(session)
            .and_then(|line| line.refused.get_mut(&job));
        let Some(refused) = refused else {
            return (vec![], false);
        };
        refused.retain(|one| one.key != key);
        let is_older = |one: &Refusal| one.waits() && one.event < started;
        let ended = refused.extract_if(.., |one| is_older(one) && one.tried == Tried::Twice);
        let ended = ended.collect();
        let mut is_any = false;
        for one in refused.iter_mut().filter(|one| is_older(one)) {
            one.tried = Tried::MayAgain;
            is_any = true;
        }
        (ended, is_any)
    }

    /// There will be no answer for an article of this feed. Tells whether the job should pause.
    pub fn is_worthless(&mut self, job: JobKind, feed: Option<Uuid>) -> bool {
        let finals = self.finals.entry(job).or_default();
        finals.count += 1;
        finals.feeds.insert(feed);
        let is_all = finals.count >= FINAL_IN_A_ROW && finals.feeds.len() >= FEEDS_IN_A_ROW;
        if is_all {
            *finals = Finals::default();
        }
        is_all
    }

    pub fn has_worth(&mut self, job: JobKind) {
        self.finals.remove(&job);
    }

    /// The user says "Try again".
    pub fn forget_waits(&mut self, connection: Uuid) {
        self.finals.clear();
        if let Some(line) = self.lines.get_mut(&connection) {
            (line.failures, line.lost) = (0, Lost::default());
            line.too_dear.clear();
            line.behind.clear();
            line.refused.clear();
            line.call();
        }
    }
}
