//! The commands for the sync server: connecting it, disconnecting it, and how it stands.
//!
//! The password comes in here once. No answer, error or event has it.

use std::sync::Arc;

use feedstone_core::{
    fetch::{ServerError, server_address},
    pipeline::PipelineError,
    secrets::{SecretError, Secrets},
    store::{self, Stop},
    sync::{
        connect::{ConnectError, NewLogin, better_address},
        protocol::Kind,
    },
};
use tauri::async_runtime::{spawn, spawn_blocking};

use crate::{
    api::{
        Connecting, ErrorCode, ServerKind, SyncError, SyncProblem, SyncServer, SyncStatus, Waits,
    },
    backend::Backend,
    dialogs::Question,
    secrets::Entered,
};

impl Backend {
    pub fn sync_status(&self) -> Result<SyncStatus, SyncError> {
        let status = self.sync.status()?;
        let server = status.server.map(|server| {
            let waits = server.waits().map(|waits| match waits {
                store::Waits::Stopped(Stop::NoPassword) => Waits::NoPassword,
                store::Waits::Stopped(Stop::NoAccess) => Waits::NoAccess,
                store::Waits::Stopped(Stop::Refused) => Waits::Refused,
                store::Waits::OtherKind(_) => Waits::OtherKind,
            });
            SyncServer {
                kind: match server.kind {
                    Kind::FreshRss => ServerKind::Freshrss,
                    Kind::Miniflux => ServerKind::Miniflux,
                },
                address: server.address.into(),
                name: server.name,
                waits,
            }
        });
        Ok(SyncStatus {
            server,
            password_left: status.has_left_password,
        })
    }

    /// Connects a server after the user agreed in a dialog of the system. Until they do, nobody gets the
    /// password, and the server before stays. `None` when they refuse, or connect or disconnect again
    /// before this one is done.
    pub async fn connect_server(
        self: &Arc<Self>,
        address: &str,
        name: &str,
        Entered(password): Entered,
    ) -> Result<Option<Connecting>, SyncError> {
        let password = password.ok_or(SyncProblem::WrongLogin)?;
        let address = server_address(address).map_err(ServerError::from)?;
        let is_home = self.fetcher.private_host(&address).await.is_some();
        let login = NewLogin::new(address.clone(), name, password, is_home)?;

        let question = Question::ConnectServer {
            address: address.to_string(),
            is_encrypted: address.scheme() == "https",
        };
        if !self.agrees(question).await? {
            return Ok(None);
        }
        let tried = match self.sync.try_login(login).await {
            Ok(tried) => tried,
            Err(error) => {
                let better = better_address(&address, &error).map(|place| Connecting::Suggestion {
                    address: place.into(),
                });
                return better.map(Some).ok_or(error.into());
            }
        };
        let sync = self.sync.clone();
        let kept = self.secrets.run(move |secrets| sync.keep(secrets, tried));
        match kept.await {
            Ok(()) => Ok(Some(Connecting::Connected)),
            Err(ConnectError::Superseded) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The server is forgotten at once, and then its password is deleted, which can take long when macOS
    /// asks. After an error `password_left` says that it may still be there, and another call tries again. Right
    /// after a refusal it does not, because a script could make macOS ask again and again.
    pub async fn disconnect_server(self: &Arc<Self>) -> Result<(), SyncError> {
        let sync = self.sync.clone();
        let forgotten = spawn_blocking(move || sync.disconnect()).await;
        forgotten.map_err(|_| ErrorCode::Unknown)??;
        self.delete_left_passwords().await
    }

    async fn delete_left_passwords(self: &Arc<Self>) -> Result<(), SyncError> {
        let (sync, cleaning) = (self.sync.clone(), self.sync.clone());
        let has_left = move || Ok(sync.has_left_password()?);
        let clean_up = move |secrets: &dyn Secrets| Ok(cleaning.clean_up(secrets)?);
        self.delete_left(has_left, clean_up).await
    }

    /// Deletes what belongs to no connection any more, if there is something: otherwise the store of the system is
    /// not touched. After a refusal it rests, for the sync and the AI together.
    pub(crate) async fn delete_left<E: From<ErrorCode> + From<SecretError> + Send + 'static>(
        self: &Arc<Self>,
        has_left: impl FnOnce() -> Result<bool, E> + Send + 'static,
        clean_up: impl FnOnce(&dyn Secrets) -> Result<(), E> + Send + 'static,
    ) -> Result<(), E> {
        // One that panicked is tried like one that is left.
        if !spawn_blocking(has_left).await.unwrap_or(Ok(true))? {
            return Ok(());
        }
        let this = self.clone();
        // Inside `run`, so that those that were begun before a refusal rest too.
        let deleted = self.secrets.run(move |secrets| {
            let clean_up = || clean_up(secrets);
            this.touching_secrets.ask(clean_up, Result::is_err)?
        });
        deleted.await
    }

    /// Deletes the passwords and keys that an earlier start of the app could not delete.
    pub fn clean_up_secrets(self: &Arc<Self>) {
        let this = self.clone();
        // What fails is tried again at the next start.
        spawn(async move {
            let _ = this.delete_left_passwords().await;
            let _ = this.delete_left_ai_keys().await;
        });
    }
}

impl From<ServerError> for SyncError {
    fn from(error: ServerError) -> Self {
        let code = match error {
            ServerError::BadAddress => ErrorCode::InvalidLink,
            ServerError::Status { status: 404, .. } => ErrorCode::NotFound,
            ServerError::Status { .. } => ErrorCode::Server,
            ServerError::DayLimit => ErrorCode::TooLarge,
            ServerError::Fetch(error) => PipelineError::from(error).into(),
            ServerError::OutsideAddress | ServerError::NoToken(_) => ErrorCode::Unknown,
            ServerError::NeedsHttps => return SyncProblem::NeedsHttps.into(),
            ServerError::Refused => return SyncProblem::WrongLogin.into(),
            ServerError::Moved(_) => return SyncProblem::Moved.into(),
            ServerError::Unreadable | ServerError::OtherKind(_) => {
                return SyncProblem::UnknownServer.into();
            }
        };
        code.into()
    }
}

impl From<SecretError> for SyncError {
    fn from(error: SecretError) -> Self {
        match error {
            SecretError::Denied => SyncProblem::NoAccess.into(),
            SecretError::Unavailable => SyncProblem::NoSecretStore.into(),
        }
    }
}

impl From<ConnectError> for SyncError {
    fn from(error: ConnectError) -> Self {
        match error {
            ConnectError::Superseded => ErrorCode::Unknown.into(),
            ConnectError::Secrets(error) => error.into(),
            ConnectError::Store(error) => error.into(),
        }
    }
}
