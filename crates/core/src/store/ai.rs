//! The ledger of the AI: connections, who does which job, and what was used. In doubt the dearer number counts.

use std::collections::HashSet;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use url::Url;
use uuid::Uuid;

use super::feeds::{allowed_hosts, change_one, is_at_home, shown_title};
use super::home::Day;
use super::{
    Id, Json, Link, Store, StoreError, Time, collect_readable, not_found, or_missing, readable,
};
use crate::ai::Use;
use crate::ai::format::{MAX_MODELS, Model, Thinking};
use crate::ai::prices::Prices;
use crate::extract::metadata::plain;
use crate::fetch::Reach;
use crate::sources::may_be_private;

/// The most tokens or billionths of a dollar that one row or one limit can hold: 10,000 dollars. Few enough that
/// sums fit, and a row with this much fills every limit. The tables have the same number.
pub const MOST: u64 = 10_000_000_000_000;

/// What a day looks like in the tables.
macro_rules! day_pattern {
    () => {
        "'[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'"
    };
}

/// A number of a row, with `MOST` as `?3`. One that cannot be right counts as the most there is, and null stays null.
macro_rules! bounded {
    ($column:literal) => {
        concat!("iif(", $column, " NOT BETWEEN 0 AND ?3, ?3, ", $column, ")")
    };
}

/// The tokens of a request, by the same rule.
macro_rules! tokens {
    () => {
        "iif(input BETWEEN 0 AND ?3 AND output BETWEEN 0 AND ?3, input + output, ?3)"
    };
}

/// The sums of deleted rows that count from `?1` to `?2`. One whose day is damaged counts always.
macro_rules! deleted {
    () => {
        concat!(
            "ai_day WHERE (day BETWEEN ?1 AND ?2 OR day NOT GLOB ",
            day_pattern!(),
            ")"
        )
    };
}

/// An answer counts for at most so many times what was reserved. More cannot have been paid: the highest prices are
/// reserved already, and the dearest step that a provider has for long texts or fast answers is 5 times the usual one.
/// Without this, one absurd number would fill the month.
const MOST_TIMES: u64 = 5;
/// But at least one cent, for a model that is said to cost nothing.
const ONE_CENT: u64 = 10_000_000;
/// Without a price nobody knows what to expect. Then this is the most for a token, 1,000 dollars for a million, which is
/// more than any price that we know, and at least one dollar.
const MOST_FOR_A_TOKEN: u64 = 1_000_000;
const ONE_DOLLAR: u64 = 1_000_000_000;
/// The ChatGPT plan and some own servers take no limit for the answer. So its tokens count up to here, or up to the
/// longest answer of the model, also when that is more than `MOST_TIMES` allows.
const LONGEST_ANSWER: u64 = 200_000;

/// What the ChatGPT plan may use in a day until the user changes it.
const PLAN_TOKENS: u64 = 500_000;

/// The longest name of a model, in characters.
const MAX_NAME: usize = 200;

/// No pause is longer.
const MAX_PAUSE: SignedDuration = SignedDuration::from_hours(24);

/// How long a row names the feed that pays for it.
const FEED_IS_KNOWN: SignedDuration = SignedDuration::from_hours(48);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provider {
    OpenAi,
    Anthropic,
    OpenRouter,
    /// An address of the user.
    Own,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaidBy {
    Key,
    /// The ChatGPT plan.
    Plan,
    Nothing,
}

/// Only a connected one is asked. All others wait for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    Connected,
    Disconnected,
    /// Also when a sign-in has ended.
    KeyRefused,
    /// It is not stored, so the user has to enter it again.
    NoKey,
    /// The system does not give us the key.
    KeyLocked,
    /// The account or the country may not do this.
    NotAllowed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseWhy {
    /// Too many requests, which can also mean that the money there is used up.
    Busy,
    NoMoney,
    /// The provider or the network does not work.
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pause {
    pub until: Timestamp,
    pub why: PauseWhy,
}

/// A connection as it was when something began. Each connecting makes a new one, so late news of an earlier key or
/// account does not fit any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AiSession {
    pub connection: Uuid,
    pub number: i64,
}

/// Whether the articles of a feed may go to an AI outside this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiPermission {
    /// It is public.
    NotNeeded,
    Given,
    /// Also for a feed that is not followed, or cannot be read.
    Missing,
}

/// A connection. Its address can name a server at home: never log it.
#[derive(Clone, PartialEq, Eq)]
pub struct AiConnection {
    pub id: Uuid,
    /// Which connecting it is. See `AiSession`.
    pub number: i64,
    pub provider: Provider,
    pub address: Url,
    pub paid_by: PaidBy,
    pub reach: Reach,
    pub state: ConnectionState,
    /// Only one that is not over.
    pub pause: Option<Pause>,
    /// Pauses since the last success.
    pub failures: u32,
    /// For a day when a plan pays, otherwise for a month.
    pub token_limit: Option<u64>,
    /// When its list of models was read.
    pub models_at: Option<Timestamp>,
}

/// What a feature wants from the AI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobKind {
    /// The test of a connection.
    Test,
    Labels,
}

impl JobKind {
    /// Those that the user chooses a model for.
    pub const OF_FEATURES: [JobKind; 1] = [JobKind::Labels];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelChoice {
    /// The app picks one inside the connection.
    Auto,
    Named(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceState {
    Ready,
    /// Too many answers in a row were worth nothing. Until "Try again".
    Paused,
    /// Until the user chooses another model, or a list has it again.
    ModelGone,
}

/// Who does a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub connection: Uuid,
    pub model: ModelChoice,
    pub automatic: bool,
    pub state: ChoiceState,
}

/// What is stored of a [`Model`] beside its name for the provider. The words must stay readable: a model that cannot be
/// read is left out until the next list comes.
#[derive(Serialize, Deserialize)]
struct About {
    name: String,
    prices: Option<Prices>,
    thinking: Thinking,
    marks_cache: bool,
    longest_input: Option<u64>,
    longest_answer: Option<u64>,
    answer_limit: AnswerLimit,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AnswerLimit {
    MaxTokens,
    MaxCompletionTokens,
}

impl About {
    fn of(model: &Model) -> Self {
        About {
            name: model.name.clone(),
            prices: model.prices,
            thinking: model.thinking,
            marks_cache: model.marks_cache,
            longest_input: model.longest_input,
            longest_answer: model.longest_answer,
            answer_limit: match model.answer_limit {
                "max_completion_tokens" => AnswerLimit::MaxCompletionTokens,
                _ => AnswerLimit::MaxTokens,
            },
        }
    }

    fn model(self, id: String) -> Model {
        Model {
            id,
            name: self.name,
            prices: self.prices,
            thinking: self.thinking,
            marks_cache: self.marks_cache,
            longest_input: self.longest_input,
            longest_answer: self.longest_answer,
            answer_limit: match self.answer_limit {
                AnswerLimit::MaxTokens => "max_tokens",
                AnswerLimit::MaxCompletionTokens => "max_completion_tokens",
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// In billionths of a dollar, for all connections with a key at a known provider together.
    pub month_limit: u64,
    /// Whether automatic work may use the ChatGPT plan.
    pub plan_in_background: bool,
}

/// A limit as the user sets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiLimit {
    /// For a month, in billionths of a dollar: that of `Budget`.
    Dollars(u64),
    /// That of `AiConnection::token_limit`.
    Tokens { connection: Uuid, most: Option<u64> },
}

/// A feed whose articles need the permission of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskedFeed {
    pub id: Uuid,
    /// As the lists show it. It can be a text of the feed.
    pub title: String,
    pub is_allowed: bool,
}

/// Where the key of a connection is. The system locks it to these three.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct KeyPlace {
    pub provider: Provider,
    /// Without a last slash.
    pub address: String,
    pub paid_by: PaidBy,
}

impl KeyPlace {
    pub fn new(provider: Provider, address: &Url, paid_by: PaidBy) -> KeyPlace {
        KeyPlace {
            provider,
            // With and without its last slash it is the same, and must not get two limits.
            address: address.as_str().trim_end_matches('/').to_owned(),
            paid_by,
        }
    }
}

/// The feed that a request is for, and the most requests for it in a day, by this job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Payer {
    pub feed: Uuid,
    pub most: u32,
}

/// The words of an article, with the leave to give them to an AI. Only `Store::text_for_ai` makes one. It has no
/// `Debug`, because it can be private.
pub struct TextForAi {
    pub title: Option<String>,
    pub text: String,
    pub(super) is_private: bool,
    /// The one that the text came from.
    pub(super) feed: Uuid,
}

impl TextForAi {
    /// Whether only the hosts of the addresses in it may stay.
    pub fn is_private(&self) -> bool {
        self.is_private
    }

    /// Where the text came from. It never goes to an AI.
    pub(crate) fn feed(&self) -> Uuid {
        self.feed
    }
}

/// A request that is about to be sent.
#[derive(Clone)]
pub struct Request<'a> {
    pub connection: Uuid,
    pub job: JobKind,
    /// All articles that it has words of. Only the test of a connection has none.
    pub texts: &'a [TextForAi],
    /// The one that is asked, never "Auto".
    pub model: &'a str,
    pub payer: Option<Payer>,
    pub most: Use,
    /// Whether prices of the model are known. Then `most` must have a cost.
    pub has_prices: bool,
    /// The user agreed to this one request, also above the limit.
    pub above_limit: bool,
}

/// A request that may be sent. When it is dropped, or lost with the app, what was reserved counts as used.
#[derive(Debug)]
pub struct Reservation {
    row: i64,
    most: Use,
    longest_answer: u64,
    counts_dollars: bool,
}

impl Reservation {
    /// What an answer says that it used, as far as that can be true.
    fn believable(&self, used: &Use) -> Use {
        let times = |most: u64| most.saturating_mul(MOST_TIMES);
        let input = times(self.most.input);
        let output = times(self.most.output);
        let most_cost = match self.most.cost {
            Some(cost) => times(cost).max(ONE_CENT),
            None => used
                .input
                .min(input)
                .saturating_add(used.output.min(output))
                .saturating_mul(MOST_FOR_A_TOKEN)
                .max(ONE_DOLLAR),
        };
        let cost = used.cost.filter(|_| self.counts_dollars);
        Use {
            input: used.input.min(input),
            cached: used.cached.min(input),
            written: used.written.min(input),
            output: used.output.min(output.max(self.longest_answer)),
            cost: cost.map(|cost| cost.min(most_cost)),
        }
    }
}

#[derive(Debug)]
pub enum Reserved {
    Yes(Reservation),
    No(NoRoom),
}

/// Why a request may not be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRoom {
    /// It waits for the user.
    NotConnected,
    /// The user does not allow this AI to read one of the texts, or does not any more.
    Private,
    /// The user has to set a limit in tokens first.
    NeedsLimit,
    /// It has prices, but nobody can compute what it costs: they are absurd, or it is too long.
    NoCost,
    /// The limit in dollars, until the next month.
    Dollars,
    /// The limit in tokens, until the next day for a plan, otherwise until the next month.
    Tokens,
    /// The share of the feed, until the next day.
    Feed,
}

/// The time, and the day where the user is, which core does not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    pub now: Timestamp,
    pub today: Date,
}

/// What was used, with what is still reserved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sum {
    pub tokens: u64,
    /// In billionths of a dollar, as far as it is known.
    pub cost: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobUse {
    pub connection: Uuid,
    /// `None` for one that cannot be read, and for what a clock that was ahead has made old.
    pub job: Option<JobKind>,
    pub month: Sum,
    pub today: Sum,
}

/// Tells one question to an AI from all others: a hash of the text, the model, the instructions and all else that
/// the answer depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key(pub [u8; 32]);

/// What is known about a question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// The answer, which fits.
    Known(String),
    /// There will be none.
    Final,
    /// How often it was paid, how many of these tries have an unknown end, and when the last one was.
    Open {
        paid: u32,
        unknown: u32,
        last: Option<Timestamp>,
    },
}

/// What came of a request that counts. The question can be asked again only after `DoesNotFit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Fits(String),
    DoesNotFit,
    Cut,
    Refused,
}

/// Where a feature keeps its results. The ledger calls it inside its own transactions, so that money and results
/// always fit together.
pub trait Results: Send + Sync {
    fn find(&self, tx: &Transaction, key: &Key) -> rusqlite::Result<Found>;
    /// Before sending. Until `finish`, it counts as paid and unknown.
    fn begin(&self, tx: &Transaction, key: &Key, now: Timestamp) -> rusqlite::Result<()>;
    /// `None`: nothing was used, so it does not count.
    fn finish(
        &self,
        tx: &Transaction,
        key: &Key,
        outcome: Option<&Outcome>,
    ) -> rusqlite::Result<()>;
    /// There will be no answer, whether anything was paid or not. One that is known stays.
    fn end(&self, tx: &Transaction, key: &Key) -> rusqlite::Result<()>;
}

/// For a job whose answers nobody keeps, such as the test of a connection.
pub struct NotKept;

impl Results for NotKept {
    fn find(&self, _: &Transaction, _: &Key) -> rusqlite::Result<Found> {
        Ok(Found::Open {
            paid: 0,
            unknown: 0,
            last: None,
        })
    }

    fn begin(&self, _: &Transaction, _: &Key, _: Timestamp) -> rusqlite::Result<()> {
        Ok(())
    }

    fn finish(&self, _: &Transaction, _: &Key, _: Option<&Outcome>) -> rusqlite::Result<()> {
        Ok(())
    }

    fn end(&self, _: &Transaction, _: &Key) -> rusqlite::Result<()> {
        Ok(())
    }
}

impl AiConnection {
    pub fn place(&self) -> KeyPlace {
        KeyPlace::new(self.provider, &self.address, self.paid_by)
    }

    pub fn session(&self) -> AiSession {
        AiSession {
            connection: self.id,
            number: self.number,
        }
    }

    /// Whether its cost counts towards the limit in dollars.
    pub(crate) fn counts_dollars(&self) -> bool {
        self.provider != Provider::Own && self.paid_by == PaidBy::Key
    }

    /// Whether nothing may be sent without a limit in tokens.
    fn needs_tokens(&self, cost: Option<u64>) -> bool {
        match (self.provider, self.paid_by) {
            (_, PaidBy::Plan) => true,
            (Provider::Own, _) => self.reach == Reach::Public,
            _ => cost.is_none(),
        }
    }

    /// Whether this model may be asked nothing until the user sets a limit in tokens.
    pub fn lacks_limit(&self, model: &Model) -> bool {
        let has_price = model.prices.as_ref().map(|_| 0);
        self.token_limit.is_none() && self.needs_tokens(has_price)
    }

    /// Whether another limit in tokens lets it use more. Without one, a server at home is free, and every other lacks
    /// something: a model without a price, or all.
    fn raises(&self, limit: Option<u64>) -> bool {
        let is_free = self.provider == Provider::Own && self.reach != Reach::Public;
        match (self.token_limit, limit) {
            (Some(before), Some(limit)) => limit > before,
            (None, None) => false,
            (None, Some(_)) => !is_free,
            // For a model with a price it was the lower one of two.
            (Some(_), None) => is_free || self.counts_dollars(),
        }
    }
}

/// Each of these is one transaction.
impl Store {
    /// Where whoever waits for an AI hears that it is worth to ask again. See `Gate::ended_waits`.
    pub(crate) fn ended_ai_waits(&self) -> watch::Receiver<()> {
        self.ended_ai_waits.subscribe()
    }

    pub(crate) fn end_ai_waits(&self) {
        self.ended_ai_waits.send_replace(());
    }

    /// **The only way for what the user changes about the AI:** a limit, a switch, a choice, a connection. It is one
    /// transaction, and then whoever waits hears of it, so nobody has to think of that. They hear of a stricter limit
    /// too, which only costs them one more look.
    pub(super) fn change_ai<T>(
        &self,
        change: impl FnOnce(&Transaction) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = change(&tx)?;
        tx.commit()?;
        drop(conn);
        self.end_ai_waits();
        Ok(changed)
    }

    /// Notes that a key is about to be stored at this place, so that it is found when the app ends before it is
    /// connected. One that is connected has no key from now on, because the old one can be gone when storing fails.
    pub fn expect_ai_key(
        &self,
        provider: Provider,
        address: &Url,
        paid_by: PaidBy,
        reach: Reach,
    ) -> Result<(), StoreError> {
        let place = checked_place(provider, address, paid_by, reach)?;
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = tx.query_row(
            "INSERT INTO ai_connection (id, provider, address, paid_by, reach, state, has_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1)
             ON CONFLICT (provider, address, paid_by) DO UPDATE SET
                 has_key = 1, state = iif(state = ?6, state, ?7)
             RETURNING id",
            params![
                Id(Uuid::now_v7()),
                provider,
                place.address,
                paid_by,
                reach,
                ConnectionState::Disconnected,
                ConnectionState::NoKey
            ],
            |row| row.get::<_, Id>(0),
        )?;
        // The new key can be of another account, and it may be found again without connecting.
        ask_before_automatic(&tx, id.0)?;
        tx.commit()?;
        Ok(())
    }

    /// Those that are disconnected and whose key may still be stored.
    pub fn left_ai_keys(&self) -> Result<Vec<(Uuid, KeyPlace)>, StoreError> {
        let conn = self.conn();
        let mut left = conn.prepare_cached(
            "SELECT id, provider, address, paid_by FROM ai_connection
             WHERE has_key = 1 AND state = ?1",
        )?;
        let left = left.query_map([ConnectionState::Disconnected], |row| {
            let place = KeyPlace {
                provider: row.get(1)?,
                address: row.get(2)?,
                paid_by: row.get(3)?,
            };
            Ok((row.get::<_, Id>(0)?.0, place))
        })?;
        Ok(collect_readable(left)?.0)
    }

    /// To be called once the key is deleted.
    pub fn forget_ai_key(&self, id: Uuid) -> Result<(), StoreError> {
        change_one(
            &self.conn(),
            "UPDATE ai_connection SET has_key = 0 WHERE id = ?1",
            [Id(id)],
        )
    }

    /// Connects an AI, or connects it again. It keeps its limit and its use then, but nothing works by itself any more
    /// until the user says so again: another account could pay now. `NotAllowed` for an address that
    /// could hold a secret, and for a way of paying that the provider does not have.
    pub fn connect_ai(
        &self,
        provider: Provider,
        address: &Url,
        paid_by: PaidBy,
        reach: Reach,
    ) -> Result<AiSession, StoreError> {
        let place = checked_place(provider, address, paid_by, reach)?;
        let limit = (paid_by == PaidBy::Plan).then_some(PLAN_TOKENS as i64);
        self.change_ai(|tx| {
            let session = tx.query_row(
                "INSERT INTO ai_connection
                     (id, provider, address, paid_by, reach, state, token_limit, has_key)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (provider, address, paid_by) DO UPDATE SET
                     reach = excluded.reach, state = excluded.state, has_key = excluded.has_key,
                     token_limit = ifnull(token_limit, excluded.token_limit), session = session + 1,
                     paused_until = NULL, paused_why = NULL, failures = 0
                 RETURNING id, session",
                params![
                    Id(Uuid::now_v7()),
                    provider,
                    place.address,
                    paid_by,
                    reach,
                    ConnectionState::Connected,
                    limit,
                    paid_by != PaidBy::Nothing
                ],
                |row| {
                    Ok(AiSession {
                        connection: row.get::<_, Id>(0)?.0,
                        number: row.get(1)?,
                    })
                },
            )?;
            ask_before_automatic(tx, session.connection)?;
            Ok(session)
        })
    }

    /// All that there ever were, the oldest first. One that is damaged is left out, so it is never asked.
    pub fn ai_connections(&self, now: Timestamp) -> Result<Vec<AiConnection>, StoreError> {
        let conn = self.conn();
        let mut all = conn.prepare_cached("SELECT * FROM ai_connection ORDER BY id")?;
        let all = all.query_map([], |row| connection(row, now))?;
        Ok(collect_readable(all)?.0)
    }

    /// Only `connect_ai` ends this. The models are forgotten, and nothing works by itself any more.
    pub fn disconnect_ai(&self, id: Uuid) -> Result<(), StoreError> {
        self.change_ai(|tx| {
            change_one(
                tx,
                "UPDATE ai_connection SET state = ?2, models_at = NULL WHERE id = ?1",
                params![Id(id), ConnectionState::Disconnected],
            )?;
            tx.execute("DELETE FROM ai_model WHERE connection_id = ?1", [Id(id)])?;
            Ok(ask_before_automatic(tx, id)?)
        })
    }

    /// News about a connection. Tells whether it still fits: not after disconnecting or connecting again.
    /// `NotAllowed` for `Disconnected`, which is `disconnect_ai`.
    pub fn set_ai_state(
        &self,
        session: AiSession,
        state: ConnectionState,
    ) -> Result<bool, StoreError> {
        if state == ConnectionState::Disconnected {
            return Err(StoreError::NotAllowed);
        }
        let ends_waits = state == ConnectionState::Connected;
        self.if_current(session, ends_waits, |tx| {
            tx.execute(
                "UPDATE ai_connection SET state = ?2 WHERE id = ?1",
                params![Id(session.connection), state],
            )?;
            Ok(true)
        })
    }

    /// Lets a connection wait, for a day at most. `None` ends the wait, and the next one is short again. Tells
    /// whether the news still fits, as `set_ai_state`.
    pub fn set_ai_pause(
        &self,
        session: AiSession,
        pause: Option<Pause>,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        let until = pause.map(|pause| Time(pause.until.min(moved(now, MAX_PAUSE))));
        self.if_current(session, pause.is_none(), |tx| {
            tx.execute(
                "UPDATE ai_connection SET
                     paused_until = ?2, paused_why = ?3, failures = iif(?2 IS NULL, 0, failures + 1)
                 WHERE id = ?1",
                params![Id(session.connection), until, pause.map(|pause| pause.why)],
            )?;
            Ok(true)
        })
    }

    /// The user says "Try again": ends the pause of a connection and that of all its jobs, whatever their kind. Tells
    /// whether the news still fits, as `set_ai_state`.
    pub fn end_ai_pauses(&self, session: AiSession) -> Result<bool, StoreError> {
        let id = Id(session.connection);
        self.if_current(session, true, |tx| {
            tx.execute(
                "UPDATE ai_connection SET paused_until = NULL, paused_why = NULL, failures = 0
                 WHERE id = ?1",
                [id],
            )?;
            tx.execute(
                "UPDATE ai_choice SET state = ?2 WHERE connection_id = ?1 AND state = ?3",
                params![id, ChoiceState::Ready, ChoiceState::Paused],
            )?;
            Ok(true)
        })
    }

    /// Does this in one transaction if the session is still that of its connection. `act` tells whether the rest fits.
    /// `ends_waits` is whether somebody who waits could go on after it, and then they hear of it.
    fn if_current(
        &self,
        session: AiSession,
        ends_waits: bool,
        act: impl FnOnce(&Transaction) -> rusqlite::Result<bool>,
    ) -> Result<bool, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let fits = is_current(&tx, session)? && act(&tx)?;
        tx.commit()?;
        drop(conn);
        if fits && ends_waits {
            self.end_ai_waits();
        }
        Ok(fits)
    }

    /// Sets a limit. One that lets the AI use more needs the word of the user in a native question, `is_agreed`: without
    /// it this changes nothing and gives false. So a limit that is lowered at the same moment is not raised again.
    pub fn set_ai_limit(&self, limit: AiLimit, is_agreed: bool) -> Result<bool, StoreError> {
        self.change_ai(|tx| match limit {
            AiLimit::Dollars(most) => {
                let stored = checked_limit(most)?;
                if most > budget(tx)?.month_limit && !is_agreed {
                    return Ok(false);
                }
                tx.execute(
                    "INSERT INTO ai_budget (only_row, month_limit) VALUES (1, ?1)
                     ON CONFLICT (only_row) DO UPDATE SET month_limit = excluded.month_limit",
                    [stored],
                )?;
                Ok(true)
            }
            AiLimit::Tokens { connection, most } => {
                let stored = most.map(checked_limit).transpose()?;
                let before = stored_connection(tx, connection)?.ok_or(StoreError::NotFound)?;
                if before.raises(most) && !is_agreed {
                    return Ok(false);
                }
                change_one(
                    tx,
                    "UPDATE ai_connection SET token_limit = ?2 WHERE id = ?1",
                    params![Id(connection), stored],
                )?;
                Ok(true)
            }
        })
    }

    /// Replaces the list of models. One that left it stays known while a job has it as its choice, and that job stops
    /// until the list has it again. Tells whether the news still fits, as `set_ai_state`. `NotAllowed` when the list is
    /// too long or has a name that is no plain text, also one that is only shown.
    pub fn set_ai_models(
        &self,
        session: AiSession,
        models: &[Model],
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        let is_good = |one: &Model| is_name(&one.id) && is_name(&one.name);
        if models.len() > MAX_MODELS || !models.iter().all(is_good) {
            return Err(StoreError::NotAllowed);
        }
        let id = Id(session.connection);
        self.if_current(session, true, |tx| {
            tx.execute(
                "UPDATE ai_connection SET models_at = ?2 WHERE id = ?1",
                params![id, Time(now)],
            )?;
            tx.execute(
                "UPDATE ai_model SET position = NULL WHERE connection_id = ?1",
                [id],
            )?;
            let mut insert = tx.prepare_cached(
                // The provider can name one twice. Then the first counts.
                "INSERT INTO ai_model (connection_id, model, position, about) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (connection_id, model) DO UPDATE SET
                     position = excluded.position, about = excluded.about
                 WHERE position IS NULL",
            )?;
            for (position, one) in models.iter().enumerate() {
                insert.execute(params![id, one.id, position as i64, Json(About::of(one))])?;
            }
            forget_unused_models(tx)?;
            // One that was cut can lack any model.
            if models.len() < MAX_MODELS {
                stop_jobs_without_model(tx, id)?;
            }
            Ok(true)
        })
    }

    /// The last list, in the order of the provider.
    pub fn ai_models(&self, id: Uuid) -> Result<Vec<Model>, StoreError> {
        let conn = self.conn();
        let mut models = conn.prepare_cached(
            "SELECT model, about FROM ai_model
             WHERE connection_id = ?1 AND position IS NOT NULL ORDER BY position",
        )?;
        let models = models.query_map([Id(id)], |row| {
            let Json::<About>(about) = row.get(1)?;
            Ok(about.model(row.get(0)?))
        })?;
        Ok(collect_readable(models)?.0)
    }

    /// Whether a model is in the last list.
    pub fn offers_ai_model(&self, id: Uuid, model: &str) -> Result<bool, StoreError> {
        let conn = self.conn();
        let mut offered = conn.prepare_cached(
            "SELECT 1 FROM ai_model WHERE connection_id = ?1 AND model = ?2 AND position IS NOT NULL",
        )?;
        Ok(offered.exists(params![Id(id), model])?)
    }

    /// What was last known of a model, also when it left the list and a job still has it as its choice.
    pub fn ai_model(&self, id: Uuid, model: &str) -> Result<Option<Model>, StoreError> {
        Ok(stored_model(&self.conn(), id, model)?)
    }

    /// `None` when nobody does it yet, or when the choice is damaged.
    pub fn ai_choice(&self, job: JobKind) -> Result<Option<Choice>, StoreError> {
        Ok(stored_choice(&self.conn(), job)?)
    }

    /// Lets this connection and model do a job, if it is still done as `before`, which is what the user saw. Tells
    /// whether it was. Whether the job works by itself stays as it is, and at first it does not. **For a job that does,
    /// ask the user first.** `NotFound` when the connection is another one by now.
    pub fn choose_ai(
        &self,
        job: JobKind,
        before: Option<&Choice>,
        session: AiSession,
        model: &ModelChoice,
    ) -> Result<bool, StoreError> {
        let model = match model {
            ModelChoice::Auto => None,
            ModelChoice::Named(name) if is_name(name) => Some(name),
            ModelChoice::Named(_) => return Err(StoreError::NotAllowed),
        };
        self.change_ai(|tx| {
            if !is_current(tx, session)? {
                return Err(StoreError::NotFound);
            }
            if !is_same_choice(stored_choice(tx, job)?.as_ref(), before) {
                return Ok(false);
            }
            tx.execute(
                "INSERT INTO ai_choice (job, connection_id, model) VALUES (?1, ?2, ?3)
                 ON CONFLICT (job) DO UPDATE SET
                     connection_id = excluded.connection_id, model = excluded.model, state = 'ready'",
                params![job, Id(session.connection), model],
            )?;
            forget_unused_models(tx)?;
            Ok(true)
        })
    }

    /// Lets a job work by itself, if it is still done as `choice`, by this session of its connection: that is what the
    /// user agreed to in a native question. Tells whether it was.
    pub fn start_ai_automatic(
        &self,
        job: JobKind,
        choice: &Choice,
        session: AiSession,
    ) -> Result<bool, StoreError> {
        self.change_ai(|tx| {
            let is_same = choice.connection == session.connection
                && is_current(tx, session)?
                && is_same_choice(stored_choice(tx, job)?.as_ref(), Some(choice));
            if is_same {
                tx.execute("UPDATE ai_choice SET automatic = 1 WHERE job = ?1", [job])?;
            }
            Ok(is_same)
        })
    }

    pub fn stop_ai_automatic(&self, job: JobKind) -> Result<(), StoreError> {
        self.change_ai(|tx| {
            tx.execute("UPDATE ai_choice SET automatic = 0 WHERE job = ?1", [job])?;
            Ok(())
        })
    }

    /// News about who does a job. Tells whether it still fits: not when the user chose another connection or model, or
    /// connected again.
    pub fn set_ai_choice_state(
        &self,
        job: JobKind,
        session: AiSession,
        model: &ModelChoice,
        state: ChoiceState,
    ) -> Result<bool, StoreError> {
        let model = match model {
            ModelChoice::Auto => None,
            ModelChoice::Named(name) => Some(name),
        };
        self.if_current(session, state == ChoiceState::Ready, |tx| {
            let changed = tx.execute(
                "UPDATE ai_choice SET state = ?4
                 WHERE job = ?1 AND connection_id = ?2 AND model IS ?3",
                params![job, Id(session.connection), model, state],
            )?;
            Ok(changed > 0)
        })
    }

    /// A damaged one allows nothing.
    pub fn ai_budget(&self) -> Result<Budget, StoreError> {
        Ok(budget(&self.conn())?)
    }

    /// **Ask the user before it is allowed.**
    pub fn set_ai_plan_in_background(&self, allowed: bool) -> Result<(), StoreError> {
        self.change_ai(|tx| {
            tx.execute(
                "INSERT INTO ai_budget (only_row, month_limit, plan_in_background) VALUES (1, 0, ?1)
                 ON CONFLICT (only_row) DO UPDATE SET
                     plan_in_background = excluded.plan_in_background",
                [allowed],
            )?;
            Ok(())
        })
    }

    /// Whether the articles of a feed may go to an AI outside this computer. A feed that is private, at home, or only
    /// could be private needs the permission of the user, also when its mark says that it is not private: that mark
    /// is about what the app shows and exports.
    pub fn ai_permission(&self, feed: Uuid) -> Result<AiPermission, StoreError> {
        Ok(permission(&self.conn(), feed)?)
    }

    /// The followed feeds that need the permission, in the order in which they were added.
    pub fn ai_asked_feeds(&self) -> Result<Vec<AskedFeed>, StoreError> {
        let conn = self.conn();
        let hosts = allowed_hosts(&conn)?;
        let mut feeds = conn.prepare_cached(
            "SELECT feed.id, url, title, name, private, ai_allowed = 1 AS allowed
             FROM feed JOIN subscription ON feed_id = feed.id
             WHERE deleted_at IS NULL ORDER BY feed.id",
        )?;
        let feeds = feeds.query_map([], |row| {
            let feed = AskedFeed {
                id: row.get::<_, Id>("id")?.0,
                title: shown_title(row)?,
                is_allowed: row.get("allowed")?,
            };
            Ok(needs_permission(row, &hosts)?.then_some(feed))
        })?;
        let (feeds, _) = collect_readable(feeds)?;
        Ok(feeds.into_iter().flatten().collect())
    }

    /// **Ask the user before it is allowed.** `NotAllowed` for a feed that does not need it: it could become private
    /// later, and would then be allowed without anybody noticing.
    pub fn set_ai_allowed(&self, feed: Uuid, allowed: bool) -> Result<(), StoreError> {
        self.change_ai(|tx| {
            if allowed {
                let hosts = allowed_hosts(tx)?;
                let needs_it = tx
                    .query_row(ASKED_FEED, [Id(feed)], |row| needs_permission(row, &hosts))
                    .optional()?;
                if !needs_it.ok_or(StoreError::NotFound)? {
                    return Err(StoreError::NotAllowed);
                }
            }
            change_one(
                tx,
                "UPDATE subscription SET ai_allowed = ?2 WHERE feed_id = ?1 AND deleted_at IS NULL",
                params![Id(feed), allowed],
            )
        })
    }

    /// What is known about a question, before anything is reserved for it.
    pub fn find_ai_result(&self, results: &dyn Results, key: &Key) -> Result<Found, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        Ok(results.find(&tx, key)?)
    }

    /// There will be no answer to a question: it was never sent, such as one that is too long for the model, or it
    /// turned out later.
    pub fn end_ai_question(&self, results: &dyn Results, key: &Key) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        results.end(&tx, key)?;
        tx.commit()?;
        Ok(())
    }

    /// Counts the most that a request can use, before it is sent, and tells `results` that it begins. When there is
    /// no room, nothing of that happens. The permission for its texts is asked once more. `NotAllowed` for a job
    /// about articles without a text.
    pub fn reserve_ai(
        &self,
        request: &Request,
        results: &dyn Results,
        key: &Key,
        at: Moment,
    ) -> Result<Reserved, StoreError> {
        let lacks_text = request.job != JobKind::Test && request.texts.is_empty();
        if !is_name(request.model) || lacks_text {
            return Err(StoreError::NotAllowed);
        }
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        forget_feeds(&tx, at.now)?;
        correct_days(&tx, at)?;
        let reserved = match room(&tx, request, at)? {
            Err(why) => Reserved::No(why),
            Ok(connection) => {
                let counts_dollars = connection.counts_dollars();
                let most = request.most;
                tx.prepare_cached(
                    "INSERT INTO ai_usage (day, time, own_day, connection_id, job, model, feed_id,
                         input, cached, written, output, cost)
                     VALUES (?1, ?2, ?1, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )?
                .execute(params![
                    Day(at.today),
                    Time(at.now),
                    Id(request.connection),
                    request.job,
                    request.model,
                    request.payer.map(|payer| Id(payer.feed)),
                    amount(most.input),
                    amount(most.cached),
                    amount(most.written),
                    amount(most.output),
                    most.cost.filter(|_| counts_dollars).map(amount),
                ])
                .map_err(not_found)?;
                let row = tx.last_insert_rowid();
                results.begin(&tx, key, at.now)?;
                let model = stored_model(&tx, request.connection, request.model)?;
                let longest_answer = model.and_then(|model| model.longest_answer);
                Reserved::Yes(Reservation {
                    row,
                    most,
                    longest_answer: longest_answer.unwrap_or(0).max(LONGEST_ANSWER),
                    counts_dollars,
                })
            }
        };
        // Also when there is no room: a row that was moved to today would be moved again tomorrow, and never age.
        tx.commit()?;
        Ok(reserved)
    }

    /// An answer came. What it used takes the place of what was reserved, which stays as far as the provider does not
    /// tell. It counts for the day on which it was sent, and only as far as it can be true.
    pub fn settle_ai(
        &self,
        reservation: Reservation,
        used: Option<&Use>,
        results: &dyn Results,
        key: &Key,
        outcome: &Outcome,
        at: Moment,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(used) = used {
            let used = reservation.believable(used);
            tx.prepare_cached(
                "UPDATE ai_usage SET
                     input = ?2, cached = ?3, written = ?4, output = ?5, cost = ifnull(?6, cost)
                 WHERE id = ?1",
            )?
            .execute(params![
                reservation.row,
                amount(used.input),
                amount(used.cached),
                amount(used.written),
                amount(used.output),
                used.cost.map(amount),
            ])?;
        }
        results.finish(&tx, key, Some(outcome))?;
        // First, or use from now that was moved to a day long ago would go too.
        correct_days(&tx, at)?;
        forget_old(&tx, at.today)?;
        tx.commit()?;
        Ok(())
    }

    /// The request surely used nothing, so it does not count. When nobody knows that, the reservation is dropped
    /// instead. `is_final` when there will be no answer, because the provider refuses this question.
    pub fn give_back_ai(
        &self,
        reservation: Reservation,
        results: &dyn Results,
        key: &Key,
        is_final: bool,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.prepare_cached("DELETE FROM ai_usage WHERE id = ?1")?
            .execute([reservation.row])?;
        results.finish(&tx, key, None)?;
        if is_final {
            results.end(&tx, key)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The use of this month and of today, for each connection and job that has any.
    pub fn ai_use(&self, at: Moment) -> Result<Vec<JobUse>, StoreError> {
        let today = at.today;
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        correct_days(&tx, at)?;
        let found = {
            // Each day alone, in the order of the index, so that hardly anything is sorted.
            let mut found = tx.prepare_cached(concat!(
                "SELECT connection_id, job, sum(tokens), sum(cost),
                     sum(iif(day = ?4, tokens, 0)), sum(iif(day = ?4, cost, 0))
                 FROM (
                     SELECT connection_id, job, day,
                         sum(",
                tokens!(),
                ") AS tokens, ifnull(sum(",
                bounded!("cost"),
                "), 0) AS cost
                     FROM ai_usage WHERE day BETWEEN ?1 AND ?2
                     GROUP BY day, connection_id, job
                     UNION ALL
                     SELECT connection_id, NULL, day, ",
                bounded!("tokens"),
                ", ",
                bounded!("cost"),
                " FROM ",
                deleted!(),
                ")
                 GROUP BY connection_id, job",
            ))?;
            let (first, last) = month_of(today);
            let found = found.query_map(params![first, last, MOST as i64, Day(today)], |row| {
                Ok(JobUse {
                    connection: row.get::<_, Id>(0)?.0,
                    job: or_missing(row, 1)?,
                    month: Sum {
                        tokens: sum(row, 2)?,
                        cost: sum(row, 3)?,
                    },
                    today: Sum {
                        tokens: sum(row, 4)?,
                        cost: sum(row, 5)?,
                    },
                })
            })?;
            collect_readable(found)?.0
        };
        tx.commit()?;
        Ok(found)
    }
}

/// The place of a key, if it could be connected there. See `Store::connect_ai`.
fn checked_place(
    provider: Provider,
    address: &Url,
    paid_by: PaidBy,
    reach: Reach,
) -> Result<KeyPlace, StoreError> {
    let has_secret = !address.username().is_empty()
        || address.password().is_some()
        || address.query().is_some()
        || address.fragment().is_some();
    let fits = match (provider, paid_by) {
        (Provider::Own, PaidBy::Key | PaidBy::Nothing) => true,
        (Provider::OpenAi, PaidBy::Plan) | (_, PaidBy::Key) => reach == Reach::Public,
        _ => false,
    };
    (fits && !has_secret)
        .then(|| KeyPlace::new(provider, address, paid_by))
        .ok_or(StoreError::NotAllowed)
}

/// Without its pause. `None` also for one that is damaged.
fn stored_connection(tx: &Transaction, id: Uuid) -> rusqlite::Result<Option<AiConnection>> {
    let found = tx
        .prepare_cached("SELECT * FROM ai_connection WHERE id = ?1")?
        .query_row([Id(id)], |row| connection(row, Timestamp::MIN))
        .optional();
    Ok(readable(found)?.flatten())
}

/// Whether nobody disconnected it or connected it again.
fn is_current(tx: &Transaction, session: AiSession) -> rusqlite::Result<bool> {
    Ok(
        stored_connection(tx, session.connection)?.is_some_and(|now| {
            now.number == session.number && now.state != ConnectionState::Disconnected
        }),
    )
}

fn stored_choice(conn: &Connection, job: JobKind) -> rusqlite::Result<Option<Choice>> {
    let choice = conn
        .prepare_cached(
            "SELECT connection_id, model, automatic = 1, state FROM ai_choice WHERE job = ?1",
        )?
        .query_row([job], |row| {
            Ok(Choice {
                connection: row.get::<_, Id>(0)?.0,
                // One that is damaged must not become "Auto".
                model: match row.get(1)? {
                    None => ModelChoice::Auto,
                    Some(name) => ModelChoice::Named(name),
                },
                automatic: row.get(2)?,
                state: row.get(3)?,
            })
        })
        .optional();
    Ok(readable(choice)?.flatten())
}

/// Whether a job is still done as the user saw it. Its state can have changed: that is no choice.
fn is_same_choice(now: Option<&Choice>, before: Option<&Choice>) -> bool {
    let of = |choice: Option<&Choice>| {
        choice.map(|one| (one.connection, one.model.clone(), one.automatic))
    };
    of(now) == of(before)
}

/// A job whose model is not in the new list stops, and goes on when it is there again.
fn stop_jobs_without_model(tx: &Transaction, connection: Id) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE ai_choice SET state = iif(
             EXISTS (SELECT 1 FROM ai_model
                 WHERE ai_model.connection_id = ai_choice.connection_id
                     AND ai_model.model = ai_choice.model AND position IS NOT NULL),
             iif(state = ?2, ?3, state), ?2)
         WHERE connection_id = ?1 AND model IS NOT NULL",
        params![connection, ChoiceState::ModelGone, ChoiceState::Ready],
    )?;
    Ok(())
}

/// The connection that may be asked, or why not. The days are correct already.
fn room(
    tx: &Transaction,
    request: &Request,
    at: Moment,
) -> rusqlite::Result<Result<AiConnection, NoRoom>> {
    let today = at.today;
    let connection = tx
        .prepare_cached("SELECT * FROM ai_connection WHERE id = ?1")?
        .query_row([Id(request.connection)], |row| connection(row, at.now))
        .optional();
    let connection = readable(connection)?.flatten();
    let Some(connection) = connection.filter(|one| one.state == ConnectionState::Connected) else {
        return Ok(Err(NoRoom::NotConnected));
    };
    // One that was public when it was read still has whole addresses in it.
    for text in request.texts {
        if !may_read(tx, text.feed, connection.reach)?.is_some_and(|now| now <= text.is_private) {
            return Ok(Err(NoRoom::Private));
        }
    }
    let most = request.most;
    if connection.counts_dollars() && request.has_prices && most.cost.is_none() {
        return Ok(Err(NoRoom::NoCost));
    }
    if connection.token_limit.is_none() && connection.needs_tokens(most.cost) {
        return Ok(Err(NoRoom::NeedsLimit));
    }
    if let Some(payer) = request.payer {
        let sent: u32 = tx
            .prepare_cached(
                "SELECT count(*) FROM ai_usage WHERE feed_id = ?1 AND job = ?2 AND day = ?3",
            )?
            .query_row(params![Id(payer.feed), request.job, Day(today)], |row| {
                row.get(0)
            })?;
        if sent >= payer.most {
            return Ok(Err(NoRoom::Feed));
        }
    }
    if request.above_limit {
        return Ok(Ok(connection));
    }
    let (first, last) = month_of(today);
    if connection.counts_dollars()
        && let Some(most) = most.cost
    {
        let used = tx
            .prepare_cached(concat!(
                "SELECT ifnull(sum(",
                bounded!("cost"),
                "), 0) + (SELECT ifnull(sum(",
                bounded!("cost"),
                "), 0) FROM ",
                deleted!(),
                ") FROM ai_usage WHERE day BETWEEN ?1 AND ?2",
            ))?
            .query_row(params![first, last, MOST as i64], |row| sum(row, 0))?;
        if used.saturating_add(most) > budget(tx)?.month_limit {
            return Ok(Err(NoRoom::Dollars));
        }
    }
    if let Some(limit) = connection.token_limit {
        let (first, last) = match connection.paid_by {
            PaidBy::Plan => (Day(today), Day(today)),
            PaidBy::Key | PaidBy::Nothing => (first, last),
        };
        let used = tx
            .prepare_cached(concat!(
                "SELECT ifnull(sum(",
                tokens!(),
                "), 0) + (SELECT ifnull(sum(",
                bounded!("tokens"),
                "), 0) FROM ",
                deleted!(),
                " AND connection_id = ?4)
                 FROM ai_usage WHERE day BETWEEN ?1 AND ?2 AND connection_id = ?4",
            ))?
            .query_row(
                params![first, last, MOST as i64, Id(connection.id)],
                |row| sum(row, 0),
            )?;
        let most = most.input.saturating_add(most.output);
        if used.saturating_add(most) > limit {
            return Ok(Err(NoRoom::Tokens));
        }
    }
    Ok(Ok(connection))
}

/// Puts each row into the day where it counts now. Its own day is right as soon as it has come: so use from while the
/// clock was right counts as before, also after the clock was behind. A row from later than today, because the clock
/// was ahead then or is behind now, counts today, and ages from there. But in the month of its own day it always counts,
/// also before that day: otherwise a clock with two different mistakes would free that month.
fn correct_days(tx: &Transaction, at: Moment) -> rusqlite::Result<()> {
    let (first, last) = month_of(at.today);
    tx.prepare_cached(concat!(
        "UPDATE ai_usage SET day = min(own_day, ?2)
         WHERE day <> own_day AND day <> min(own_day, ?2)
             AND (time <= ?1 OR own_day <= ?2 OR (day < ?3 AND own_day <= ?4))
             AND own_day GLOB ",
        day_pattern!(),
    ))?
    .execute(params![Time(at.now), Day(at.today), first, last])?;
    // One that is no day at all also counts today.
    tx.prepare_cached(concat!(
        "UPDATE ai_usage SET day = ?1
         WHERE day > ?1
             OR (day < ?2 AND day NOT GLOB ",
        day_pattern!(),
        ")",
    ))?
    .execute(params![Day(at.today), Day(oldest_kept(at.today))])?;
    Ok(())
}

/// The first and the last day. A sum of deleted rows can be of a later day than today, when the clock was right and is
/// behind now. It is of this month, so it counts.
fn month_of(today: Date) -> (Day, Day) {
    (Day(today.first_of_month()), Day(today.last_of_month()))
}

/// The first day of the month before.
fn oldest_kept(today: Date) -> Date {
    today.first_of_month().saturating_sub(1.month())
}

/// Deletes the use of months ago. It comes after an answer, so not at the start of the app. The clock can be ahead, and
/// then those days count again when it is right: so their sum stays, for the day on which each was sent, wherever a
/// wrong clock had moved it.
fn forget_old(tx: &Transaction, today: Date) -> rusqlite::Result<()> {
    let last = oldest_kept(today).yesterday().unwrap_or(Date::ZERO);
    let (first, last) = (Day(Date::ZERO), Day(last));
    tx.prepare_cached(concat!(
        "INSERT INTO ai_day (day, connection_id, tokens, cost)
         SELECT iif(own_day GLOB ",
        day_pattern!(),
        ", own_day, day) AS sent, connection_id, min(?3, sum(",
        tokens!(),
        ")), min(?3, ifnull(sum(",
        bounded!("cost"),
        "), 0))
         FROM ai_usage WHERE day BETWEEN ?1 AND ?2 GROUP BY sent, connection_id
         ON CONFLICT (day, connection_id) DO UPDATE SET
             tokens = min(?3, iif(tokens < 0, ?3, tokens + excluded.tokens)),
             cost = min(?3, iif(cost < 0, ?3, cost + excluded.cost))",
    ))?
    .execute(params![first, last, MOST as i64])?;
    tx.prepare_cached("DELETE FROM ai_usage WHERE day BETWEEN ?1 AND ?2")?
        .execute([first, last])?;
    Ok(())
}

/// Forgets which feeds paid for requests of more than two days ago, or of a time that a wrong clock gave.
pub(super) fn forget_feeds(conn: &Connection, now: Timestamp) -> rusqlite::Result<()> {
    // Two updates, because SQLite would not use the index by time for both sides at once.
    conn.prepare_cached(
        "UPDATE ai_usage SET feed_id = NULL WHERE feed_id IS NOT NULL AND time < ?1",
    )?
    .execute([Time(moved(now, -FEED_IS_KNOWN))])?;
    conn.prepare_cached(
        "UPDATE ai_usage SET feed_id = NULL WHERE feed_id IS NOT NULL AND time > ?1",
    )?
    .execute([Time(moved(now, FEED_IS_KNOWN))])?;
    Ok(())
}

/// Two addresses were one feed, so it has one share.
pub(super) fn move_share(tx: &Transaction, feed: Uuid, other: Uuid) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE ai_usage SET feed_id = ?2 WHERE feed_id = ?1",
        params![Id(feed), Id(other)],
    )?;
    Ok(())
}

/// Automatic work, and that of the ChatGPT plan, was allowed for the account that was connected then.
fn ask_before_automatic(tx: &Transaction, connection: Uuid) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE ai_choice SET automatic = 0 WHERE connection_id = ?1",
        [Id(connection)],
    )?;
    tx.execute(
        "UPDATE ai_budget SET plan_in_background = 0
         WHERE EXISTS (SELECT 1 FROM ai_connection WHERE id = ?1 AND paid_by = ?2)",
        params![Id(connection), PaidBy::Plan],
    )?;
    Ok(())
}

/// For `needs_permission`, and whether it was given.
const ASKED_FEED: &str = "SELECT url, private, ai_allowed = 1 AS allowed
    FROM feed JOIN subscription ON feed_id = feed.id WHERE feed.id = ?1 AND deleted_at IS NULL";

/// See `Store::ai_permission`.
fn permission(conn: &Connection, feed: Uuid) -> rusqlite::Result<AiPermission> {
    let hosts = allowed_hosts(conn)?;
    let permission = conn
        .prepare_cached(ASKED_FEED)?
        .query_row([Id(feed)], |row| {
            Ok(
                match (row.get("allowed")?, needs_permission(row, &hosts)?) {
                    (_, false) => AiPermission::NotNeeded,
                    (true, true) => AiPermission::Given,
                    (false, true) => AiPermission::Missing,
                },
            )
        })
        .optional();
    let permission = readable(permission)?.flatten();
    Ok(permission.unwrap_or(AiPermission::Missing))
}

/// Whether an AI there needs no permission.
fn reads_all(reach: Reach) -> bool {
    reach == Reach::ThisComputer
}

impl AskedFeed {
    /// Whether an AI there may read it.
    pub fn goes_to(&self, reach: Reach) -> bool {
        self.is_allowed || reads_all(reach)
    }
}

/// Whether what an AI gets from a feed is private. `None` when it may not get it at all.
pub(super) fn may_read(
    conn: &Connection,
    feed: Uuid,
    reach: Reach,
) -> rusqlite::Result<Option<bool>> {
    Ok(match permission(conn, feed)? {
        AiPermission::NotNeeded => Some(false),
        AiPermission::Missing if !reads_all(reach) => None,
        AiPermission::Given | AiPermission::Missing => Some(true),
    })
}

/// In doubt it does. The mark of the user can only add to that, because "not private" is not about an AI.
fn needs_permission(row: &Row, hosts: &HashSet<String>) -> rusqlite::Result<bool> {
    let Link(url) = row.get("url")?;
    let is_marked = or_missing(row, "private")?.unwrap_or(false);
    Ok(is_marked || is_at_home(&url, hosts) || may_be_private(&url))
}

/// `None` also for one that is damaged.
fn stored_model(conn: &Connection, id: Uuid, model: &str) -> rusqlite::Result<Option<Model>> {
    let about = conn
        .prepare_cached("SELECT about FROM ai_model WHERE connection_id = ?1 AND model = ?2")?
        .query_row(params![Id(id), model], |row| row.get(0))
        .optional();
    let about = readable(about)?.flatten();
    Ok(about.map(|Json::<About>(about)| about.model(model.into())))
}

/// Those that left their list and are nobody's choice any more.
fn forget_unused_models(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM ai_model WHERE position IS NULL AND NOT EXISTS (
             SELECT 1 FROM ai_choice
             WHERE ai_choice.connection_id = ai_model.connection_id
                 AND ai_choice.model = ai_model.model
         )",
        [],
    )?;
    Ok(())
}

/// What cannot be read is left out where that is the safe side: such an AI is outside, and waits for the user.
fn connection(row: &Row, now: Timestamp) -> rusqlite::Result<AiConnection> {
    let until = or_missing(row, "paused_until")?.map(|Time(until)| until);
    let why = or_missing(row, "paused_why")?.unwrap_or(PauseWhy::Down);
    let limit: Option<i64> = row.get("token_limit")?;
    Ok(AiConnection {
        id: row.get::<_, Id>("id")?.0,
        number: row.get("session")?,
        provider: row.get("provider")?,
        address: row.get::<_, Link>("address")?.0,
        paid_by: row.get("paid_by")?,
        reach: or_missing(row, "reach")?.unwrap_or(Reach::Public),
        state: or_missing(row, "state")?.unwrap_or(ConnectionState::Disconnected),
        pause: until
            .filter(|until| now < *until && *until <= moved(now, MAX_PAUSE))
            .map(|until| Pause { until, why }),
        failures: or_missing(row, "failures")?.unwrap_or(0),
        token_limit: limit.map(limit_or_nothing),
        models_at: or_missing(row, "models_at")?.map(|Time(at)| at),
    })
}

fn budget(conn: &Connection) -> rusqlite::Result<Budget> {
    let budget = conn
        .prepare_cached("SELECT month_limit, plan_in_background = 1 FROM ai_budget")?
        .query_row([], |row| {
            Ok(Budget {
                month_limit: limit_or_nothing(row.get(0)?),
                plan_in_background: row.get(1)?,
            })
        })
        .optional();
    Ok(readable(budget)?.flatten().unwrap_or(Budget {
        month_limit: 0,
        plan_in_background: false,
    }))
}

/// A stored limit that no user can have set allows nothing.
fn limit_or_nothing(limit: i64) -> u64 {
    let limit = u64::try_from(limit).unwrap_or(0);
    if limit <= MOST { limit } else { 0 }
}

fn checked_limit(limit: u64) -> Result<i64, StoreError> {
    (limit <= MOST)
        .then_some(limit as i64)
        .ok_or(StoreError::NotAllowed)
}

/// A sum of amounts, none of which is negative.
fn sum(row: &Row, column: usize) -> rusqlite::Result<u64> {
    Ok(row.get::<_, i64>(column)?.unsigned_abs())
}

/// As it is stored.
fn amount(amount: u64) -> i64 {
    amount.min(MOST) as i64
}

fn is_name(model: &str) -> bool {
    plain(model, MAX_NAME).as_deref() == Some(model)
}

fn moved(time: Timestamp, by: SignedDuration) -> Timestamp {
    // It fails only for a span with units above hours.
    time.saturating_add(by).unwrap_or(time)
}

/// Stores each value as a word.
macro_rules! stored_as_words {
    ($($kind:ident { $($value:ident = $word:literal),+ $(,)? })+) => {$(
        impl $kind {
            /// As it is stored, so it never changes.
            pub(crate) fn word(self) -> &'static str {
                match self { $($kind::$value => $word),+ }
            }
        }

        impl ToSql for $kind {
            fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
                self.word().to_sql(to)
            }
        }

        impl FromSql for $kind {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                match value.as_str()? {
                    $($word => Ok($kind::$value),)+
                    _ => Err(FromSqlError::InvalidType),
                }
            }
        }
    )+};
}

stored_as_words! {
    Provider { OpenAi = "openai", Anthropic = "anthropic", OpenRouter = "openrouter", Own = "own" }
    PaidBy { Key = "key", Plan = "plan", Nothing = "nothing" }
    Reach { Public = "public", Home = "home", ThisComputer = "this_computer" }
    ConnectionState {
        Connected = "connected", Disconnected = "disconnected", KeyRefused = "key_refused",
        NoKey = "no_key", KeyLocked = "key_locked", NotAllowed = "not_allowed",
    }
    PauseWhy { Busy = "busy", NoMoney = "no_money", Down = "down" }
    JobKind { Test = "test", Labels = "labels" }
    ChoiceState { Ready = "ready", Paused = "paused", ModelGone = "model_gone" }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    use super::super::TestStore;
    use super::*;

    /// How many steps of SQLite are counted at once.
    const STEPS: u64 = 100;

    /// The limits are about a tenth above what it took when they were set. See the same test of `home`.
    #[test]
    fn a_limit_is_read_quickly_with_100_000_rows() {
        static TAKEN: AtomicU64 = AtomicU64::new(0);
        let store = TestStore::new();
        let address = "https://api.openai.com/v1".parse().unwrap();
        let ai = store
            .connect_ai(Provider::OpenAi, &address, PaidBy::Key, Reach::Public)
            .unwrap()
            .connection;
        let feed = store
            .add_feed(&"https://a.example/".parse().unwrap(), "A", None)
            .unwrap();
        let fill = |month: &str| {
            store
                .conn()
                .execute(
                    "WITH RECURSIVE n (n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM n WHERE n < 49999)
                     INSERT INTO ai_usage (day, time, own_day, connection_id, job, model,
                         input, cached, written, output, cost, feed_id)
                     SELECT printf('%s-%02d', ?2, 1 + n % 28),
                         printf('%s-%02dT00:00:00.000000000Z', ?2, 1 + n % 28),
                         printf('%s-%02d', ?2, 1 + n % 28), ?1, 'labels', 'a-model',
                         4000, 3000, 0, 100, 10000, iif(?2 = '2026-12' AND n % 28 = 27, ?3, NULL)
                     FROM n",
                    params![Id(ai), month, Id(feed)],
                )
                .unwrap();
        };
        fill("2026-11");
        fill("2026-12");
        // Five years of sums.
        let days = "WITH RECURSIVE n (n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM n WHERE n < 1824)
            INSERT INTO ai_day (day, connection_id, tokens, cost)
            SELECT date('2020-01-01', n || ' days'), ?1, 1, 1 FROM n";
        store.conn().execute(days, [Id(ai)]).unwrap();
        store
            .conn()
            .progress_handler(
                STEPS as i32,
                Some(|| {
                    TAKEN.fetch_add(STEPS, Ordering::Relaxed);
                    false
                }),
            )
            .unwrap();
        let measure = |what: &str, limit: u64, act: &mut dyn FnMut()| {
            let before = TAKEN.load(Ordering::Relaxed);
            let start = Instant::now();
            act();
            let took = start.elapsed();
            let taken = TAKEN.load(Ordering::Relaxed) - before;
            println!("{what}: {taken} steps, {took:?}");
            assert!(taken <= limit, "{what}: {taken} steps");
        };
        let at = Moment {
            now: "2026-12-29T12:00:00Z".parse().unwrap(),
            today: "2026-12-29".parse().unwrap(),
        };
        let texts = [TextForAi {
            title: None,
            text: String::new(),
            is_private: false,
            feed,
        }];
        let request = Request {
            connection: ai,
            job: JobKind::Labels,
            texts: &texts,
            model: "a-model",
            payer: Some(Payer { feed, most: 9 }),
            most: Use {
                input: 1,
                cost: Some(1),
                cached: 0,
                written: 0,
                output: 0,
            },
            has_prices: true,
            above_limit: false,
        };
        let key = Key([0; 32]);
        let mut sent = None;
        measure("reserve", 390_000, &mut || match store
            .reserve_ai(&request, &NotKept, &key, at)
            .unwrap()
        {
            Reserved::Yes(one) => sent = Some(one),
            Reserved::No(why) => panic!("{why:?}"),
        });
        measure("settle", 1_000, &mut || {
            let one = sent.take().unwrap();
            store
                .settle_ai(one, None, &NotKept, &key, &Outcome::Cut, at)
                .unwrap();
        });
        let limit = AiLimit::Tokens {
            connection: ai,
            most: Some(MOST),
        };
        assert!(store.set_ai_limit(limit, true).unwrap());
        measure("reserve with two limits", 1_250_000, &mut || {
            let result = store.reserve_ai(&request, &NotKept, &key, at);
            assert!(matches!(result.unwrap(), Reserved::Yes(_)));
        });
        measure("use", 1_400_000, &mut || {
            assert_eq!(store.ai_use(at).unwrap()[0].month.cost, 500_000_002);
        });
    }
}
