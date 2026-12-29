//! The commands for AI: connecting one with a key, choosing its model, limits and permissions.
//!
//! The key comes in here once. No answer, error or event has it. What lets an AI do more asks the user in a dialog of
//! the system first, whatever the UI says.

use std::sync::Arc;

use feedstone_core::{
    ai::{
        connect::{ConnectError, NewConnection, NoList, better_address, is_suggested},
        gate::{No, Permit, Why},
    },
    fetch::{AddressError, Reach, server_address},
    pipeline::PipelineError,
    secrets::{SecretError, Secrets},
    store::ai::{
        AiConnection, AiLimit, AiPermission, Choice, ChoiceState, ConnectionState, JobKind,
        ModelChoice, Moment, PaidBy, PauseWhy, Provider,
    },
};
use jiff::Timestamp;
use tauri::async_runtime::spawn_blocking;
use uuid::Uuid;

use crate::{
    api::{self, AiError, AiModel, AiModels, AiProblem, AiStatus, Connecting, ErrorCode},
    backend::{Backend, local_day, parse_id},
    channel::Channel,
    dialogs::{Question, Reader},
    secrets::Entered,
};

/// Whether the app offers AI at all. Every command asks this, so a script in the UI of another channel gets nothing.
pub fn is_offered(channel: Channel) -> bool {
    channel == Channel::Local
}

type Answer<T> = Result<T, AiError>;

impl Backend {
    /// It has no key, and neither says how one looks.
    pub fn ai_status(&self) -> Answer<AiStatus> {
        let store = &self.store;
        let now = Timestamp::now();
        let known = store.ai_connections(now)?;
        let mut jobs = Vec::new();
        for job in [api::AiJobKind::Labels] {
            let Some(choice) = store.ai_choice(job.into())? else {
                continue;
            };
            jobs.push(api::AiJob {
                job,
                connection: choice.connection.to_string(),
                waits: self.job_waits(&choice, &known)?,
                model: named(&choice.model).map(str::to_owned),
                automatic: choice.automatic,
            });
        }
        let used = store.ai_use(Moment {
            now,
            today: local_day(now),
        })?;
        Ok(AiStatus {
            connections: known
                .iter()
                .filter(|one| one.state != ConnectionState::Disconnected)
                .map(api::AiConnection::from)
                .collect(),
            jobs,
            month_limit: store.ai_budget()?.month_limit,
            used: used.into_iter().map(api::AiUse::from).collect(),
            feeds: store
                .ai_asked_feeds()?
                .into_iter()
                .map(api::AiFeed::from)
                .collect(),
            key_left: self.ai.has_left_key()?,
        })
    }

    /// Why a job does nothing until the user acts.
    fn job_waits(&self, choice: &Choice, all: &[AiConnection]) -> Answer<Option<AiProblem>> {
        let Some(connection) = all.iter().find(|one| one.id == choice.connection) else {
            return Ok(Some(AiProblem::NotConnected));
        };
        if let Some(waits) = state_problem(connection.state) {
            return Ok(Some(waits));
        }
        let ModelChoice::Named(name) = &choice.model else {
            return Ok(Some(AiProblem::Auto));
        };
        Ok(match choice.state {
            ChoiceState::ModelGone => Some(AiProblem::ModelGone),
            ChoiceState::Paused => Some(AiProblem::JobPaused),
            ChoiceState::Ready => {
                let model = self.store.ai_model(connection.id, name)?;
                match model {
                    None => Some(AiProblem::ModelGone),
                    Some(model) => connection
                        .lacks_limit(&model)
                        .then_some(AiProblem::NeedsLimit),
                }
            }
        })
    }

    /// Connects an AI after the user agreed in a dialog of the system. Until they do, nobody gets the key. The
    /// own address `replaces` is disconnected then, and its key deleted. `None` when they refuse, or connect or
    /// disconnect again before this one is done.
    pub async fn connect_ai(
        self: &Arc<Self>,
        provider: api::AiProvider,
        key: Option<Entered>,
        address: Option<String>,
        replaces: Option<String>,
    ) -> Answer<Option<Connecting>> {
        let key = match key {
            Some(Entered(key)) => Some(key.ok_or(AiProblem::BadKey)?),
            None => None,
        };
        let provider = Provider::from(provider);
        let new = match (provider, address) {
            (Provider::Own, Some(address)) => {
                let address = server_address(&address)?;
                let replaces = replaces.as_deref().map(|id| self.own_ai(id)).transpose()?;
                let is_home = self.fetcher.private_host(&address).await.is_some();
                NewConnection::own(address, is_home, key, replaces)?
            }
            (Provider::Own, None) => return Err(ErrorCode::InvalidLink.into()),
            // Their addresses are ours, so the key cannot be sent elsewhere under their name.
            (_, None) if replaces.is_none() => {
                NewConnection::known(provider, key.ok_or(AiProblem::BadKey)?)?
            }
            _ => return Err(ErrorCode::NotAllowed.into()),
        };

        let (address, has_key) = (new.address().clone(), new.has_key());
        let question = Question::ConnectAi {
            address: address.to_string(),
            has_key,
            is_known: provider != Provider::Own,
            is_here: new.reach() == Reach::ThisComputer,
            is_encrypted: address.scheme() == "https",
        };
        if !self.agrees(question).await? {
            return Ok(None);
        }
        let tried = match self.ai.try_out(new).await {
            Ok(tried) => tried,
            Err(error) => {
                let better = better_address(&address, &error).map(|place| Connecting::Suggestion {
                    address: place.into(),
                });
                return better.map(Some).ok_or(error.into());
            }
        };
        let ai = self.ai.clone();
        let kept = self.secrets.run(move |secrets| ai.keep(secrets, tried));
        match kept.await {
            Ok(()) => {
                if has_key {
                    // The store took a key just now, so it can be asked to delete one too.
                    self.touching_secrets.end();
                }
                Ok(Some(Connecting::Connected))
            }
            Err(ConnectError::Superseded) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The ID of a connection to an address of the user.
    fn own_ai(&self, id: &str) -> Answer<Uuid> {
        let connection = self.connected_ai(parse_id(id)?)?;
        match connection.provider {
            Provider::Own => Ok(connection.id),
            _ => Err(ErrorCode::NotAllowed.into()),
        }
    }

    fn connected_ai(&self, id: Uuid) -> Answer<AiConnection> {
        let all = self.store.ai_connections(Timestamp::now())?;
        let found = all
            .into_iter()
            .find(|one| one.id == id && one.state != ConnectionState::Disconnected);
        found.ok_or(AiProblem::NotConnected.into())
    }

    /// It is disconnected at once, and then its key is deleted, as with the sync server. After an error `key_left`
    /// says that it may still be there, and another call tries again.
    pub async fn disconnect_ai(self: &Arc<Self>, id: &str) -> Answer<()> {
        let (ai, id) = (self.ai.clone(), parse_id(id)?);
        let disconnected = spawn_blocking(move || ai.disconnect(id)).await;
        disconnected.map_err(|_| ErrorCode::Unknown)??;
        self.delete_left_ai_keys().await
    }

    pub(crate) async fn delete_left_ai_keys(self: &Arc<Self>) -> Answer<()> {
        let (ai, cleaning) = (self.ai.clone(), self.ai.clone());
        let has_left = move || Ok(ai.has_left_key()?);
        let clean_up = move |secrets: &dyn Secrets| Ok(cleaning.clean_up(secrets)?);
        self.delete_left(has_left, clean_up).await
    }

    /// Gives the gate the key of a connection, if it has none yet. macOS can ask then, so after a refusal it rests.
    async fn open_ai(self: &Arc<Self>, id: Uuid) -> Answer<()> {
        let ai = self.ai.clone();
        let is_open = spawn_blocking(move || ai.is_open(id)).await;
        if is_open.map_err(|_| ErrorCode::Unknown)?? {
            return Ok(());
        }
        let this = self.clone();
        let opened = self.secrets.run(move |secrets| {
            let open = || this.ai.open(secrets, id);
            let is_refused =
                |opened: &Result<(), ConnectError>| matches!(opened, Err(ConnectError::Secrets(_)));
            Ok::<_, AiError>(this.touching_secrets.ask(open, is_refused)??)
        });
        opened.await
    }

    /// The models of a connection, asked anew. When that fails they are those of the last time, with the reason.
    pub async fn ai_models(self: &Arc<Self>, id: &str) -> Answer<AiModels> {
        let id = parse_id(id)?;
        let connection = self.connected_ai(id)?;
        let loaded = match self.open_ai(id).await {
            Ok(()) => self.ai.load_models(id).await.map_err(AiError::from),
            Err(error) => Err(error),
        };
        let models = self.store.ai_models(id)?;
        Ok(AiModels {
            models: models
                .into_iter()
                .map(|model| AiModel {
                    is_suggested: is_suggested(connection.provider, &model.id),
                    needs_limit: connection.lacks_limit(&model),
                    prices: model.prices.as_ref().map(|prices| api::AiPrices {
                        input: prices.input,
                        output: prices.output,
                    }),
                    id: model.id,
                    name: model.name,
                })
                .collect(),
            problem: loaded.err(),
        })
    }

    /// Sends one fixed sentence to a model, and never an article. Above the limit the user is asked first. False when
    /// they refuse.
    pub async fn test_ai(self: &Arc<Self>, id: &str, model: &str) -> Answer<bool> {
        self.test_model(parse_id(id)?, model).await
    }

    async fn test_model(self: &Arc<Self>, id: Uuid, model: &str) -> Answer<bool> {
        self.open_ai(id).await?;
        let most = match self.ai.test(id, model, None).await {
            Ok(()) => return Ok(true),
            Err(No::AboveLimit { most }) => most,
            Err(no) => return Err(no.into()),
        };
        let question = Question::PassAiLimit {
            tokens: most.tokens,
            cost: most.cost,
        };
        if !self.agrees(question).await? {
            return Ok(false);
        }
        let permit = Some(Permit::for_one(most));
        self.ai.test(id, model, permit).await?;
        Ok(true)
    }

    /// "Try again" for a connection, whatever it waits for.
    pub async fn retry_ai(self: &Arc<Self>, id: &str) -> Answer<()> {
        let id = parse_id(id)?;
        self.open_ai(id).await?;
        let ai = self.ai.clone();
        let tried = spawn_blocking(move || ai.try_again(id)).await;
        Ok(tried.map_err(|_| ErrorCode::Unknown)??)
    }

    /// Lets a model of a connection do a job, or "Auto" without a name. The model has to pass the test first. For a job
    /// that works by itself the user is asked, because somebody else may read the articles and be paid. False when
    /// they refuse, or changed the job meanwhile.
    pub async fn choose_ai_model(
        self: &Arc<Self>,
        job: api::AiJobKind,
        connection: &str,
        model: Option<String>,
    ) -> Answer<bool> {
        let job = JobKind::from(job);
        let before = self.store.ai_choice(job)?;
        // The question is about this one, and the session tells whether it still is the same.
        let connection = self.connected_ai(parse_id(connection)?)?;
        let model = match model {
            None => ModelChoice::Auto,
            Some(name) => {
                if !self.test_model(connection.id, &name).await? {
                    return Ok(false);
                }
                ModelChoice::Named(name)
            }
        };
        if let Some(before) = &before
            && before.automatic
            && (before.connection, &before.model) != (connection.id, &model)
        {
            let reader = self.reader(&connection, &model)?;
            if !self.agrees(Question::ChangeAi(reader)).await? {
                return Ok(false);
            }
        }
        let session = connection.session();
        Ok(self
            .store
            .choose_ai(job, before.as_ref(), session, &model)?)
    }

    /// Lets a job work by itself, after a question, or stops that. False when the user refuses, or changed the job
    /// meanwhile.
    pub async fn set_ai_automatic(
        self: &Arc<Self>,
        job: api::AiJobKind,
        automatic: bool,
    ) -> Answer<bool> {
        let job = JobKind::from(job);
        if !automatic {
            self.store.stop_ai_automatic(job)?;
            return Ok(true);
        }
        let choice = self.store.ai_choice(job)?.ok_or(AiProblem::NoChoice)?;
        if choice.automatic {
            return Ok(true);
        }
        let connection = self.connected_ai(choice.connection)?;
        // What cannot work is not asked.
        if let Some(waits) = self.job_waits(&choice, std::slice::from_ref(&connection))? {
            return Err(waits.into());
        }
        let reader = self.reader(&connection, &choice.model)?;
        if !self.agrees(Question::AutomaticAi(reader)).await? {
            return Ok(false);
        }
        let session = connection.session();
        Ok(self.store.start_ai_automatic(job, &choice, session)?)
    }

    /// Who would read the articles, and which of the private feeds go along.
    fn reader(&self, connection: &AiConnection, model: &ModelChoice) -> Answer<Reader> {
        let feeds = self.store.ai_asked_feeds()?;
        let is_here = connection.reach == Reach::ThisComputer;
        let (go, stay): (Vec<_>, Vec<_>) = feeds
            .into_iter()
            .partition(|feed| is_here || feed.is_allowed);
        Ok(Reader {
            address: connection.address.to_string(),
            model: named(model).map(str::to_owned),
            private_feeds: go.into_iter().map(|feed| feed.title).collect(),
            left_out: stay.len(),
        })
    }

    /// Sets a limit. One that lets an AI use more needs a question. False when the user refuses.
    pub async fn set_ai_limit(self: &Arc<Self>, limit: api::AiLimit) -> Answer<bool> {
        let (limit, question) = match limit {
            api::AiLimit::Dollars { most } => (
                AiLimit::Dollars(most),
                Question::RaiseAiDollars { limit: most },
            ),
            api::AiLimit::Tokens { connection, most } => {
                let connection = self.connected_ai(parse_id(&connection)?)?;
                let limit = AiLimit::Tokens {
                    connection: connection.id,
                    most,
                };
                let address = connection.address.to_string();
                (
                    limit,
                    Question::RaiseAiTokens {
                        address,
                        limit: most,
                    },
                )
            }
        };
        if self.store.set_ai_limit(limit, false)? {
            return Ok(true);
        }
        Ok(self.agrees(question).await? && self.store.set_ai_limit(limit, true)?)
    }

    /// Whether an AI outside this computer may read a private feed. Allowing it needs a question. False when the user
    /// refuses.
    pub async fn set_feed_ai(self: &Arc<Self>, id: &str, allowed: bool) -> Answer<bool> {
        let id = parse_id(id)?;
        if allowed && self.store.ai_permission(id)? != AiPermission::Given {
            let feeds = self.store.ai_asked_feeds()?;
            let feed = feeds.into_iter().find(|feed| feed.id == id);
            let name = feed.ok_or(ErrorCode::NotAllowed)?.title;
            if !self.agrees(Question::AllowFeedAi { name }).await? {
                return Ok(false);
            }
        }
        self.store.set_ai_allowed(id, allowed)?;
        Ok(true)
    }

    /// Asks once a day whether a model that a job waits for is offered again.
    pub(crate) async fn look_for_gone_models(&self) {
        // What fails is tried again the next day.
        let _ = self.ai.look_for_gone_models().await;
    }
}

fn named(model: &ModelChoice) -> Option<&str> {
    match model {
        ModelChoice::Auto => None,
        ModelChoice::Named(name) => Some(name),
    }
}

fn state_problem(state: ConnectionState) -> Option<AiProblem> {
    Some(match state {
        ConnectionState::Connected => return None,
        ConnectionState::Disconnected => AiProblem::NotConnected,
        ConnectionState::KeyRefused => AiProblem::KeyRefused,
        ConnectionState::NoKey => AiProblem::NoKey,
        ConnectionState::KeyLocked => AiProblem::NoAccess,
        ConnectionState::NotAllowed => AiProblem::AccountNotAllowed,
    })
}

impl From<&AiConnection> for api::AiConnection {
    fn from(one: &AiConnection) -> Self {
        api::AiConnection {
            id: one.id.to_string(),
            provider: match one.provider {
                Provider::OpenAi => api::AiProvider::Openai,
                Provider::Anthropic => api::AiProvider::Anthropic,
                Provider::OpenRouter => api::AiProvider::Openrouter,
                Provider::Own => api::AiProvider::Own,
            },
            address: one.address.to_string(),
            has_key: one.paid_by == PaidBy::Key,
            is_here: one.reach == Reach::ThisComputer,
            token_limit: one.token_limit,
            waits: state_problem(one.state),
            pause: one.pause.as_ref().map(|pause| api::AiPause {
                until: pause.until.to_string(),
                why: match pause.why {
                    PauseWhy::Busy => AiProblem::Busy,
                    PauseWhy::NoMoney => AiProblem::NoMoney,
                    PauseWhy::Down => AiProblem::Down,
                },
            }),
        }
    }
}

impl From<api::AiProvider> for Provider {
    fn from(provider: api::AiProvider) -> Self {
        match provider {
            api::AiProvider::Openai => Provider::OpenAi,
            api::AiProvider::Anthropic => Provider::Anthropic,
            api::AiProvider::Openrouter => Provider::OpenRouter,
            api::AiProvider::Own => Provider::Own,
        }
    }
}

impl From<Why> for AiError {
    fn from(why: Why) -> Self {
        let problem = match why {
            Why::NoChoice => AiProblem::NoChoice,
            Why::Auto => AiProblem::Auto,
            Why::NotConnected => AiProblem::NotConnected,
            Why::KeyRefused => AiProblem::KeyRefused,
            Why::NoKey => AiProblem::NoKey,
            Why::KeyLocked => AiProblem::NoAccess,
            Why::AccountNotAllowed => AiProblem::AccountNotAllowed,
            Why::JobPaused => AiProblem::JobPaused,
            Why::ModelGone => AiProblem::ModelGone,
            Why::NeedsLimit => AiProblem::NeedsLimit,
            Why::NoCost => AiProblem::NoCost,
            Why::Limit | Why::FeedShare => AiProblem::Limit,
            Why::Busy => AiProblem::Busy,
            Why::NoMoney => AiProblem::NoMoney,
            Why::Down | Why::Unknown => AiProblem::Down,
            Why::TooDear => AiProblem::TooDear,
            // All of these say that this model is not good for the job.
            Why::DoesNotFit
            | Why::Cut
            | Why::Refused
            | Why::Policy
            | Why::TooLarge
            | Why::Rejected => AiProblem::ModelFailed,
            Why::Store => return ErrorCode::Storage.into(),
        };
        problem.into()
    }
}

impl From<No> for AiError {
    fn from(no: No) -> Self {
        match no {
            No::NeedsUser(why) | No::Failed(why) | No::Wait { why, .. } => why.into(),
            No::AboveLimit { .. } => AiProblem::Limit.into(),
            // Only about articles and automatic work.
            No::Off | No::NotAllowed | No::LeftOut | No::NoWords => ErrorCode::Unknown.into(),
        }
    }
}

impl From<AddressError> for AiError {
    fn from(error: AddressError) -> Self {
        match error {
            AddressError::BadAddress => ErrorCode::InvalidLink.into(),
            AddressError::Blocked => ErrorCode::BlockedAddress.into(),
            AddressError::NeedsHttps => AiProblem::NeedsHttps.into(),
        }
    }
}

impl From<SecretError> for AiError {
    fn from(error: SecretError) -> Self {
        match error {
            SecretError::Denied => AiProblem::NoAccess.into(),
            SecretError::Unavailable => AiProblem::NoSecretStore.into(),
        }
    }
}

impl From<ConnectError> for AiError {
    fn from(error: ConnectError) -> Self {
        match error {
            ConnectError::Superseded | ConnectError::NotConnected => AiProblem::NotConnected.into(),
            ConnectError::NoKey => AiProblem::NoKey.into(),
            ConnectError::BadKey => AiProblem::BadKey.into(),
            ConnectError::Address(error) => error.into(),
            ConnectError::Secrets(error) => error.into(),
            ConnectError::Store(error) => error.into(),
            ConnectError::List(NoList::Fetch(error)) => {
                ErrorCode::from(PipelineError::from(error)).into()
            }
            ConnectError::List(NoList::Moved) => AiProblem::Moved.into(),
            ConnectError::List(NoList::NotFound) => ErrorCode::NotFound.into(),
            ConnectError::List(NoList::Unreadable) => AiProblem::NoList.into(),
            ConnectError::List(NoList::Refused(Why::Rejected)) => ErrorCode::Refused.into(),
            ConnectError::List(NoList::Refused(why)) => why.into(),
        }
    }
}
