//! Connects an AI with a key, or one of the user without a key, and disconnects it.
//!
//! The key is in the store of the system, and all else is in the ledger. As with the sync, two rules keep them
//! together, wherever the app ends: a place is noted before a key is stored there, so one that belongs to no
//! connection is found and deleted; and an AI is connected only after its key was stored.
//!
//! What takes a `&dyn Secrets` may wait for minutes, and each such call must end before the next one begins.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

use super::Rules;
use super::format::{Fault, Format, Model};
use super::gate::{Gate, KeyNotTaken, No, Permit, Why};
use super::job::{Job, Start};
use super::schema::Schema;
use crate::fetch::{
    AddressError, FetchError, KeyAnswer, KeyError, KeyFetcher, Limits, Reach, SetupError,
};
use crate::newest::Newest;
use crate::pipeline::blocking;
use crate::secrets::{Secret, SecretError, SecretId, SecretKind, Secrets};
use crate::store::ai::{
    AiConnection, ChoiceState, ConnectionState, JobKind, KeyPlace, ModelChoice, NotKept, PaidBy,
    Provider,
};
use crate::store::{Store, StoreError};

/// What a list of models may need. That of OpenRouter has several hundred, with much about each.
const LIST: Limits = Limits {
    max_bytes: 10_000_000,
    timeout: Duration::from_secs(30),
};
/// A list is asked at most so often, because a script in the UI could ask without pause.
const AGAIN: Duration = Duration::from_secs(10);
/// How often a list is asked by itself, to see whether a model that is gone came back.
const DAY: Duration = Duration::from_hours(24);

/// Where the known providers are. `None` for the address of the user.
fn known_address(provider: Provider) -> Option<Url> {
    let address = match provider {
        Provider::OpenAi => "https://api.openai.com/v1",
        Provider::Anthropic => "https://api.anthropic.com/v1",
        Provider::OpenRouter => "https://openrouter.ai/api/v1",
        Provider::Own => return None,
    };
    Some(address.parse().expect("an address of the app"))
}

/// Whether the app suggests a model: one that is cheap and good enough for all jobs. It is only a hint, and every
/// other model of the list can be chosen too.
pub fn is_suggested(provider: Provider, model: &str) -> bool {
    let suggested = match provider {
        Provider::OpenAi => "gpt-6-luna",
        Provider::Anthropic => "claude-haiku-5-5",
        Provider::OpenRouter => "openai/gpt-6-luna",
        Provider::Own => return false,
    };
    model == suggested
}

/// Where the API may be instead, after nothing was found at the address of the user. They have to confirm it like any
/// other address.
pub fn better_address(address: &Url, error: &ConnectError) -> Option<Url> {
    let path = address.path().trim_end_matches('/');
    if !matches!(error, ConnectError::List(NoList::NotFound)) || path.ends_with("/v1") {
        return None;
    }
    let mut below = address.clone();
    below.set_path(&format!("{path}/v1"));
    Some(below)
}

/// Why there is no list of models.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoList {
    #[error("no answer: {0}")]
    Fetch(FetchError),
    #[error("the server moved")]
    Moved,
    #[error("there is no list at this address")]
    NotFound,
    #[error("not a list of models")]
    Unreadable,
    #[error("the provider refused: {0:?}")]
    Refused(Why),
}

/// Why an AI is not connected, or not ready to be asked. Neither these nor their messages contain the key.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// The user connected again or disconnected meanwhile, and that counts.
    #[error("the user did something else since")]
    Superseded,
    #[error("not connected")]
    NotConnected,
    /// It has to be entered again.
    #[error("no key is stored")]
    NoKey,
    #[error("not a key")]
    BadKey,
    #[error(transparent)]
    Address(#[from] AddressError),
    #[error(transparent)]
    List(#[from] NoList),
    #[error(transparent)]
    Secrets(#[from] SecretError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<SetupError> for ConnectError {
    fn from(error: SetupError) -> Self {
        match error {
            SetupError::Address(error) => error.into(),
            SetupError::BadKey => ConnectError::BadKey,
        }
    }
}

impl From<KeyNotTaken> for ConnectError {
    fn from(error: KeyNotTaken) -> Self {
        match error {
            KeyNotTaken::Outdated => ConnectError::Superseded,
            KeyNotTaken::Setup(error) => error.into(),
            KeyNotTaken::Store(error) => error.into(),
        }
    }
}

/// An AI as the user typed it. It has no `Debug`, because it holds the key.
pub struct NewConnection {
    provider: Provider,
    address: Url,
    paid_by: PaidBy,
    reach: Reach,
    key: Option<Secret>,
    fetcher: KeyFetcher,
    /// The own address that this one takes the place of.
    replaces: Option<Uuid>,
}

impl NewConnection {
    /// One of the known providers. It asks nobody.
    pub fn known(provider: Provider, key: Secret) -> Result<NewConnection, ConnectError> {
        let address = known_address(provider).ok_or(AddressError::BadAddress)?;
        NewConnection::new(provider, address, Reach::Public, Some(key), None)
    }

    /// An address of the user, as [`server_address`](crate::fetch::server_address) gives it. `is_home` says whether it
    /// leads to a private network. The connection `replaces` ends when this one is made, and its key is deleted.
    pub fn own(
        address: Url,
        is_home: bool,
        key: Option<Secret>,
        replaces: Option<Uuid>,
    ) -> Result<NewConnection, ConnectError> {
        let reach = Reach::of(&address, is_home);
        NewConnection::new(Provider::Own, address, reach, key, replaces)
    }

    fn new(
        provider: Provider,
        address: Url,
        reach: Reach,
        key: Option<Secret>,
        replaces: Option<Uuid>,
    ) -> Result<NewConnection, ConnectError> {
        Ok(NewConnection {
            provider,
            paid_by: key.as_ref().map_or(PaidBy::Nothing, |_| PaidBy::Key),
            reach,
            fetcher: KeyFetcher::new(address.clone(), reach, key.as_ref().and_then(copy))?,
            address,
            key,
            replaces,
        })
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// The whole address, as the question shows it.
    pub fn address(&self) -> &Url {
        &self.address
    }

    pub fn reach(&self) -> Reach {
        self.reach
    }

    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    fn place(&self) -> KeyPlace {
        KeyPlace::new(self.provider, &self.address, self.paid_by)
    }
}

fn copy(key: &Secret) -> Option<Secret> {
    Secret::new(key.reveal())
}

/// Neither an address nor a word of ours has a space, so two places never look the same. Published apps find their
/// keys by this, so it never changes.
fn secret_of(place: &KeyPlace) -> Option<SecretId> {
    let KeyPlace {
        provider,
        address,
        paid_by,
    } = place;
    let place = format!("{} {address} {}", provider.word(), paid_by.word());
    SecretId::new(SecretKind::Ai, place)
}

/// An AI that gave its list, and that is not connected yet.
pub struct Tried {
    id: Uuid,
    new: NewConnection,
    models: Vec<Model>,
}

/// When a list was asked last, and whether that failed.
type Asked = Arc<tokio::sync::Mutex<Option<(Timestamp, Result<(), NoList>)>>>;

/// The connections to all AIs. One for the whole app.
pub struct Connections {
    store: Arc<Store>,
    gate: Arc<Gate>,
    newest: Newest<KeyPlace>,
    lists: Mutex<HashMap<Uuid, Asked>>,
    /// The test has one place in the ledger for what it asks.
    testing: tokio::sync::Mutex<()>,
}

impl Connections {
    pub fn new(store: Arc<Store>, gate: Arc<Gate>) -> Connections {
        Connections {
            store,
            gate,
            newest: Newest::default(),
            lists: Mutex::default(),
            testing: tokio::sync::Mutex::default(),
        }
    }

    /// Asks for the models, which shows whether the key works and costs nothing. Only after the user agreed: from now
    /// on this is the only one that can be connected at this place, and the provider gets the key. One that is
    /// connected there stays until `keep`.
    pub async fn try_out(&self, new: NewConnection) -> Result<Tried, ConnectError> {
        let place = new.place();
        let id = self.newest.begin(new.place());
        match list(&new.fetcher, new.provider).await {
            Ok(models) => Ok(Tried { id, new, models }),
            Err(error) => {
                self.newest.end(&place, id);
                Err(error.into())
            }
        }
    }

    /// Stores the key and connects the AI.
    pub fn keep(&self, secrets: &dyn Secrets, tried: Tried) -> Result<(), ConnectError> {
        let (id, place, replaces) = (tried.id, tried.new.place(), tried.new.replaces);
        let kept = self.store_key(secrets, tried);
        self.newest.end(&place, id);
        if let (Ok(connection), Some(old)) = (&kept, replaces)
            && *connection != old
        {
            self.disconnect(old)?;
        }
        if !matches!(kept, Err(ConnectError::Secrets(_))) {
            // If it fails, it is tried again at the next start. A store that has just refused is not asked again,
            // because each time can open a question.
            let _ = self.clean_up(secrets);
        }
        kept.map(drop)
    }

    fn store_key(&self, secrets: &dyn Secrets, tried: Tried) -> Result<Uuid, ConnectError> {
        let Tried { id, new, models } = tried;
        let place = new.place();
        if let Some(key) = &new.key {
            {
                let newest = self.newest.hold();
                if !newest.is(&place, id) {
                    return Err(ConnectError::Superseded);
                }
                self.store
                    .expect_ai_key(new.provider, &new.address, new.paid_by, new.reach)?;
                // The old key can be gone when storing fails, and then the gate must not go on with it.
                if let Some(before) = self.find(&place)? {
                    self.gate.forget_key(before.id);
                }
            }
            let secret = secret_of(&place).ok_or(AddressError::BadAddress)?;
            // Nothing is locked here, so the user can disconnect while the system asks them.
            secrets.set(&secret, key)?;
        }
        let newest = self.newest.hold();
        // A newer one may still fail, so this one counts until then, unless the user disconnected.
        let waits_for_key = self
            .find(&place)?
            .is_some_and(|one| one.state == ConnectionState::NoKey);
        if !newest.is(&place, id) && !waits_for_key {
            return Err(ConnectError::Superseded);
        }
        let session = self
            .store
            .connect_ai(new.provider, &new.address, new.paid_by, new.reach)?;
        self.store
            .set_ai_models(session, &models, self.gate.now())?;
        self.gate.set_key(session, new.key)?;
        // What the provider said to another key does not count.
        self.lists().remove(&session.connection);
        Ok(session.connection)
    }

    fn find(&self, place: &KeyPlace) -> Result<Option<AiConnection>, StoreError> {
        let all = self.store.ai_connections(self.gate.now())?;
        Ok(all.into_iter().find(|one| one.place() == *place))
    }

    /// Disconnects at once, and stops one that is being connected at the same place. The key is still stored: call
    /// `clean_up` next.
    pub fn disconnect(&self, id: Uuid) -> Result<(), StoreError> {
        let mut newest = self.newest.hold();
        self.store.disconnect_ai(id)?;
        if let Some(connection) = self.gate.connection(id)? {
            newest.stop(&connection.place());
        }
        self.gate.forget_key(id);
        Ok(())
    }

    /// Whether a key may still be stored that belongs to no connection. It does not ask the store of the system.
    pub fn has_left_key(&self) -> Result<bool, StoreError> {
        // One that is being connected is no left one.
        let newest = self.newest.hold();
        let left = self.store.left_ai_keys()?;
        Ok(left.iter().any(|(_, place)| !newest.has(place)))
    }

    /// Deletes the keys that belong to no connection, also those that an earlier start of the app left.
    pub fn clean_up(&self, secrets: &dyn Secrets) -> Result<(), ConnectError> {
        let mut result = Ok(());
        for (id, place) in self.store.left_ai_keys()? {
            // Without a place nothing was stored.
            let deleted = secret_of(&place).map_or(Ok(()), |secret| secrets.delete(&secret));
            match deleted {
                Ok(()) => self.store.forget_ai_key(id)?,
                Err(error) => result = Err(error.into()),
            }
        }
        result
    }

    /// Whether the gate can ask this one without reading its key from the store of the system first.
    pub fn is_open(&self, id: Uuid) -> Result<bool, ConnectError> {
        let connection = self.known(id)?;
        if connection.paid_by == PaidBy::Nothing && self.gate.fetcher(&connection).is_none() {
            self.gate.set_key(connection.session(), None)?;
        }
        Ok(self.gate.fetcher(&connection).is_some())
    }

    /// Gives the gate the key, if it has none. It is read only once for each connection and start of the app, because
    /// each time can open a question of the system. After a refusal the connection waits for the user.
    pub fn open(&self, secrets: &dyn Secrets, id: Uuid) -> Result<(), ConnectError> {
        if self.is_open(id)? {
            return Ok(());
        }
        let connection = self.known(id)?;
        let session = connection.session();
        let key = match secret_of(&connection.place()).map_or(Ok(None), |place| secrets.get(&place))
        {
            Ok(Some(key)) => key,
            Ok(None) => {
                self.store.set_ai_state(session, ConnectionState::NoKey)?;
                return Err(ConnectError::NoKey);
            }
            Err(error) => {
                if error == SecretError::Denied {
                    self.store
                        .set_ai_state(session, ConnectionState::KeyLocked)?;
                }
                return Err(error.into());
            }
        };
        self.gate.set_key(session, Some(key))?;
        if matches!(
            connection.state,
            ConnectionState::NoKey | ConnectionState::KeyLocked
        ) {
            // That was all it waited for.
            self.store
                .set_ai_state(session, ConnectionState::Connected)?;
        }
        Ok(())
    }

    /// The user says "Try again", after `open`: whatever it waited for, one request may tell how it stands now.
    pub fn try_again(&self, id: Uuid) -> Result<(), ConnectError> {
        let session = self.known(id)?.session();
        self.store
            .set_ai_state(session, ConnectionState::Connected)?;
        Ok(self.gate.try_again(id)?)
    }

    /// One that was not disconnected.
    fn known(&self, id: Uuid) -> Result<AiConnection, ConnectError> {
        let connection = self.gate.connection(id)?;
        connection
            .filter(|one| one.state != ConnectionState::Disconnected)
            .ok_or(ConnectError::NotConnected)
    }

    /// Asks the provider for its models, unless that was just now. After an error the last list stays, and so does
    /// the choice of the user. To be called after `open`.
    pub async fn load_models(&self, id: Uuid) -> Result<(), ConnectError> {
        self.load_after(id, AGAIN).await
    }

    /// Whether this moment is at least so long ago. One in the future is of a wrong clock, and counts as old.
    fn is_older(&self, moment: Timestamp, than: Duration) -> bool {
        let age = Duration::try_from(self.gate.now().duration_since(moment));
        age.map_or(true, |age| age >= than)
    }

    fn lists(&self) -> MutexGuard<'_, HashMap<Uuid, Asked>> {
        self.lists.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn load_after(&self, id: Uuid, wait: Duration) -> Result<(), ConnectError> {
        let connection = blocking(|| self.known(id))?;
        let last = self.lists().entry(id).or_default().clone();
        // Those that come at the same time get the answer of the first.
        let mut last = last.lock().await;
        if let Some((at, answer)) = *last
            && !self.is_older(at, wait)
        {
            return Ok(answer?);
        }
        let fetcher = self.gate.fetcher(&connection).ok_or(ConnectError::NoKey)?;
        let answer = list(&fetcher, connection.provider).await;
        *last = Some((
            self.gate.now(),
            answer.as_ref().map(drop).map_err(|why| *why),
        ));
        let models = answer?;
        let session = connection.session();
        blocking(|| self.store.set_ai_models(session, &models, self.gate.now()))?;
        Ok(())
    }

    /// Asks once a day whether a model that is gone, and that a job waits for, came back. It asks only where the key is
    /// known already, so the system never asks the user because of this. To be called now and then.
    pub async fn look_for_gone_models(&self) -> Result<(), ConnectError> {
        for job in JobKind::OF_FEATURES {
            let choice = blocking(|| self.store.ai_choice(job))?;
            let Some(choice) = choice.filter(|one| one.state == ChoiceState::ModelGone) else {
                continue;
            };
            let connection = blocking(|| self.gate.connection(choice.connection))?;
            let is_due = |one: &AiConnection| one.models_at.is_none_or(|at| self.is_older(at, DAY));
            if let Some(connection) = connection
                && connection.state == ConnectionState::Connected
                && is_due(&connection)
                && self.gate.fetcher(&connection).is_some()
            {
                // What fails is tried again after a day.
                let _ = self.load_after(connection.id, DAY).await;
            }
        }
        Ok(())
    }

    /// Sends one fixed sentence, and never an article. It costs what a small request costs, passes the gate like any
    /// other, and shows whether the model keeps to a schema. To be called after `open`.
    pub async fn test(&self, id: Uuid, model: &str, permit: Option<Permit>) -> Result<(), No> {
        let _one = self.testing.lock().await;
        blocking(|| {
            let connection = self.known(id).map_err(|error| match error {
                ConnectError::Store(error) => error.into(),
                _ => No::NeedsUser(Why::NotConnected),
            })?;
            // Only what the provider offers now.
            if !self.store.ai_models(id)?.iter().any(|one| one.id == model) {
                return Err(No::NeedsUser(Why::ModelGone));
            }
            let before = self.store.ai_choice(JobKind::Test)?;
            let model = ModelChoice::Named(model.to_owned());
            let session = connection.session();
            self.store
                .choose_ai(JobKind::Test, before.as_ref(), session, &model)?;
            Ok(())
        })?;
        self.gate.run::<Value>(&test_job(), permit).await.map(drop)
    }
}

static TEST: LazyLock<Schema> =
    LazyLock::new(|| Schema::Object(vec![("color", Schema::OneOf(vec!["red", "green", "blue"]))]));

fn test_job() -> Job<'static> {
    Job {
        kind: JobKind::Test,
        start: Start::ByUser,
        articles: vec![],
        payer: None,
        rules: Rules {
            version: 1,
            text: "This is a test. The sky is blue. Which color does the sentence before name?",
            topics: vec![],
        },
        schema: &TEST,
        max_input: 0,
        max_answer: 100,
        max_paid: 1,
        results: &NotKept,
    }
}

/// Asks for the models. Of an error only its meaning comes out of here.
async fn list(fetcher: &KeyFetcher, provider: Provider) -> Result<Vec<Model>, NoList> {
    let format = Format::from(provider);
    let answer = fetcher
        .list(format.models_path(), format.headers(), LIST)
        .await;
    match answer {
        Ok(KeyAnswer::Success(body)) => format.models(&body).map_err(|_| NoList::Unreadable),
        Ok(KeyAnswer::Error {
            status,
            body,
            should_retry,
            ..
        }) => Err(match format.error(status, &body, should_retry) {
            Fault::ModelGone => NoList::NotFound,
            Fault::KeyRefused => NoList::Refused(Why::KeyRefused),
            Fault::NotAllowed => NoList::Refused(Why::AccountNotAllowed),
            Fault::NoMoney { .. } => NoList::Refused(Why::NoMoney),
            Fault::Busy => NoList::Refused(Why::Busy),
            Fault::Unknown => NoList::Refused(Why::Down),
            _ => NoList::Refused(Why::Rejected),
        }),
        Err(KeyError::NotSent(error) | KeyError::Unknown(error)) => Err(NoList::Fetch(error)),
        Err(KeyError::Moved) => Err(NoList::Moved),
        // Our own paths never do this.
        Err(KeyError::OutsideAddress) => Err(NoList::NotFound),
    }
}
