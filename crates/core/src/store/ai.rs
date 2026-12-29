//! The ledger of the AI: connections, who does which job, and what was used. In doubt the dearer number counts.

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use super::feeds::{allowed_hosts, change_one, is_at_home, is_private};
use super::home::Day;
use super::{
    Id, Json, Link, Store, StoreError, Time, collect_readable, not_found, or_missing, readable,
};
use crate::ai::Use;
use crate::ai::format::{Model, Thinking};
use crate::ai::prices::Prices;
use crate::extract::metadata::plain;
use crate::fetch::Reach;

/// The most tokens or billionths of a dollar that one row or one limit can hold: 10,000 dollars. Few enough that
/// sums fit, and a row with this much fills every limit. The tables have the same number.
pub const MOST: u64 = 10_000_000_000_000;

/// The tokens and the cost of a row, with `MOST` as `?3`. A number that cannot be right counts as the most there is,
/// and a cost that is null stays so.
macro_rules! tokens {
    () => {
        "iif(input BETWEEN 0 AND ?3 AND output BETWEEN 0 AND ?3, input + output, ?3)"
    };
}
macro_rules! cost {
    () => {
        "iif(cost NOT BETWEEN 0 AND ?3, ?3, cost)"
    };
}

/// What the ChatGPT plan may use in a day until the user changes it.
const PLAN_TOKENS: u64 = 500_000;

/// The most models of one connection, and the longest name of one, in characters.
const MAX_MODELS: usize = 1_000;
const MAX_NAME: usize = 200;

/// No pause is longer.
const MAX_PAUSE: SignedDuration = SignedDuration::from_hours(24);

/// How long a row names the feed that pays for it.
const FEED_IS_KNOWN: SignedDuration = SignedDuration::from_hours(48);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    OpenAi,
    Anthropic,
    OpenRouter,
    /// An address of the user.
    Own,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// A connection. Its address can name a server at home: never log it.
#[derive(Clone, PartialEq, Eq)]
pub struct AiConnection {
    pub id: Uuid,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    /// The test of a connection.
    Test,
    Labels,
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
    /// Until the user chooses another model.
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

/// The feed that a request is for, and the most requests for it in a day, by this job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Payer {
    pub feed: Uuid,
    pub most: u32,
}

/// A request that is about to be sent.
#[derive(Clone, Debug)]
pub struct Request<'a> {
    pub connection: Uuid,
    pub job: JobKind,
    /// The one that is asked, never "Auto".
    pub model: &'a str,
    pub payer: Option<Payer>,
    pub most: Use,
    /// The user agreed to this one request, also above the limit.
    pub above_limit: bool,
}

/// A request that may be sent. When it is dropped, or lost with the app, what was reserved counts as used.
#[derive(Debug)]
pub struct Reservation {
    row: i64,
    counts_dollars: bool,
    is_public: bool,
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
    /// The user has to set a limit in tokens first.
    NeedsLimit,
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
    /// `None` for one that cannot be read.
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

/// What came of a request that counts.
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
}

impl AiConnection {
    /// Whether its cost counts towards the limit in dollars.
    fn counts_dollars(&self) -> bool {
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
}

/// Each of these is one transaction.
impl Store {
    /// Connects an AI, or connects it again. It keeps its limit and its use then. `NotAllowed` for an address that
    /// could hold a secret, and for a way of paying that the provider does not have.
    pub fn connect_ai(
        &self,
        provider: Provider,
        address: &Url,
        paid_by: PaidBy,
        reach: Reach,
    ) -> Result<Uuid, StoreError> {
        let has_secret = !address.username().is_empty()
            || address.password().is_some()
            || address.query().is_some()
            || address.fragment().is_some();
        let fits = match (provider, paid_by) {
            (Provider::Own, PaidBy::Key | PaidBy::Nothing) => true,
            (Provider::OpenAi, PaidBy::Plan) | (_, PaidBy::Key) => reach == Reach::Public,
            _ => false,
        };
        if has_secret || !fits {
            return Err(StoreError::NotAllowed);
        }
        let limit = (paid_by == PaidBy::Plan).then_some(PLAN_TOKENS as i64);
        // With and without its last slash it is the same, and must not get two limits.
        let address = address.as_str().trim_end_matches('/');
        let Id(id) = self.conn().query_row(
            "INSERT INTO ai_connection (id, provider, address, paid_by, reach, state, token_limit)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (provider, address, paid_by) DO UPDATE SET
                 reach = excluded.reach, state = excluded.state,
                 paused_until = NULL, paused_why = NULL, failures = 0
             RETURNING id",
            params![
                Id(Uuid::now_v7()),
                provider,
                address,
                paid_by,
                reach,
                ConnectionState::Connected,
                limit
            ],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    /// All that there ever were, the oldest first. One that is damaged is left out, so it is never asked.
    pub fn ai_connections(&self, now: Timestamp) -> Result<Vec<AiConnection>, StoreError> {
        let conn = self.conn();
        let mut all = conn.prepare_cached("SELECT * FROM ai_connection ORDER BY id")?;
        let all = all.query_map([], |row| connection(row, now))?;
        Ok(collect_readable(all)?.0)
    }

    /// One that is disconnected also forgets its models.
    pub fn set_ai_state(&self, id: Uuid, state: ConnectionState) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        change_one(
            &tx,
            "UPDATE ai_connection SET state = ?2 WHERE id = ?1",
            params![Id(id), state],
        )?;
        if state == ConnectionState::Disconnected {
            forget_models(&tx, id)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Lets a connection wait, for a day at most. `None` ends the wait, and the next one is short again.
    pub fn set_ai_pause(
        &self,
        id: Uuid,
        pause: Option<Pause>,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        let until = pause.map(|pause| Time(pause.until.min(moved(now, MAX_PAUSE))));
        change_one(
            &self.conn(),
            "UPDATE ai_connection SET
                 paused_until = ?2, paused_why = ?3, failures = iif(?2 IS NULL, 0, failures + 1)
             WHERE id = ?1",
            params![Id(id), until, pause.map(|pause| pause.why)],
        )
    }

    pub fn set_ai_token_limit(&self, id: Uuid, limit: Option<u64>) -> Result<(), StoreError> {
        let limit = limit.map(checked_limit).transpose()?;
        change_one(
            &self.conn(),
            "UPDATE ai_connection SET token_limit = ?2 WHERE id = ?1",
            params![Id(id), limit],
        )
    }

    /// Replaces the list of models. One that left it stays known while a job has it as its choice. `NotAllowed` when
    /// it is too long or has a name that is no plain text.
    pub fn set_ai_models(
        &self,
        id: Uuid,
        models: &[Model],
        now: Timestamp,
    ) -> Result<(), StoreError> {
        if models.len() > MAX_MODELS || !models.iter().all(|one| is_name(&one.id)) {
            return Err(StoreError::NotAllowed);
        }
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        change_one(
            &tx,
            "UPDATE ai_connection SET models_at = ?2 WHERE id = ?1",
            params![Id(id), Time(now)],
        )?;
        tx.execute(
            "UPDATE ai_model SET position = NULL WHERE connection_id = ?1",
            [Id(id)],
        )?;
        let mut insert = tx.prepare_cached(
            // The provider can name one twice. Then the first counts.
            "INSERT INTO ai_model (connection_id, model, position, about) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (connection_id, model) DO UPDATE SET
                 position = excluded.position, about = excluded.about
             WHERE position IS NULL",
        )?;
        for (position, one) in models.iter().enumerate() {
            insert.execute(params![
                Id(id),
                one.id,
                position as i64,
                Json(About::of(one))
            ])?;
        }
        drop(insert);
        forget_unused_models(&tx)?;
        tx.commit()?;
        Ok(())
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

    /// What was last known of a model, also when it left the list and a job still has it as its choice.
    pub fn ai_model(&self, id: Uuid, model: &str) -> Result<Option<Model>, StoreError> {
        let conn = self.conn();
        let about = conn
            .prepare_cached("SELECT about FROM ai_model WHERE connection_id = ?1 AND model = ?2")?
            .query_row(params![Id(id), model], |row| row.get(0))
            .optional();
        let about = readable(about)?.flatten();
        Ok(about.map(|Json::<About>(about)| about.model(model.into())))
    }

    /// `None` when nobody does it yet, or when the choice is damaged.
    pub fn ai_choice(&self, job: JobKind) -> Result<Option<Choice>, StoreError> {
        let conn = self.conn();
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

    /// Whether the job works by itself stays as it is, and at first it does not.
    pub fn choose_ai(
        &self,
        job: JobKind,
        connection: Uuid,
        model: &ModelChoice,
    ) -> Result<(), StoreError> {
        let model = match model {
            ModelChoice::Auto => None,
            ModelChoice::Named(name) if is_name(name) => Some(name),
            ModelChoice::Named(_) => return Err(StoreError::NotAllowed),
        };
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO ai_choice (job, connection_id, model) VALUES (?1, ?2, ?3)
             ON CONFLICT (job) DO UPDATE SET
                 connection_id = excluded.connection_id, model = excluded.model, state = 'ready'",
            params![job, Id(connection), model],
        )
        .map_err(not_found)?;
        forget_unused_models(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_ai_automatic(&self, job: JobKind, automatic: bool) -> Result<(), StoreError> {
        change_one(
            &self.conn(),
            "UPDATE ai_choice SET automatic = ?2 WHERE job = ?1",
            params![job, automatic],
        )
    }

    pub fn set_ai_choice_state(&self, job: JobKind, state: ChoiceState) -> Result<(), StoreError> {
        change_one(
            &self.conn(),
            "UPDATE ai_choice SET state = ?2 WHERE job = ?1",
            params![job, state],
        )
    }

    /// A damaged one allows nothing.
    pub fn ai_budget(&self) -> Result<Budget, StoreError> {
        Ok(budget(&self.conn())?)
    }

    /// In billionths of a dollar.
    pub fn set_ai_month_limit(&self, limit: u64) -> Result<(), StoreError> {
        self.conn().execute(
            "INSERT INTO ai_budget (only_row, month_limit) VALUES (1, ?1)
             ON CONFLICT (only_row) DO UPDATE SET month_limit = excluded.month_limit",
            [checked_limit(limit)?],
        )?;
        Ok(())
    }

    pub fn set_ai_plan_in_background(&self, allowed: bool) -> Result<(), StoreError> {
        self.conn().execute(
            "INSERT INTO ai_budget (only_row, month_limit, plan_in_background) VALUES (1, 0, ?1)
             ON CONFLICT (only_row) DO UPDATE SET plan_in_background = excluded.plan_in_background",
            [allowed],
        )?;
        Ok(())
    }

    /// Whether the user lets the articles of a private feed, or of one at home, go to an AI outside this computer.
    /// Any other feed needs no permission, and for it this says `false`.
    pub fn is_ai_allowed(&self, feed: Uuid) -> Result<bool, StoreError> {
        let conn = self.conn();
        let allowed = conn
            .prepare_cached(
                "SELECT ai_allowed = 1 FROM subscription WHERE feed_id = ?1 AND deleted_at IS NULL",
            )?
            .query_row([Id(feed)], |row| row.get(0))
            .optional();
        Ok(readable(allowed)?.flatten().unwrap_or(false))
    }

    /// `NotAllowed` for a feed that does not need it: it could become private later, and would then be allowed
    /// without anybody noticing.
    pub fn set_ai_allowed(&self, feed: Uuid, allowed: bool) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if allowed {
            let hosts = allowed_hosts(&tx)?;
            let needs_it = tx
                .query_row(
                    "SELECT url, private FROM feed JOIN subscription ON feed_id = feed.id
                     WHERE feed.id = ?1 AND deleted_at IS NULL",
                    [Id(feed)],
                    |row| {
                        let Link(url) = row.get("url")?;
                        Ok(is_private(row, &url)? || is_at_home(&url, &hosts))
                    },
                )
                .optional()?;
            if !needs_it.ok_or(StoreError::NotFound)? {
                return Err(StoreError::NotAllowed);
            }
        }
        change_one(
            &tx,
            "UPDATE subscription SET ai_allowed = ?2 WHERE feed_id = ?1 AND deleted_at IS NULL",
            params![Id(feed), allowed],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Counts the most that a request can use, before it is sent, and tells `results` that it begins. When there is
    /// no room, nothing of that happens.
    pub fn reserve_ai(
        &self,
        request: &Request,
        results: &dyn Results,
        key: &Key,
        at: Moment,
    ) -> Result<Reserved, StoreError> {
        if !is_name(request.model) {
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
                Reserved::Yes(Reservation {
                    row,
                    counts_dollars,
                    is_public: connection.reach == Reach::Public,
                })
            }
        };
        // Also when there is no room: a row that was moved to today would be moved again tomorrow, and never age.
        tx.commit()?;
        Ok(reserved)
    }

    /// An answer came. What it used takes the place of what was reserved, which stays as far as the provider does not
    /// tell. It counts for the day on which it was sent.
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
            let cost = used.cost.filter(|_| reservation.counts_dollars);
            tx.prepare_cached(
                "UPDATE ai_usage SET
                     input = ?2, cached = ?3, written = ?4, output = ?5, cost = ifnull(?6, cost),
                     is_settled = 1
                 WHERE id = ?1",
            )?
            .execute(params![
                reservation.row,
                amount(used.input),
                amount(used.cached),
                amount(used.written),
                amount(used.output),
                cost.map(amount),
            ])?;
        }
        results.finish(&tx, key, Some(outcome))?;
        // First, or use from now that was moved to a day long ago would go too.
        correct_days(&tx, at)?;
        forget_old(&tx, at.today, reservation.is_public)?;
        tx.commit()?;
        Ok(())
    }

    /// The request surely used nothing, so it does not count. When nobody knows that, the reservation is dropped
    /// instead.
    pub fn give_back_ai(
        &self,
        reservation: Reservation,
        results: &dyn Results,
        key: &Key,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.prepare_cached("DELETE FROM ai_usage WHERE id = ?1")?
            .execute([reservation.row])?;
        results.finish(&tx, key, None)?;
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
                     sum(iif(day = ?2, tokens, 0)), sum(iif(day = ?2, cost, 0))
                 FROM (
                     SELECT connection_id, job, day,
                         sum(",
                tokens!(),
                ") AS tokens, ifnull(sum(",
                cost!(),
                "), 0) AS cost
                     FROM ai_usage WHERE day BETWEEN ?1 AND ?2
                     GROUP BY day, connection_id, job
                 )
                 GROUP BY connection_id, job",
            ))?;
            let month = Day(today.first_of_month());
            let found = found.query_map(params![month, Day(today), MOST as i64], |row| {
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
    let most = request.most;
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
    let month = today.first_of_month();
    if connection.counts_dollars()
        && let Some(most) = most.cost
    {
        let used = tx
            .prepare_cached(concat!(
                "SELECT ifnull(sum(",
                cost!(),
                "), 0) FROM ai_usage WHERE day BETWEEN ?1 AND ?2",
            ))?
            .query_row(params![Day(month), Day(today), MOST as i64], |row| {
                sum(row, 0)
            })?;
        if used.saturating_add(most) > budget(tx)?.month_limit {
            return Ok(Err(NoRoom::Dollars));
        }
    }
    if let Some(limit) = connection.token_limit {
        let since = match connection.paid_by {
            PaidBy::Plan => today,
            PaidBy::Key | PaidBy::Nothing => month,
        };
        let used = tx
            .prepare_cached(concat!(
                "SELECT ifnull(sum(",
                tokens!(),
                "), 0) FROM ai_usage WHERE day BETWEEN ?1 AND ?2 AND connection_id = ?4",
            ))?
            .query_row(
                params![Day(since), Day(today), MOST as i64, Id(connection.id)],
                |row| sum(row, 0),
            )?;
        let most = most.input.saturating_add(most.output);
        if used.saturating_add(most) > limit {
            return Ok(Err(NoRoom::Tokens));
        }
    }
    Ok(Ok(connection))
}

/// Puts each row into the day where it counts now. Its own day is right as soon as its time has come: so use from
/// while the clock was right counts as before, also after the clock was behind. A row from later than today, because
/// the clock was ahead then or is behind now, counts today, and ages from there.
fn correct_days(tx: &Transaction, at: Moment) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE ai_usage SET day = min(own_day, ?2)
         WHERE day <> own_day AND time <= ?1 AND day <> min(own_day, ?2)
             AND own_day GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'",
    )?
    .execute(params![Time(at.now), Day(at.today)])?;
    // One that is no day at all also counts today.
    tx.prepare_cached(
        "UPDATE ai_usage SET day = ?1
         WHERE day > ?1
             OR (day < ?2 AND day NOT GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]')",
    )?
    .execute(params![Day(at.today), Day(oldest_kept(at.today))])?;
    Ok(())
}

/// The first day of the month before.
fn oldest_kept(today: Date) -> Date {
    today.first_of_month().saturating_sub(1.month())
}

/// Deletes use that no limit needs any more. Only after an answer, because a clock that is far ahead gets none: the
/// certificate of the provider would be out of date. An answer from an own server without `https` proves nothing about the
/// clock, so then only the use of such servers goes, which has no limit.
fn forget_old(tx: &Transaction, today: Date, is_public: bool) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "DELETE FROM ai_usage
         WHERE day < ?1 AND (
             ?2 OR connection_id IN (SELECT id FROM ai_connection WHERE reach <> 'public')
         )",
    )?
    .execute(params![Day(oldest_kept(today)), is_public])?;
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

fn forget_models(tx: &Transaction, connection: Uuid) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM ai_model WHERE connection_id = ?1",
        [Id(connection)],
    )?;
    tx.execute(
        "UPDATE ai_connection SET models_at = NULL WHERE id = ?1",
        [Id(connection)],
    )?;
    Ok(())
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
        impl ToSql for $kind {
            fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
                match self { $($kind::$value => $word),+ }.to_sql(to)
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
        KeyLocked = "key_locked", NotAllowed = "not_allowed",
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

    struct Nowhere;

    impl Results for Nowhere {
        fn find(&self, _: &Transaction, _: &Key) -> rusqlite::Result<Found> {
            Ok(Found::Final)
        }
        fn begin(&self, _: &Transaction, _: &Key, _: Timestamp) -> rusqlite::Result<()> {
            Ok(())
        }
        fn finish(&self, _: &Transaction, _: &Key, _: Option<&Outcome>) -> rusqlite::Result<()> {
            Ok(())
        }
    }

    /// The limits are about a tenth above what it took when they were set. See the same test of `home`.
    #[test]
    fn a_limit_is_read_quickly_with_100_000_rows() {
        static TAKEN: AtomicU64 = AtomicU64::new(0);
        let store = TestStore::new();
        let address = "https://api.openai.com/v1".parse().unwrap();
        let ai = store
            .connect_ai(Provider::OpenAi, &address, PaidBy::Key, Reach::Public)
            .unwrap();
        let feed = store
            .add_feed(&"https://a.example/".parse().unwrap(), "A", None)
            .unwrap();
        let fill = |month: &str| {
            store
                .conn()
                .execute(
                    "WITH RECURSIVE n (n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM n WHERE n < 49999)
                     INSERT INTO ai_usage (day, time, own_day, connection_id, job, model,
                         input, cached, written, output, cost, is_settled, feed_id)
                     SELECT printf('%s-%02d', ?2, 1 + n % 28),
                         printf('%s-%02dT00:00:00.000000000Z', ?2, 1 + n % 28),
                         printf('%s-%02d', ?2, 1 + n % 28), ?1, 'labels', 'a-model',
                         4000, 3000, 0, 100, 10000, 1, iif(?2 = '2026-12' AND n % 28 = 27, ?3, NULL)
                     FROM n",
                    params![Id(ai), month, Id(feed)],
                )
                .unwrap();
        };
        fill("2026-11");
        fill("2026-12");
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
        let request = Request {
            connection: ai,
            job: JobKind::Labels,
            model: "a-model",
            payer: Some(Payer { feed, most: 9 }),
            most: Use {
                input: 1,
                cost: Some(1),
                cached: 0,
                written: 0,
                output: 0,
            },
            above_limit: false,
        };
        let key = Key([0; 32]);
        let mut sent = None;
        measure("reserve", 390_000, &mut || match store
            .reserve_ai(&request, &Nowhere, &key, at)
            .unwrap()
        {
            Reserved::Yes(one) => sent = Some(one),
            Reserved::No(why) => panic!("{why:?}"),
        });
        measure("settle", 1_000, &mut || {
            let one = sent.take().unwrap();
            store
                .settle_ai(one, None, &Nowhere, &key, &Outcome::Cut, at)
                .unwrap();
        });
        measure("use", 1_400_000, &mut || {
            assert_eq!(store.ai_use(at).unwrap()[0].month.cost, 500_000_001);
        });
    }
}
