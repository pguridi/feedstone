//! The only way to an AI. Every request passes here: it is checked, its price is reserved, it is sent, and what it
//! used is counted, in this order.
//!
//! The compiler holds the door: only a [`Question`] can be sent with a key, and only this module can make one, from
//! money that is reserved. What was reserved counts as used until the ledger is told something else. So a panic, a
//! request that nobody waits for any more, and the end of the app cost what was reserved, and never less than what
//! was paid.

mod memory;
mod question;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use uuid::Uuid;

pub use question::Question;

use super::format::{Ask, Came, Fault, Format, Model, Thinking};
use super::job::{Job, Start};
use super::prices::MOST_INPUT;
use super::text::shortened;
use super::{Rules, Use};
use crate::fetch::{FetchError, KeyAnswer, KeyError, KeyFetcher, Limits, SetupError};
use crate::pipeline::blocking;
use crate::secrets::Secret;
use crate::store::ai::{
    AiConnection, AiSession, ChoiceState, ConnectionState, Found, Key, ModelChoice, Moment, NoRoom,
    Outcome, PaidBy, Pause, PauseWhy, Provider, Request, Reservation, Reserved, TextForAi,
};
use crate::store::{Store, StoreError};
use memory::{Memory, Refusal};

/// What an answer may need.
const LIMITS: Limits = Limits {
    max_bytes: 1_000_000,
    timeout: Duration::from_secs(120),
};

/// Tells the time, and what core does not know: where the days of the user begin.
pub trait Clock: Send + Sync {
    fn moment(&self) -> Moment;
    /// When this day begins where the user is.
    fn start_of(&self, day: Date) -> Timestamp;
}

/// What a request can use at most. The cost is in billionths of a dollar, and `None` when it does not count as
/// money.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Amount {
    pub tokens: u64,
    pub cost: Option<u64>,
}

/// The user agreed in a native question to one request above the limit, for at most the amount that was shown. It
/// cannot be copied, and the gate takes it.
#[derive(Debug)]
pub struct Permit(Amount);

impl Permit {
    pub fn for_one(shown: Amount) -> Permit {
        Permit(shown)
    }
}

/// Why there is no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum No {
    /// Automatic work is turned off for this job, or for the ChatGPT plan.
    Off,
    /// An article of a private feed, which the user did not allow for an AI outside this computer.
    NotAllowed,
    /// There will be no answer to this question, or its article is gone.
    LeftOut,
    /// The article has no words yet. They can still come.
    NoWords,
    Wait {
        until: Timestamp,
        why: Why,
    },
    /// Nothing happens until the user does something.
    NeedsUser(Why),
    /// It needs a [`Permit`].
    AboveLimit {
        most: Amount,
    },
    /// This time. Whether the question can be asked again, its `Results` know.
    Failed(Why),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Nobody was chosen for this job.
    NoChoice,
    /// "Auto" was chosen, and nothing is there yet that picks a model.
    Auto,
    NotConnected,
    KeyRefused,
    /// It is not stored, so the user has to enter it again.
    NoKey,
    /// The system does not give us the key, or nobody gave it to the gate yet.
    KeyLocked,
    /// The account or the country may not do this.
    AccountNotAllowed,
    /// The job stopped after too many answers without worth. Until "Try again".
    JobPaused,
    ModelGone,
    /// The user has to set a limit in tokens first.
    NeedsLimit,
    /// The model has a price, but nobody can compute what the request costs.
    NoCost,
    /// The limit of the month in dollars or tokens, or that of the day for the ChatGPT plan.
    Limit,
    /// The share of the feed for this day.
    FeedShare,
    Busy,
    NoMoney,
    /// The provider or the network does not work.
    Down,
    /// More than the account may have open at once.
    TooDear,
    /// The provider refused the text, and maybe the account.
    Policy,
    /// It may have been paid, and no answer came. It is asked once more after a day.
    Unknown,
    DoesNotFit,
    Cut,
    Refused,
    TooLarge,
    /// The provider did not take this request.
    Rejected,
    /// Our database failed.
    Store,
}

/// Why the gate did not take a key.
#[derive(Debug, thiserror::Error)]
pub enum KeyNotTaken {
    /// It was disconnected or connected again meanwhile.
    #[error("the connection is another one now")]
    Outdated,
    #[error(transparent)]
    Setup(#[from] SetupError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// One for the whole app, because it counts in memory what is on its way.
pub struct Gate {
    store: Arc<Store>,
    clock: Box<dyn Clock>,
    limits: Limits,
    memory: Mutex<Memory>,
    pauses: Mutex<()>,
}

/// The most bytes of a request. Above 100,000 tokens some models cost several times as much, and a byte is at most
/// one token.
const MAX_REQUEST: usize = 90_000;
/// Above it no price is known.
const _: () = assert!(MAX_REQUEST as u64 + ADDED <= MOST_INPUT);
/// What providers add to a request, in tokens.
const ADDED: u64 = 1_000;
/// In tokens, without the thinking.
const MAX_ANSWER: u32 = 4_000;
/// In tokens, for a model that thinks, or of which nobody knows.
const THINKING: u32 = 25_000;
/// The ChatGPT plan takes no limit, so this is what is reserved for the answer and the thinking.
const PLAN_ANSWER: u32 = 10_000;
/// For what nobody reports: a token has about four bytes.
const BYTES_OF_A_TOKEN: usize = 4;
/// Only a request with more tokens can be too large for what an account may send in a minute. A label has at most
/// 4,500, and the limits that providers write down begin at 500,000. Lower ones are those of free models, of new
/// accounts and of users who set one.
const LARGE: usize = 8_000;

const SECOND: SignedDuration = SignedDuration::from_secs(1);
const MINUTE: SignedDuration = SignedDuration::from_mins(1);
const HOUR: SignedDuration = SignedDuration::from_hours(1);

/// A question that is ready to be asked. It has no `Debug`, because it holds the words of an article.
struct Ready {
    connection: AiConnection,
    choice: ModelChoice,
    fetcher: Arc<KeyFetcher>,
    format: Format,
    /// Its facts hold until the end of the request, also when a new list comes meanwhile.
    model: Model,
    is_bare: bool,
    /// The leave to send the words of each article. The words themselves are in the body.
    texts: Vec<TextForAi>,
    key: Key,
    body: String,
    most: Use,
}

impl Ready {
    /// The most that it counts for.
    fn amount(&self) -> Amount {
        Amount {
            tokens: self.most.input.saturating_add(self.most.output),
            cost: self.most.cost.filter(|_| self.connection.counts_dollars()),
        }
    }
}

/// A request that was sent.
struct Asked<'a> {
    job: &'a Job<'a>,
    ready: &'a Ready,
    /// Its place among the events of the memory.
    started: u64,
    /// Gives an answer that fits as it is stored.
    checked: &'a (dyn Fn(&str) -> Option<String> + Sync),
}

/// What came of one request.
enum Round {
    /// The answer, as it is stored.
    Fits(String),
    /// Once more from the first step.
    Again,
    /// The same, because the answer did not fit.
    DoesNotFit,
}

/// An answer that counts.
enum Said {
    Complete(String),
    DoesNotFit,
    Cut,
    Refused,
    RefusedByPolicy,
}

/// What a request came to.
enum End {
    /// The AI worked on it.
    Said(Said, Option<Use>),
    /// It surely did not.
    Fault(Fault, Option<Duration>),
    /// It got nothing.
    NotSent,
    /// Nobody knows.
    Lost,
}

/// One of the places of a connection. It is free again when this goes, whatever happens.
struct Place<'a> {
    gate: &'a Gate,
    connection: Uuid,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.gate.memory().leave_place(self.connection);
    }
}

/// Stands in line for a place. When this goes, with or without one, the next is called.
struct Waits<'a> {
    gate: &'a Gate,
    connection: Uuid,
    number: u64,
}

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        self.gate.memory().leave_line(self.connection, self.number);
    }
}

impl From<PauseWhy> for Why {
    fn from(why: PauseWhy) -> Why {
        match why {
            PauseWhy::Busy => Why::Busy,
            PauseWhy::NoMoney => Why::NoMoney,
            PauseWhy::Down => Why::Down,
        }
    }
}

impl From<StoreError> for No {
    fn from(_: StoreError) -> No {
        No::Failed(Why::Store)
    }
}

impl Gate {
    pub fn new(store: Arc<Store>, clock: Box<dyn Clock>) -> Gate {
        Gate::with_limits(store, clock, LIMITS)
    }

    pub fn with_limits(store: Arc<Store>, clock: Box<dyn Clock>, limits: Limits) -> Gate {
        Gate {
            store,
            clock,
            limits,
            memory: Mutex::default(),
            pauses: Mutex::default(),
        }
    }

    /// Gives the gate the key of a connection, also one that was renewed within a session. It goes only to the address
    /// that the ledger has for it. A connection whose key was refused is not connected by this: set that afterwards.
    pub fn set_key(&self, session: AiSession, key: Option<Secret>) -> Result<(), KeyNotTaken> {
        // Not while a 401 looks at which key it was, or while it is forgotten.
        let turn = self.pausing();
        let connection = self.connection(session.connection)?;
        let connection = connection
            .filter(|one| one.session() == session && one.state != ConnectionState::Disconnected);
        let connection = connection.ok_or(KeyNotTaken::Outdated)?;
        let fetcher = KeyFetcher::new(connection.address, connection.reach, key)?;
        let key = (session, Arc::new(fetcher));
        self.memory().keys.insert(session.connection, key);
        drop(turn);
        self.end_waits();
        Ok(())
    }

    /// Nothing more is sent. What is on its way ends as usual.
    pub fn forget_key(&self, connection: Uuid) {
        let _turn = self.pausing();
        self.memory().keys.remove(&connection);
    }

    /// The user wants no more waiting: ends the pause of a connection and of its jobs, and what waits in memory.
    /// Payments that nobody knows about still wait for their day.
    pub fn try_again(&self, connection: Uuid) -> Result<(), StoreError> {
        let Some(connection) = self.connection(connection)? else {
            return Err(StoreError::NotFound);
        };
        self.store.end_ai_pauses(connection.session())?;
        self.memory().forget_waits(connection.id);
        self.end_waits();
        Ok(())
    }

    /// Tells whoever sleeps until the end of a [`No::Wait`] that one of them ended early, so that it is worth asking
    /// again. Take it before asking, and then nothing is missed: `changed()` also returns for what came meanwhile.
    pub fn ended_waits(&self) -> watch::Receiver<()> {
        self.store.ended_ai_waits()
    }

    /// For what ends in memory. The ledger tells by itself what the user changes there: see `Store::change_ai`.
    fn end_waits(&self) {
        self.store.end_ai_waits();
    }

    /// Asks, unless something speaks against it or the answer is known already. It can wait for other requests.
    /// When it is dropped before it sent something, nothing was reserved. A permit counts only for what the user starts.
    pub async fn run<T: DeserializeOwned>(
        &self,
        job: &Job<'_>,
        permit: Option<Permit>,
    ) -> Result<T, No> {
        let read = |answer: &str| job.schema.read::<T>(answer).ok();
        // Only what was checked is stored.
        let checked = |answer: &str| {
            read(answer)?;
            let value: Value = job.schema.read(answer).ok()?;
            Some(value.to_string())
        };
        let answer = self.answer(job, permit, &checked).await?;
        read(&answer).ok_or(No::LeftOut)
    }

    async fn answer(
        &self,
        job: &Job<'_>,
        permit: Option<Permit>,
        checked: &(dyn Fn(&str) -> Option<String> + Sync),
    ) -> Result<String, No> {
        // It holds in each round, because after one that can have been paid there is no other.
        let permit = permit.filter(|_| job.start == Start::ByUser);
        let mut unfit = 0;
        loop {
            let first = blocking(|| self.prepare(job))?;
            let (key, connection) = (first.key, first.connection.id);
            let turn = self.memory().turn(key);
            // Without a place, when nobody else asks it now.
            if let Ok(_turn) = turn.try_lock()
                && let Some(answer) = blocking(|| self.known(job, &first))?
            {
                return Ok(answer);
            }
            // Its text is not needed while it waits.
            drop(first);
            // First the place and then the turn, or the user would wait behind the background for the same question.
            let _place = self.place(connection, job.start).await;
            let _turn = turn.lock().await;
            // Everything again, because that can have taken long. From here to the request nothing waits.
            let ready = blocking(|| self.prepare(job))?;
            if (ready.key, ready.connection.id) != (key, connection) {
                continue;
            }
            if let Some(answer) = blocking(|| self.known(job, &ready))? {
                return Ok(answer);
            }
            let asked = Asked {
                job,
                ready: &ready,
                started: self.memory().now(),
                checked,
            };
            let Some(reservation) = blocking(|| self.reserve(job, &ready, permit.as_ref()))? else {
                continue;
            };
            let question = Question::new(&reservation, ready.format, &ready.body);
            let answer = self.send(&ready.fetcher, &question).await;
            let end = blocking(|| self.close(&asked, reservation, answer));
            match end? {
                Round::Fits(answer) => return Ok(answer),
                Round::Again => {}
                Round::DoesNotFit => {
                    unfit += 1;
                    if unfit >= job.max_paid {
                        blocking(|| self.end(job, &ready))?;
                    }
                    // The user agreed to one.
                    if unfit >= job.max_paid || permit.is_some() {
                        return Err(No::Failed(Why::DoesNotFit));
                    }
                }
            }
        }
    }

    /// Steps 1 and 2: whether it is allowed, and whether the text may leave. Then the request, as it would be sent.
    fn prepare(&self, job: &Job) -> Result<Ready, No> {
        let (choice, connection) = self.allowed(job)?;
        let ModelChoice::Named(name) = &choice else {
            return Err(No::NeedsUser(Why::Auto));
        };
        let (text, texts) = self.text(job, &connection)?;
        let model = self.store.ai_model(connection.id, name)?;
        let model = model.ok_or(No::NeedsUser(Why::ModelGone))?;
        let fetcher = self.fetcher(&connection);
        let fetcher = fetcher.ok_or(No::NeedsUser(Why::KeyLocked))?;
        let of = (connection.id, model.id.clone());
        let is_bare = self.memory().bare.contains(&of);
        let model = if is_bare { model.bare() } else { model };
        let format = Format::from(connection.provider);
        let max_answer = longest_answer(job, &connection, &model);
        let body = format.request(&Ask {
            model: &model,
            rules: &job.rules,
            text: &text,
            schema: job.schema,
            max_answer,
        });
        Ok(Ready {
            key: key_of(job, &model.id, &text),
            most: most_of(format, &model, body.len(), max_answer),
            choice,
            connection,
            fetcher,
            format,
            model,
            is_bare,
            texts,
            body,
        })
    }

    /// Step 1.
    fn allowed(&self, job: &Job) -> Result<(ModelChoice, AiConnection), No> {
        let choice = self.store.ai_choice(job.kind)?;
        let choice = choice.ok_or(No::NeedsUser(Why::NoChoice))?;
        let connection = self.connection(choice.connection)?;
        let connection = connection.ok_or(No::NeedsUser(Why::NotConnected))?;
        if job.start == Start::Automatic {
            let is_plan = connection.paid_by == PaidBy::Plan;
            if !choice.automatic || (is_plan && !self.store.ai_budget()?.plan_in_background) {
                return Err(No::Off);
            }
        }
        let why = match (connection.state, choice.state) {
            (ConnectionState::Disconnected, _) => Why::NotConnected,
            (ConnectionState::KeyRefused, _) => Why::KeyRefused,
            (ConnectionState::NoKey, _) => Why::NoKey,
            (ConnectionState::KeyLocked, _) => Why::KeyLocked,
            (ConnectionState::NotAllowed, _) => Why::AccountNotAllowed,
            (ConnectionState::Connected, ChoiceState::Paused) => Why::JobPaused,
            (ConnectionState::Connected, ChoiceState::ModelGone) => Why::ModelGone,
            (ConnectionState::Connected, ChoiceState::Ready) => {
                self.memory().note(&connection);
                return Ok((choice.model, connection));
            }
        };
        Err(No::NeedsUser(why))
    }

    /// Step 2: the words of the articles, shortened. The ledger gives them only when this AI may read them.
    fn text(&self, job: &Job, connection: &AiConnection) -> Result<(String, Vec<TextForAi>), No> {
        let mut words = String::new();
        let mut texts = vec![];
        for article in &job.articles {
            let found = self.store.text_for_ai(*article, connection.reach);
            let mut found = found.map_err(|error| match error {
                StoreError::NotAllowed => No::NotAllowed,
                StoreError::NotFound => No::LeftOut,
                error => error.into(),
            })?;
            let is_private = found.is_private();
            // Long ones are not kept while the request runs.
            let (title, text) = (found.title.take(), std::mem::take(&mut found.text));
            for part in [title.unwrap_or_default(), text] {
                let room = job.max_input.saturating_sub(words.len());
                let part = shortened(&part, is_private, room);
                if !words.is_empty() && !part.is_empty() {
                    words.push('\n');
                }
                words.push_str(&part);
            }
            texts.push(found);
        }
        words.truncate(words.floor_char_boundary(job.max_input));
        if words.is_empty() && !job.articles.is_empty() {
            return Err(No::NoWords);
        }
        Ok((words, texts))
    }

    /// Step 3, and what waits. `None`: it can be asked.
    fn known(&self, job: &Job, ready: &Ready) -> Result<Option<String>, No> {
        let now = self.now();
        let found = self.store.find_ai_result(job.results, &ready.key)?;
        let session = ready.connection.session();
        let wait = self.memory().wait_of(session, ready.key, now);
        let is_automatic = job.start == Start::Automatic;
        match found {
            Found::Known(answer) => return Ok(Some(answer)),
            Found::Final => return Err(No::LeftOut),
            Found::Open { .. } if is_automatic && let Some((until, why)) = wait => {
                return Err(No::Wait { until, why });
            }
            // Not final, as long as it could be the fault of the account.
            Found::Open { paid, .. }
                if paid >= job.max_paid && matches!(wait, Some((_, Why::Policy))) =>
            {
                return Err(No::Failed(Why::Policy));
            }
            Found::Open {
                paid,
                unknown,
                last,
            } if paid >= job.max_paid => {
                // One more when an answer was lost, and then no more.
                if paid > job.max_paid || unknown == 0 {
                    self.end(job, ready)?;
                    return Err(No::LeftOut);
                }
                // One in the future is of a wrong clock.
                let until = last
                    .filter(|last| *last <= now)
                    .map(|last| last + memory::DAY);
                if let Some(until) = until.filter(|until| now < *until) {
                    let why = Why::Unknown;
                    return Err(No::Wait { until, why });
                }
            }
            Found::Open { .. } => {}
        }
        // The user can try at any time.
        if let Some(Pause { until, why }) = ready.connection.pause
            && is_automatic
        {
            let why = why.into();
            return Err(No::Wait { until, why });
        }
        if is_too_long(ready) {
            self.end(job, ready)?;
            return Err(No::Failed(Why::TooLarge));
        }
        Ok(None)
    }

    /// Step 4, and a last look. `None` when something changed just now, so that all begins again.
    fn reserve(
        &self,
        job: &Job,
        ready: &Ready,
        permit: Option<&Permit>,
    ) -> Result<Option<Reservation>, No> {
        let connection = &ready.connection;
        let most = ready.amount();
        if let Some(Permit(shown)) = permit {
            let fits = match (most.cost, shown.cost) {
                (Some(most), Some(shown)) => most <= shown,
                (None, None) => true,
                _ => false,
            };
            if !fits || most.tokens > shown.tokens {
                return Err(No::AboveLimit { most });
            }
        }
        let request = Request {
            connection: connection.id,
            job: job.kind,
            texts: &ready.texts,
            model: &ready.model.id,
            payer: job.payer,
            most: ready.most,
            has_prices: ready.model.prices.is_some(),
            above_limit: permit.is_some(),
        };
        let at = self.clock.moment();
        let before = self.memory().came_back;
        let reserved = self
            .store
            .reserve_ai(&request, job.results, &ready.key, at)?;
        let reservation = match reserved {
            Reserved::Yes(reservation) => reservation,
            // It is read again, and then either refused or shortened as a private one.
            Reserved::No(NoRoom::Private) => return Ok(None),
            Reserved::No(why) => {
                let no = self.no_room(job, connection, why, most, at);
                // What an answer used never gives the share of a feed back, so that wait holds.
                let is_late = matches!(
                    no,
                    No::Wait {
                        why: Why::Limit,
                        ..
                    }
                ) && !self.memory().has_no_room(before);
                return if is_late { Ok(None) } else { Err(no) };
            }
        };
        if self.is_as_before(job, ready)? {
            return Ok(Some(reservation));
        }
        self.store
            .give_back_ai(reservation, job.results, &ready.key, false)?;
        self.money_came_back();
        Ok(None)
    }

    /// Whether the user changed nothing since the text was read: the switches, the connection and its key. Whether
    /// the texts may be sent was asked together with the reservation.
    fn is_as_before(&self, job: &Job, ready: &Ready) -> Result<bool, No> {
        let Ok((choice, connection)) = self.allowed(job) else {
            return Ok(false);
        };
        Ok(choice == ready.choice && self.has_same_key(&connection, ready))
    }

    /// The fetcher with the key of this connection, unless that is of an earlier session.
    pub(super) fn fetcher(&self, connection: &AiConnection) -> Option<Arc<KeyFetcher>> {
        let memory = self.memory();
        let (session, fetcher) = memory.keys.get(&connection.id)?;
        (*session == connection.session()).then(|| fetcher.clone())
    }

    /// Whether the key in use for this connection is that of the request.
    fn has_same_key(&self, connection: &AiConnection, ready: &Ready) -> bool {
        let fetcher = self.fetcher(connection);
        fetcher.is_some_and(|one| Arc::ptr_eq(&one, &ready.fetcher))
    }

    /// Of what was reserved, all or a part. Whoever heard that there is no room can look again.
    fn money_came_back(&self) {
        if self.memory().money_came_back() {
            self.end_waits();
        }
    }

    fn no_room(
        &self,
        job: &Job,
        connection: &AiConnection,
        why: NoRoom,
        most: Amount,
        at: Moment,
    ) -> No {
        let tomorrow = at.today.tomorrow().unwrap_or(Date::MAX);
        let next_month = at.today.last_of_month().tomorrow().unwrap_or(Date::MAX);
        let (day, why) = match why {
            NoRoom::Private => return No::NotAllowed,
            NoRoom::NotConnected => return No::NeedsUser(Why::NotConnected),
            NoRoom::NeedsLimit => return No::NeedsUser(Why::NeedsLimit),
            NoRoom::NoCost => return No::NeedsUser(Why::NoCost),
            NoRoom::Feed => (tomorrow, Why::FeedShare),
            NoRoom::Dollars | NoRoom::Tokens if job.start == Start::ByUser => {
                return No::AboveLimit { most };
            }
            NoRoom::Tokens if connection.paid_by == PaidBy::Plan => (tomorrow, Why::Limit),
            NoRoom::Dollars | NoRoom::Tokens => (next_month, Why::Limit),
        };
        No::Wait {
            until: self.clock.start_of(day),
            why,
        }
    }

    /// Step 5. The computer can sleep meanwhile. Then the connection is dead, and the clock of the client stood
    /// still, so ours decides.
    async fn send(
        &self,
        fetcher: &KeyFetcher,
        question: &Question<'_>,
    ) -> Result<KeyAnswer, KeyError> {
        let timeout = self.limits.timeout;
        let start = self.now();
        let slept = async {
            loop {
                tokio::time::sleep(timeout / 10).await;
                // The body of an error has a tenth of its own.
                if self.now() > start + timeout + timeout / 5 {
                    break;
                }
            }
        };
        tokio::select! {
            biased;
            answer = fetcher.ask(question, self.limits) => answer,
            () = slept => Err(KeyError::Unknown(FetchError::Timeout)),
        }
    }

    /// Steps 6 and 7. The reservation ends here in one of three ways: it is settled, given back, or left, and
    /// then it counts.
    fn close(
        &self,
        asked: &Asked,
        reservation: Reservation,
        answer: Result<KeyAnswer, KeyError>,
    ) -> Result<Round, No> {
        let Asked { job, ready, .. } = *asked;
        let (session, key) = (ready.connection.session(), &ready.key);
        let give_back = |reservation, is_final| {
            self.store
                .give_back_ai(reservation, job.results, key, is_final)?;
            self.money_came_back();
            Ok::<_, No>(())
        };
        let end = read(ready, answer);
        if !matches!(end, End::Lost | End::NotSent) {
            self.memory().heard(session);
        }
        // The user hears it at once, and nothing changes for the background: from here on all that passes is about that.
        if job.start == Start::ByUser
            && let Some(why) = passing(&end)
        {
            if !matches!(end, End::Lost) {
                give_back(reservation, false)?;
            }
            return Err(No::Failed(why));
        }
        let (fault, wait) = match end {
            End::Said(said, used) => {
                return self.settle(asked, reservation, said, used);
            }
            End::Lost => {
                // The reservation stays, and counts.
                return Err(self.lose(job, ready)?);
            }
            End::NotSent => {
                give_back(reservation, false)?;
                return Err(self.fail(ready, PauseWhy::Down, None)?);
            }
            End::Fault(fault, wait) => (fault, wait),
        };
        // Only about this one request, and it would end the same way again.
        let final_why = match fault {
            Fault::FieldRefused if ready.is_bare => Some(Why::Rejected),
            Fault::Other => Some(Why::Rejected),
            Fault::TooLarge => Some(Why::TooLarge),
            Fault::Busy if ready.body.len() > LARGE * BYTES_OF_A_TOKEN => {
                let (size, now) = (ready.body.len(), self.now());
                let is_too_large = self.memory().is_too_large(session, *key, size, now);
                is_too_large.then_some(Why::TooLarge)
            }
            _ => None,
        };
        give_back(reservation, final_why.is_some())?;
        if let Some(why) = final_why {
            self.works(ready)?;
            self.count_final(job, ready, feed_of(ready))?;
            return Err(No::Failed(why));
        }
        let state = |state, why| -> Result<Round, No> {
            self.store.set_ai_state(session, state)?;
            Err(No::NeedsUser(why))
        };
        match fault {
            Fault::FieldRefused => {
                let of = (session.connection, ready.model.id.clone());
                self.memory().bare.insert(of);
                Ok(Round::Again)
            }
            Fault::KeyRefused => {
                let _turn = self.pausing();
                // That was the key of before, and there is another one now.
                if !self.has_same_key(&ready.connection, ready) {
                    return Ok(Round::Again);
                }
                state(ConnectionState::KeyRefused, Why::KeyRefused)
            }
            Fault::NotAllowed => state(ConnectionState::NotAllowed, Why::AccountNotAllowed),
            Fault::ModelGone => {
                self.set_choice(job, ready, ChoiceState::ModelGone)?;
                Err(No::NeedsUser(Why::ModelGone))
            }
            Fault::NoMoney { until } => {
                let now = self.now();
                // One that is over tells nothing, so it waits as after any failure.
                let wait = until.map_or(memory::DAY, |until| until.duration_since(now));
                let wait = Some(wait).filter(|wait| wait.is_positive());
                Err(self.fail(ready, PauseWhy::NoMoney, wait)?)
            }
            Fault::Busy => {
                // At least a second, and longer each time.
                let least = doubled(SECOND, self.failures(ready)?);
                let wait = wait.map(|wait| least.max(wait.try_into().unwrap_or(memory::DAY)));
                let no = self.fail(ready, PauseWhy::Busy, wait)?;
                if let No::Wait { until, .. } = no {
                    // The others have as long again to go first.
                    let now = self.now();
                    let later = until + until.duration_since(now);
                    self.memory().go_behind(session, *key, later, now);
                }
                Err(no)
            }
            Fault::TooDear => {
                let now = self.now();
                if self.memory().is_all_too_dear(session, *key, now) {
                    let day = Some(memory::DAY);
                    return Err(self.fail(ready, PauseWhy::NoMoney, day)?);
                }
                Err(No::Wait {
                    until: now + memory::DAY,
                    why: Why::TooDear,
                })
            }
            // `read` makes no fault of these, and those above were final.
            Fault::Cut
            | Fault::Refused
            | Fault::RefusedByPolicy
            | Fault::Unknown
            | Fault::TooLarge
            | Fault::Other => Err(No::Failed(Why::Rejected)),
        }
    }

    /// The AI worked, so it counts, whatever the answer is worth.
    fn settle(
        &self,
        asked: &Asked,
        reservation: Reservation,
        said: Said,
        used: Option<Use>,
    ) -> Result<Round, No> {
        let Asked { job, ready, .. } = *asked;
        let (session, key) = (ready.connection.session(), ready.key);
        let is_policy = matches!(said, Said::RefusedByPolicy);
        let outcome = match said {
            Said::Complete(answer) => match (asked.checked)(&answer) {
                Some(answer) => Outcome::Fits(answer),
                None => Outcome::DoesNotFit,
            },
            // It can be asked again, until it is known whose fault it was.
            Said::DoesNotFit | Said::RefusedByPolicy => Outcome::DoesNotFit,
            Said::Cut => Outcome::Cut,
            Said::Refused => Outcome::Refused,
        };
        let at = self.clock.moment();
        self.store
            .settle_ai(reservation, used.as_ref(), job.results, &key, &outcome, at)?;
        self.money_came_back();
        self.memory().got_through(session, key, ready.body.len());
        self.works(ready)?;
        let feed = feed_of(ready);
        if is_policy {
            let is_account = self
                .memory()
                .is_refused_everywhere(session, job.kind, key, feed);
            if is_account {
                self.set_choice(job, ready, ChoiceState::Paused)?;
                return Err(No::NeedsUser(Why::JobPaused));
            }
            return Err(match job.start {
                Start::ByUser => No::Failed(Why::Policy),
                Start::Automatic => No::Wait {
                    until: at.now + HOUR,
                    why: Why::Policy,
                },
            });
        }
        let started = asked.started;
        let (refused, may_ask_again) = self.memory().end_refusals(session, job.kind, key, started);
        if may_ask_again {
            self.end_waits();
        }
        for Refusal { key, feed, .. } in refused {
            self.store.end_ai_question(job.results, &key)?;
            self.count_final(job, ready, feed)?;
        }
        let why = match outcome {
            Outcome::Fits(answer) => {
                self.memory().has_worth(job.kind);
                return Ok(Round::Fits(answer));
            }
            Outcome::DoesNotFit => return Ok(Round::DoesNotFit),
            Outcome::Cut => Why::Cut,
            Outcome::Refused => Why::Refused,
        };
        self.count_final(job, ready, feed)?;
        Err(No::Failed(why))
    }

    /// There will be no answer to this question.
    fn end(&self, job: &Job, ready: &Ready) -> Result<(), No> {
        self.store.end_ai_question(job.results, &ready.key)?;
        self.count_final(job, ready, feed_of(ready))
    }

    fn count_final(&self, job: &Job, ready: &Ready, feed: Option<Uuid>) -> Result<(), No> {
        let should_pause = self.memory().is_worthless(job.kind, feed);
        if should_pause {
            self.set_choice(job, ready, ChoiceState::Paused)?;
        }
        Ok(())
    }

    fn set_choice(&self, job: &Job, ready: &Ready, state: ChoiceState) -> Result<(), No> {
        let session = ready.connection.session();
        self.store
            .set_ai_choice_state(job.kind, session, &ready.choice, state)?;
        Ok(())
    }

    /// Something got through, so the next pause is short again. One that began while this request was on its way
    /// is newer, and stays.
    fn works(&self, ready: &Ready) -> Result<(), No> {
        let _turn = self.pausing();
        let Some(connection) = self.connection(ready.connection.id)? else {
            return Ok(());
        };
        let is_newer = connection.pause.is_some() && connection.pause != ready.connection.pause;
        if connection.failures > 0 && !is_newer {
            let session = ready.connection.session();
            self.store.set_ai_pause(session, None, self.now())?;
        }
        Ok(())
    }

    /// Nobody knows whether it was paid, so what was reserved stays, and few of these may follow each other.
    fn lose(&self, job: &Job, ready: &Ready) -> Result<No, No> {
        let connection = &ready.connection;
        let most = ready.amount();
        let lost = self.memory().lose(connection.session(), most);
        if lost.count < memory::IN_A_ROW {
            return self.fail(ready, PauseWhy::Down, None);
        }
        // From an hour on, and never shorter than after any other failure.
        let more = (lost.count - memory::IN_A_ROW) as u32;
        let wait = doubled(HOUR, more).max(self.next_wait(ready)?);
        let no = self.fail(ready, PauseWhy::Down, Some(wait))?;
        let tenth = |limit: u64, used: u64| used > limit / 10;
        let is_too_much = (most.cost.is_some()
            && tenth(self.store.ai_budget()?.month_limit, lost.cost))
            || connection
                .token_limit
                .is_some_and(|limit| tenth(limit, lost.tokens));
        if !is_too_much {
            return Ok(no);
        }
        self.set_choice(job, ready, ChoiceState::Paused)?;
        Ok(No::NeedsUser(Why::JobPaused))
    }

    /// Lets the connection wait: for so long, or longer after each failure. A longer pause stays. Gives
    /// what the job hears.
    fn fail(&self, ready: &Ready, why: PauseWhy, wait: Option<SignedDuration>) -> Result<No, No> {
        let _turn = self.pausing();
        let now = self.now();
        let wait = match wait {
            Some(wait) => wait,
            None => self.next_wait(ready)?,
        };
        let mut until = now + wait.min(memory::DAY);
        let before = self.connection(ready.connection.id)?;
        match before.and_then(|one| one.pause) {
            Some(before) if before.until >= until => until = before.until,
            _ => {
                let session = ready.connection.session();
                self.store
                    .set_ai_pause(session, Some(Pause { until, why }), now)?;
            }
        }
        if let Some(connection) = self.connection(ready.connection.id)? {
            self.memory().note(&connection);
        }
        let why = why.into();
        Ok(No::Wait { until, why })
    }

    fn next_wait(&self, ready: &Ready) -> Result<SignedDuration, No> {
        let first = match ready.connection.paid_by {
            PaidBy::Plan => HOUR,
            PaidBy::Key | PaidBy::Nothing => MINUTE,
        };
        Ok(doubled(first, self.failures(ready)?))
    }

    /// The pauses since the last success, as the ledger counts them.
    fn failures(&self, ready: &Ready) -> Result<u32, No> {
        let connection = self.connection(ready.connection.id)?;
        Ok(connection.map_or(0, |one| one.failures))
    }

    /// In the order in which they came, but the user first.
    async fn place(&self, connection: Uuid, start: Start) -> Place<'_> {
        let (number, called) = self.memory().stand_in_line(connection, start);
        let _waits = Waits {
            gate: self,
            connection,
            number,
        };
        while !self.memory().take_place(connection, number) {
            called.notified().await;
        }
        Place {
            gate: self,
            connection,
        }
    }

    pub(super) fn connection(&self, id: Uuid) -> Result<Option<AiConnection>, StoreError> {
        let all = self.store.ai_connections(self.now())?;
        Ok(all.into_iter().find(|one| one.id == id))
    }

    pub(super) fn now(&self) -> Timestamp {
        self.clock.moment().now
    }

    /// Whoever holds it is the only one to look at a pause, or at which key was refused, and change it.
    fn pausing(&self) -> MutexGuard<'_, ()> {
        self.pauses.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Never held while the ledger works or something waits.
    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Why there was no answer, when it can come at another time without anybody doing something.
fn passing(end: &End) -> Option<Why> {
    match end {
        End::Lost | End::NotSent => Some(Why::Down),
        End::Fault(Fault::Busy, _) => Some(Why::Busy),
        End::Fault(Fault::NoMoney { .. }, _) => Some(Why::NoMoney),
        End::Fault(Fault::TooDear, _) => Some(Why::TooDear),
        End::Said(..) | End::Fault(..) => None,
    }
}

/// Twice as long after each failure, at most a day.
fn doubled(first: SignedDuration, times: u32) -> SignedDuration {
    let times = 2_i32.saturating_pow(times);
    first
        .checked_mul(times)
        .map_or(memory::DAY, |wait| wait.min(memory::DAY))
}

/// The feed that a final question counts for.
fn feed_of(ready: &Ready) -> Option<Uuid> {
    ready.texts.first().map(TextForAi::feed)
}

fn longest_answer(job: &Job, connection: &AiConnection, model: &Model) -> u32 {
    if connection.paid_by == PaidBy::Plan {
        return PLAN_ANSWER;
    }
    let thinks = match model.thinking {
        Thinking::Never | Thinking::Off => connection.provider == Provider::Own,
        Thinking::Low | Thinking::Unknown => true,
    };
    let room = if thinks { THINKING } else { 0 };
    let longest = model.longest_answer.and_then(|most| most.try_into().ok());
    (job.max_answer.min(MAX_ANSWER) + room).min(longest.unwrap_or(u32::MAX))
}

/// The most that a request can use: a token for each byte, and all of it written to the cache, which costs a
/// quarter more at two providers.
fn most_of(format: Format, model: &Model, bytes: usize, max_answer: u32) -> Use {
    let most = Use {
        input: bytes as u64 + ADDED,
        cached: 0,
        written: 0,
        output: max_answer.into(),
        cost: None,
    };
    let cost = model.prices.and_then(|prices| {
        let mut prices = format.highest(&prices);
        let written = prices.input.checked_add(prices.input.div_ceil(4))?;
        prices.input = written.max(prices.written);
        prices.cost(&most)
    });
    Use { cost, ..most }
}

/// Whether the model surely cannot read it. In doubt the provider says so, which costs nothing.
fn is_too_long(ready: &Ready) -> bool {
    let bytes = ready.body.len();
    let tokens = (bytes / BYTES_OF_A_TOKEN) as u64;
    let is_too_long = ready
        .format
        .is_too_long(&ready.model, tokens, ready.most.output);
    bytes > MAX_REQUEST || is_too_long
}

/// Tells a question from all others, by all that its answer depends on, also the limits that only we check. Each part
/// has its length before it, so no two questions give the same text. A new field does not compile until somebody
/// decides whether it belongs here.
fn key_of(job: &Job, model: &str, text: &str) -> Key {
    let Job {
        rules,
        schema,
        max_answer,
        // The text is what is left of the articles, and the others change no answer.
        articles: _,
        max_input: _,
        kind: _,
        start: _,
        payer: _,
        max_paid: _,
        results: _,
    } = job;
    let Rules {
        version,
        text: words,
        topics,
    } = rules;
    let version = version.to_string();
    let topics = topics.join("\n");
    let schema = schema.with_limits().to_string();
    let longest = max_answer.to_string();
    let parts = [text, model, &version, words, &topics, &schema, &longest];
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    Key(hash.finalize().into())
}

fn read(ready: &Ready, answer: Result<KeyAnswer, KeyError>) -> End {
    let prices = ready.model.prices.as_ref();
    let (said, used, received) = match answer {
        Ok(KeyAnswer::Success(body)) => {
            let answer = ready.format.answer(&body, prices);
            let said = match answer.came {
                Came::Complete(text) => Said::Complete(text),
                Came::DoesNotFit => Said::DoesNotFit,
                Came::Cut => Said::Cut,
                Came::Refused => Said::Refused,
                Came::RefusedByPolicy => Said::RefusedByPolicy,
                Came::Unknown => return End::Lost,
            };
            (said, answer.used, body.len())
        }
        Ok(KeyAnswer::Error {
            status,
            body,
            retry_after,
            should_retry,
        }) => {
            let said = match ready.format.error(status, &body, should_retry) {
                Fault::Cut => Said::Cut,
                Fault::Refused => Said::Refused,
                Fault::RefusedByPolicy => Said::RefusedByPolicy,
                Fault::Unknown => return End::Lost,
                fault => return End::Fault(fault, retry_after),
            };
            (said, None, body.len())
        }
        Err(KeyError::NotSent(_) | KeyError::OutsideAddress | KeyError::Moved) => {
            return End::NotSent;
        }
        Err(KeyError::Unknown(_)) => return End::Lost,
    };
    End::Said(said, counted(ready, used, received))
}

/// What counts as used, or `None` for what was reserved. An own server can say too little, so our own count holds
/// against it.
fn counted(ready: &Ready, used: Option<Use>, received: usize) -> Option<Use> {
    let tokens = |bytes: usize| bytes.div_ceil(BYTES_OF_A_TOKEN) as u64;
    let (input, output) = (tokens(ready.body.len()), tokens(received));
    let at_least = |used: Use| Use {
        input: used.input.max(input),
        output: used.output.max(output),
        ..used
    };
    match used {
        Some(used) if ready.connection.provider == Provider::Own => Some(at_least(used)),
        Some(used) => Some(used),
        // Without a cost, the one that was reserved stays.
        None => Some(at_least(Use {
            cost: None,
            ..ready.most
        }))
        .filter(|used| used.input > ready.most.input || used.output > ready.most.output),
    }
}
