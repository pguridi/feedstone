//! Connects the sync server and disconnects it, and lets a sync ask it.
//!
//! Its password is in the store of the system, and all else is in the database. Two rules keep them together,
//! wherever the app ends. A place is noted before a password is stored there, so one that belongs to no
//! server is found and deleted. And a server is connected only after its password was stored.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use url::Url;
use uuid::Uuid;

use super::protocol::{Kind, Request};
use crate::fetch::{Account, ServerError, ServerFetcher};
use crate::opml::web_address;
use crate::pipeline::blocking;
use crate::secrets::{Secret, SecretError, SecretId, SecretKind, Secrets};
use crate::store::{NewServer, Server, Stop, Store, StoreError};

/// The longest address, in bytes, so that a question can show it whole.
const MAX_ADDRESS: usize = 500;
/// Where FreshRSS answers, below the address of its site.
const FRESHRSS: &str = "/api/greader.php";

/// Reads the address of a server as the user types it. A slash at the end makes no other address. What it
/// must not have, such as a login, [`NewLogin::new`] checks.
pub fn server_address(text: &str) -> Result<Url, ServerError> {
    let mut address: Url = web_address(text).ok_or(ServerError::BadAddress)?;
    let path = address.path().trim_end_matches('/').to_owned();
    address.set_path(&path);
    let is_short = address.as_str().len() <= MAX_ADDRESS;
    is_short.then_some(address).ok_or(ServerError::BadAddress)
}

/// Where the server may be instead, after a login at `address` failed like this. The user has to confirm it
/// like any other address.
pub fn better_address(address: &Url, error: &ServerError) -> Option<Url> {
    match error {
        ServerError::Status { status: 404, .. } => below_the_site(address),
        ServerError::Moved(place) => place.clone(),
        _ => None,
    }
}

/// The address below this one where FreshRSS would answer. `None` when this is one already.
fn below_the_site(address: &Url) -> Option<Url> {
    let path = address.path().trim_end_matches('/');
    let is_there = path.ends_with(FRESHRSS);
    let mut below = address.clone();
    below.set_path(&format!("{path}{FRESHRSS}"));
    (!is_there).then_some(below)
}

/// A login that the user typed. It has no `Debug`, because it holds the password.
pub struct NewLogin {
    address: Url,
    name: String,
    password: Secret,
    place: SecretId,
    is_home: bool,
    fetcher: ServerFetcher,
}

impl NewLogin {
    /// Checks all that can be checked before the user is asked. It asks nobody. `address` is one of
    /// [`server_address`], and `is_home` says whether it leads to a private network.
    pub fn new(
        address: Url,
        name: &str,
        password: Secret,
        is_home: bool,
    ) -> Result<NewLogin, ServerError> {
        let name = name.trim().to_owned();
        let place = place_of(address.as_str(), &name).filter(|_| !name.is_empty());
        let account = Account {
            name: name.clone(),
            password: password.reveal().to_owned(),
        };
        Ok(NewLogin {
            fetcher: ServerFetcher::new(address.clone(), is_home, account)?,
            // No server would take such a name.
            place: place.ok_or(ServerError::Refused)?,
            address,
            name,
            password,
            is_home,
        })
    }
}

/// An address has no space, so two places never look the same.
fn place_of(address: &str, name: &str) -> Option<SecretId> {
    SecretId::new(SecretKind::SyncServer, format!("{address} {name}"))
}

/// A login that worked, and that is not stored yet.
pub struct Tried {
    id: Uuid,
    kind: Kind,
    login: NewLogin,
}

/// Why a login that worked made no connection.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// The user connected again or disconnected meanwhile, and that counts.
    #[error("the user did something else since")]
    Superseded,
    #[error(transparent)]
    Secrets(#[from] SecretError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Why a sync gets no answer.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    /// There is no server, or not the one any more that this sync began with.
    #[error("not connected")]
    NotConnected,
    /// Nothing is asked until the user acts. The store knows why.
    #[error("waits for the user")]
    Stopped,
    /// The user has not chosen yet what the first sync does.
    #[error("the first sync is not chosen")]
    NotChosen,
    #[error(transparent)]
    Server(#[from] ServerError),
    #[error(transparent)]
    Secrets(#[from] SecretError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// What the user can know about the connection.
pub struct Status {
    pub server: Option<Server>,
    /// Whether a password may still be stored that belongs to no server.
    pub has_left_password: bool,
}

/// The connection to the one sync server. What takes a `&dyn Secrets` may wait for minutes, and each such call
/// must end before the next one begins.
pub struct Connections {
    store: Arc<Store>,
    /// The one that the user agreed to last, while it is being made.
    newest: Mutex<Option<Uuid>>,
    /// It lives as long as the connection, because it counts the bytes of a day.
    fetcher: Mutex<Option<Session>>,
}

impl Connections {
    pub fn new(store: Arc<Store>) -> Connections {
        Connections {
            store,
            newest: Mutex::default(),
            fetcher: Mutex::default(),
        }
    }

    pub fn status(&self) -> Result<Status, StoreError> {
        // While one is being made, its password is no left one.
        let is_busy = lock(&self.newest).is_some();
        Ok(Status {
            server: self.store.server()?,
            has_left_password: !is_busy && self.has_left_password()?,
        })
    }

    /// Logs in. Only after the user agreed: from now on this is the only one that can be connected, and
    /// the server gets the password. A server that is connected stays until `keep`.
    pub async fn try_login(&self, login: NewLogin) -> Result<Tried, ServerError> {
        let id = Uuid::now_v7();
        *lock(&self.newest) = Some(id);
        match login.fetcher.log_in().await {
            Ok(kind) => Ok(Tried { id, kind, login }),
            Err(error) => {
                lock(&self.newest).take_if(|newest| *newest == id);
                Err(error)
            }
        }
    }

    /// Stores the password and connects the server, in the place of the one before.
    pub fn keep(&self, secrets: &dyn Secrets, tried: Tried) -> Result<(), ConnectError> {
        let id = tried.id;
        let kept = self.store_login(secrets, tried);
        lock(&self.newest).take_if(|newest| *newest == id);
        if !matches!(kept, Err(ConnectError::Secrets(_))) {
            // That of the server before, or this one. If it fails, it is tried again at the next start. A
            // store that has just refused is not asked again, because each time can open a question.
            let _ = self.clean_up(secrets);
        }
        kept
    }

    fn store_login(&self, secrets: &dyn Secrets, tried: Tried) -> Result<(), ConnectError> {
        let Tried { id, kind, login } = tried;
        {
            let _newest = self.newest_is(id)?;
            self.store.expect_password(&login.address, &login.name)?;
        }
        // Nothing is locked here, so the user can disconnect while the system asks them.
        secrets.set(&login.place, &login.password)?;
        // Also when another one is newer now, which may still fail.
        self.store
            .accept_password(id, &login.address, &login.name)?;
        let _newest = self.newest_is(id)?;
        self.store.connect_server(&NewServer {
            id,
            kind,
            address: &login.address,
            name: &login.name,
            is_home: login.is_home,
        })?;
        // It is logged in already.
        *lock(&self.fetcher) = Some(Session {
            id,
            kind,
            fetcher: Arc::new(login.fetcher),
            store: self.store.clone(),
        });
        Ok(())
    }

    /// While the result lives, this stays the newest one.
    fn newest_is(&self, id: Uuid) -> Result<MutexGuard<'_, Option<Uuid>>, ConnectError> {
        let newest = lock(&self.newest);
        match *newest == Some(id) {
            true => Ok(newest),
            false => Err(ConnectError::Superseded),
        }
    }

    /// Forgets the server at once, and stops one that is being connected. The password is still there: call
    /// `clean_up` next.
    pub fn disconnect(&self) -> Result<(), StoreError> {
        let mut newest = lock(&self.newest);
        self.store.disconnect_server()?;
        *newest = None;
        *lock(&self.fetcher) = None;
        Ok(())
    }

    /// Whether `clean_up` has something to do. It does not ask the store of the system.
    pub fn has_left_password(&self) -> Result<bool, StoreError> {
        Ok(!self.store.left_passwords()?.is_empty())
    }

    /// Deletes the passwords that belong to no server, also those that an earlier start of the app left.
    pub fn clean_up(&self, secrets: &dyn Secrets) -> Result<(), ConnectError> {
        let mut result = Ok(());
        for (address, name) in self.store.left_passwords()? {
            // Without a place nothing was stored.
            let deleted = place_of(&address, &name).map_or(Ok(()), |place| secrets.delete(&place));
            match deleted {
                Ok(()) => self.store.forget_password(&address, &name)?,
                Err(error) => result = Err(error.into()),
            }
        }
        result
    }

    /// What a sync asks the server with. It asks nobody itself. The password is read only once for each
    /// connection and start of the app, because each time can open a question of the system.
    pub fn open(&self, secrets: &dyn Secrets) -> Result<Session, SyncError> {
        let server = self.store.server()?.ok_or(SyncError::NotConnected)?;
        match server.waits() {
            Some(_) => Err(SyncError::Stopped),
            None if server.needs_choice => Err(SyncError::NotChosen),
            None => self.session(secrets, server),
        }
    }

    /// Like `open`, for the choice of the first sync. It asks also when another program answers there now, and
    /// as that one, because this choice is how the user goes on with it.
    pub fn open_to_choose(&self, secrets: &dyn Secrets) -> Result<Session, SyncError> {
        let mut server = self.store.server()?.ok_or(SyncError::NotConnected)?;
        if server.stopped.is_some() {
            return Err(SyncError::Stopped);
        }
        server.kind = server.new_kind.unwrap_or(server.kind);
        self.session(secrets, server)
    }

    fn session(&self, secrets: &dyn Secrets, server: Server) -> Result<Session, SyncError> {
        let known = lock(&self.fetcher).clone();
        let known = known.filter(|known| known.id == server.id && known.kind == server.kind);
        if let Some(known) = known {
            return Ok(known);
        }
        let place = place_of(server.address.as_str(), &server.name);
        let password = match place.map_or(Ok(None), |place| secrets.get(&place)) {
            Ok(Some(password)) => password,
            Ok(None) => {
                self.store.stop_server(server.id, Stop::NoPassword)?;
                return Err(SyncError::Stopped);
            }
            Err(SecretError::Denied) => {
                self.store.stop_server(server.id, Stop::NoAccess)?;
                return Err(SyncError::Stopped);
            }
            Err(error) => return Err(error.into()),
        };
        let account = Account {
            name: server.name,
            password: password.reveal().to_owned(),
        };
        let fetcher = ServerFetcher::new(server.address, server.is_home, account)?;
        let session = Session {
            id: server.id,
            kind: server.kind,
            fetcher: Arc::new(fetcher.of_kind(server.kind)),
            store: self.store.clone(),
        };
        let mut kept = lock(&self.fetcher);
        // The user may have disconnected while the system asked.
        session.is_current()?;
        *kept = Some(session.clone());
        Ok(session)
    }
}

/// Asks the server for a sync. It has no `Debug`, because it holds the login.
#[derive(Clone)]
pub struct Session {
    /// The `Server::id` with which it began.
    pub id: Uuid,
    pub kind: Kind,
    fetcher: Arc<ServerFetcher>,
    pub(super) store: Arc<Store>,
}

impl Session {
    /// To be called once at the start of each sync, which then may log in once.
    pub async fn start_sync(&self) {
        self.fetcher.start_sync().await;
    }

    /// Like `ServerFetcher::ask`, but once the user disconnected or connected again, nothing is asked any more
    /// and no answer counts. Whoever writes what it says still has to compare `Server::id` in the same
    /// transaction. That the login was refused, or that another program answers, is stored, so that nothing is
    /// asked until the user acts, also after a restart.
    pub async fn ask(&self, request: &Request) -> Result<String, SyncError> {
        blocking(|| self.is_current())?;
        let answer = self.fetcher.ask(request).await;
        blocking(|| match &answer {
            Err(ServerError::Refused) => self.store.stop_server(self.id, Stop::Refused),
            Err(ServerError::OtherKind(kind)) => self.store.note_other_kind(self.id, *kind),
            _ => Ok(()),
        })?;
        // The user may have acted while the server answered.
        blocking(|| self.is_current())?;
        Ok(answer?)
    }

    fn is_current(&self) -> Result<(), SyncError> {
        let server = self.store.server()?;
        let is_current = server.is_some_and(|server| server.id == self.id);
        is_current.then_some(()).ok_or(SyncError::NotConnected)
    }
}

/// A panic elsewhere left the value whole: each change is one step.
fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::Weak;

    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::secrets::InMemory;
    use crate::test_folder::TestFolder;

    async fn connect(connections: &Connections, secrets: &InMemory, server: &MockServer) {
        for (at, body) in [
            ("/accounts/ClientLogin", "LSID=null\nAuth=a"),
            ("/reader/api/0/token", "t"),
        ] {
            let answer = ResponseTemplate::new(200).set_body_string(body);
            Mock::given(path(at))
                .respond_with(answer)
                .mount(server)
                .await;
        }
        let address = server_address(&server.uri()).unwrap();
        let password = Secret::new("made up").unwrap();
        let login = NewLogin::new(address, "alice", password, true).unwrap();
        let tried = connections.try_login(login).await.unwrap();
        connections.keep(secrets, tried).unwrap();
    }

    fn fetcher(connections: &Connections, secrets: &InMemory) -> Weak<ServerFetcher> {
        Arc::downgrade(&connections.open_to_choose(secrets).unwrap().fetcher)
    }

    /// It knows the password and the tokens.
    #[tokio::test]
    async fn no_fetcher_with_a_login_stays_after_disconnecting() {
        let folder = TestFolder::new();
        let store = Arc::new(Store::open(&folder.join("test.db")).unwrap());
        let secrets = InMemory::default();
        let connections = Connections::new(store.clone());
        let (first, second) = (MockServer::start().await, MockServer::start().await);
        connect(&connections, &secrets, &first).await;
        let of_first = fetcher(&connections, &secrets);
        assert!(of_first.upgrade().is_some());
        connect(&connections, &secrets, &second).await;
        assert!(of_first.upgrade().is_none(), "another server");

        let of_second = fetcher(&connections, &secrets);
        connections.disconnect().unwrap();
        assert!(of_second.upgrade().is_none());

        // One that was made after a start of the app, and that a sync still uses.
        connect(&connections, &secrets, &second).await;
        let connections = Connections::new(store);
        let running = connections.open_to_choose(&secrets).unwrap();
        let made = fetcher(&connections, &secrets);
        connections.disconnect().unwrap();
        drop(running);
        assert!(made.upgrade().is_none());
    }
}
