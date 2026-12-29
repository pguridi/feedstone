//! What the gate remembers until the app ends: what is on its way, and what waits. Nothing of it is about money
//! that was used, because only the ledger knows that.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use jiff::{SignedDuration, Timestamp};
use tokio::sync::Mutex;
use uuid::Uuid;

use super::{Amount, Why};
use crate::ai::job::Start;
use crate::fetch::KeyFetcher;
use crate::store::ai::{AiConnection, AiSession, JobKind, Key};

pub(super) const DAY: SignedDuration = SignedDuration::from_hours(24);

/// The most requests at a time for one connection.
const PLACES: usize = 2;
/// So many in a row are no accident: of lost answers, of refusals by a policy, of requests that are too dear, and
/// of 429s for one article.
pub(super) const IN_A_ROW: usize = 3;
/// So many final questions in a row, from so many feeds, pause a job.
const FINAL_IN_A_ROW: usize = 20;
const FEEDS_IN_A_ROW: usize = 5;
/// One feed alone cannot make all refusals look like one of the account.
const REFUSED_FEEDS: usize = 2;

#[derive(Default)]
pub(super) struct Memory {
    /// The fetchers have the keys.
    pub keys: HashMap<Uuid, (AiSession, Arc<KeyFetcher>)>,
    lines: HashMap<Uuid, Line>,
    /// The questions that somebody asks now.
    turns: HashMap<Key, Weak<Mutex<()>>>,
    /// Those that a policy refused, for each connection and job.
    refused: HashMap<(Uuid, JobKind), Vec<Refusal>>,
    finals: HashMap<JobKind, Finals>,
    /// The models that refused a field, by connection.
    pub bare: HashSet<(Uuid, String)>,
    /// Counts what happened, so that it is known what came first.
    events: u64,
}

/// What is known of a connection beside the ledger.
#[derive(Default)]
struct Line {
    /// Whose news these are, see `AiSession`.
    number: i64,
    running: usize,
    /// The pauses that the ledger counted when it was last asked.
    failures: u32,
    lost: Lost,
    /// Those that were too dear since the last answer.
    too_dear: HashSet<Key>,
    /// The articles that go behind the others.
    behind: HashMap<Key, Behind>,
}

impl Line {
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

/// A question that a policy refused. It ends as soon as another one gets through that began later.
pub(super) struct Refusal {
    pub key: Key,
    pub feed: Option<Uuid>,
    event: u64,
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
                running: line.running,
                ..Line::default()
            };
            line.lost.count = (connection.failures as usize).min(IN_A_ROW - 1);
        }
        line.failures = connection.failures;
        if line.failures == 0 {
            line.lost = Lost::default();
        }
    }

    /// Takes a place when there is one. After a failure there is only one until something gets through.
    pub fn take_place(&mut self, connection: Uuid) -> bool {
        let line = self.lines.entry(connection).or_default();
        let is_well = line.failures == 0 && line.lost.count == 0;
        let is_free = line.running < if is_well { PLACES } else { 1 };
        line.running += usize::from(is_free);
        is_free
    }

    pub fn leave_place(&mut self, connection: Uuid) {
        if let Some(line) = self.lines.get_mut(&connection) {
            line.running -= 1;
        }
    }

    pub fn now(&mut self) -> u64 {
        self.events += 1;
        self.events
    }

    /// Why this question waits, if it does. A wait of more than a day is of a wrong clock. What the user starts
    /// waits only for a policy, because the next refusal would tell nothing new.
    pub fn wait_of(
        &self,
        connection: Uuid,
        key: Key,
        start: Start,
        now: Timestamp,
    ) -> Option<(Timestamp, Why)> {
        if self.refused.values().flatten().any(|one| one.key == key) {
            // Nobody knows when another one gets through.
            return Some((now + SignedDuration::from_hours(1), Why::Policy));
        }
        if start == Start::ByUser {
            return None;
        }
        let behind = self.lines.get(&connection)?.behind.get(&key)?;
        (now < behind.until && behind.until <= now + DAY).then_some((behind.until, behind.why))
    }

    /// A question got a 429. Tells whether it is the question's fault: at the third time, when others got through
    /// meanwhile and all of them were smaller.
    pub fn is_too_large(
        &mut self,
        connection: Uuid,
        key: Key,
        size: usize,
        now: Timestamp,
    ) -> bool {
        let line = self.lines.entry(connection).or_default();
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
    pub fn go_behind(&mut self, connection: Uuid, key: Key, until: Timestamp, now: Timestamp) {
        let line = self.lines.entry(connection).or_default();
        let one = line.put_behind(key, now);
        (one.until, one.why) = (until.min(now + DAY), Why::Busy);
    }

    /// Lets a question wait for a day. Tells whether nothing else got through either.
    pub fn is_all_too_dear(&mut self, connection: Uuid, key: Key, now: Timestamp) -> bool {
        let line = self.lines.entry(connection).or_default();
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
    pub fn heard(&mut self, connection: Uuid) {
        self.lines.entry(connection).or_default().lost = Lost::default();
    }

    /// The AI worked on a question of this size.
    pub fn got_through(&mut self, connection: Uuid, key: Key, size: usize) {
        let line = self.lines.entry(connection).or_default();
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

    pub fn lose(&mut self, connection: Uuid, most: Amount) -> Lost {
        let lost = &mut self.lines.entry(connection).or_default().lost;
        lost.count += 1;
        lost.cost = lost.cost.saturating_add(most.cost.unwrap_or(0));
        lost.tokens = lost.tokens.saturating_add(most.tokens);
        *lost
    }

    /// A policy refused a question, which waits now. Tells whether it is probably the account: then none of them
    /// is final.
    pub fn is_refused_everywhere(
        &mut self,
        connection: Uuid,
        job: JobKind,
        key: Key,
        feed: Option<Uuid>,
    ) -> bool {
        let event = self.now();
        let refused = self.refused.entry((connection, job)).or_default();
        refused.push(Refusal { key, feed, event });
        let feeds: HashSet<_> = refused.iter().map(|one| one.feed).collect();
        let is_all = refused.len() >= IN_A_ROW && feeds.len() >= REFUSED_FEEDS;
        if is_all {
            refused.clear();
        }
        is_all
    }

    /// Something got through that began at `started`: gives back the refusals from before, which are final now.
    pub fn end_refusals(&mut self, connection: Uuid, job: JobKind, started: u64) -> Vec<Refusal> {
        let refused = self.refused.entry((connection, job)).or_default();
        refused.extract_if(.., |one| one.event < started).collect()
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
        self.refused.retain(|(of, _), _| *of != connection);
        self.finals.clear();
        if let Some(line) = self.lines.get_mut(&connection) {
            (line.failures, line.lost) = (0, Lost::default());
            line.too_dear.clear();
            line.behind.clear();
        }
    }
}
