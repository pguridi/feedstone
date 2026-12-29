//! The commands for the sync server: connecting it, disconnecting it, how it stands, and what the user chooses and
//! answers about its feeds.
//!
//! The password comes in here once. No answer, error or event has it.

use std::sync::Arc;

use feedstone_core::{
    fetch::ServerError,
    pipeline::PipelineError,
    secrets::{Secret, SecretError, Secrets},
    store::{self, Stop},
    sync::{
        connect::{self, ConnectError, NewLogin, Session, better_address, server_address},
        protocol::Kind,
    },
};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use tauri::async_runtime::{spawn, spawn_blocking};
use uuid::Uuid;

use crate::{
    api::{
        Connecting, ErrorCode, FirstChoice, FirstSync, MaybeSame, ServerFeeds, ServerKind,
        SyncError, SyncProblem, SyncServer, SyncStatus, TakenFeeds, WaitingFeed, Waits,
    },
    backend::Backend,
    dialogs::Question,
};

/// A password from the UI. It has no `Debug`, and the error for something else does not repeat it.
pub struct Password(Option<Secret>);

impl<'de> Deserialize<'de> for Password {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer) {
            Ok(Value::String(text)) => Ok(Password(Secret::new(text))),
            _ => Err(serde::de::Error::custom("not a password")),
        }
    }
}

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
                needs_choice: server.needs_choice,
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
        Password(password): Password,
    ) -> Result<Option<Connecting>, SyncError> {
        let password = password.ok_or(SyncProblem::WrongLogin)?;
        let address = server_address(address)?;
        let is_home = self.fetcher.private_host(&address).await.is_some();
        let login = NewLogin::new(address.clone(), name, password, is_home)?;

        let question = Question::ConnectServer {
            address: address.to_string(),
            is_encrypted: address.scheme() == "https",
        };
        let agreed = self.ask(|_, dialogs| Ok(dialogs.confirm(question)?.then_some(())));
        if agreed.await?.is_none() {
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
            Ok(()) => {
                // The store took a password just now, so it can be asked to delete one too.
                self.deleting.end();
                Ok(Some(Connecting::Connected))
            }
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

    /// Asks the server for its feeds, and changes nothing on either side.
    pub async fn compare_server(&self) -> Result<FirstSync, SyncError> {
        let session = self.open_to_choose().await?;
        let seen = session.compare_feeds().await?;
        Ok(FirstSync {
            connection: session.id.to_string(),
            here: seen.here as u32,
            there: seen.there as u32,
            shared: seen.shared as u32,
            by_title: strings(&seen.by_title),
            new: seen.new as u32,
            to_send: strings(&seen.to_send),
            unanswered: strings(&seen.unanswered),
            left_out: seen.left_out as u32,
        })
    }

    /// Takes in the feeds of the server at once. Ours go there with the next sync.
    pub async fn choose_first_sync(
        self: &Arc<Self>,
        connection: &str,
        choice: FirstChoice,
        seen: u32,
    ) -> Result<TakenFeeds, SyncError> {
        let connection = parse_connection(connection)?;
        let session = self.open_to_choose().await?;
        if session.id != connection {
            return Err(SyncProblem::NotConnected.into());
        }
        let choice = match choice {
            FirstChoice::Both => store::FirstChoice::Both,
            FirstChoice::Take => store::FirstChoice::Take,
        };
        let taken = session.choose(choice, seen as usize).await?;
        if taken.added > 0 {
            self.wrote();
            self.fetch_new();
        }
        Ok(TakenFeeds {
            added: taken.added as u32,
            waiting: taken.waiting as u32,
        })
    }

    async fn open_to_choose(&self) -> Result<Session, SyncError> {
        let sync = self.sync.clone();
        let open = move |secrets: &dyn Secrets| Ok(sync.open_to_choose(secrets)?);
        self.secrets.run(open).await
    }

    pub fn server_feeds(&self) -> Result<Option<ServerFeeds>, SyncError> {
        let feeds = self.store.server_feeds()?;
        Ok(feeds.map(|feeds| {
            let waiting = feeds.waiting.into_iter().map(|feed| WaitingFeed {
                id: feed.id,
                host: feed.host,
            });
            let maybe_same = feeds.maybe_same.iter().map(|same| MaybeSame {
                feed: same.feed.to_string(),
                others: strings(&same.others),
            });
            ServerFeeds {
                connection: feeds.connection.to_string(),
                gone: strings(&feeds.gone),
                waiting: waiting.collect(),
                known_private: strings(&feeds.known_private),
                not_taken: strings(&feeds.not_taken),
                maybe_same: maybe_same.collect(),
                by_title: strings(&feeds.by_title),
            }
        }))
    }

    pub fn answer_gone_feeds(
        self: &Arc<Self>,
        connection: &str,
        ids: &[Uuid],
        remove: bool,
    ) -> Result<u32, SyncError> {
        let connection = parse_connection(connection)?;
        let count = self.change(|store| match remove {
            true => store.remove_gone_feeds(connection, ids),
            false => store.keep_gone_feeds(connection, ids),
        });
        answered(count?)
    }

    pub fn answer_new_feeds(
        &self,
        connection: &str,
        ids: &[String],
        let_in: bool,
    ) -> Result<u32, SyncError> {
        let connection = parse_connection(connection)?;
        answered(match let_in {
            true => self.store.let_feeds_in(connection, ids)?,
            false => self.store.leave_feeds_there(connection, ids)?,
        })
    }

    async fn delete_left_passwords(self: &Arc<Self>) -> Result<(), SyncError> {
        let sync = self.sync.clone();
        // One that panicked is tried like one that is left.
        let has_left = spawn_blocking(move || sync.has_left_password()).await;
        if !has_left.unwrap_or(Ok(true))? {
            return Ok(());
        }
        let this = self.clone();
        // Inside `run`, so that those that were begun before a refusal rest too.
        let deleted = self.secrets.run(move |secrets| {
            let clean_up = || this.sync.clean_up(secrets);
            Ok(this.deleting.ask(clean_up, Result::is_err)??)
        });
        deleted.await
    }

    /// Deletes a password that an earlier start of the app could not delete. Without one it does not touch
    /// the store of the system.
    pub fn clean_up_passwords(self: &Arc<Self>) {
        let this = self.clone();
        // What fails is tried again at the next start.
        spawn(async move { this.delete_left_passwords().await });
    }
}

fn strings(ids: &[Uuid]) -> Vec<String> {
    ids.iter().map(Uuid::to_string).collect()
}

fn parse_connection(id: &str) -> Result<Uuid, SyncProblem> {
    id.parse().map_err(|_| SyncProblem::NotConnected)
}

fn answered(count: Option<usize>) -> Result<u32, SyncError> {
    let count = count.ok_or(SyncProblem::NotConnected)?;
    Ok(count as u32)
}

impl From<connect::SyncError> for SyncError {
    fn from(error: connect::SyncError) -> Self {
        match error {
            connect::SyncError::NotConnected => SyncProblem::NotConnected.into(),
            connect::SyncError::Stopped | connect::SyncError::NotChosen => {
                SyncProblem::Waits.into()
            }
            connect::SyncError::Server(error) => error.into(),
            connect::SyncError::Secrets(error) => error.into(),
            connect::SyncError::Store(error) => error.into(),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Tauri shows the error of an argument to the page.
    #[test]
    fn what_is_no_password_is_not_repeated() {
        for wrong in [r#"["hunter2"]"#, r#"{"hunter2":1}"#, "4242", "null", "true"] {
            let error = serde_json::from_str::<Password>(wrong).err().unwrap();
            let error = error.to_string();
            assert!(
                !error.contains("hunter2") && !error.contains("4242"),
                "{error}"
            );
        }
        let empty: Password = serde_json::from_str("\"\"").ok().unwrap();
        assert!(empty.0.is_none());
        let good: Password = serde_json::from_str("\"hunter2\"").ok().unwrap();
        assert_eq!(good.0.unwrap().reveal(), "hunter2");
    }
}
