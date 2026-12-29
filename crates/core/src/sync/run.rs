//! What a sync does, step by step. So far the feeds.
//!
//! Nothing here runs by itself. Between any two steps the user can disconnect, connect again, or change a feed, so
//! each step reads anew what is stored, and compares the connection in the transaction that writes.

use std::time::Duration;

use tokio::time::Instant;
use uuid::Uuid;

use super::connect::{Session, SyncError};
use super::protocol::{
    Feeds, Kind, add_feed, categories, category_for_the_rest, feeds, read_feeds,
};
use crate::fetch::{FetchError, ServerError};
use crate::pipeline::blocking;
use crate::store::{Comparison, FirstChoice, ListTaken, Taken};

/// After this time a sync sends no other feed. The server loads each before it answers, and the rest of the sync
/// waits.
const SENDING: Duration = Duration::from_secs(5 * 60);
/// How many feeds one sync sends, and how many may get no answer in time.
const MAX_SENT: usize = 50;
const MAX_SILENT: usize = 3;

/// What a sync of the feeds did. What stands here was done, also when it ended with an error.
#[derive(Debug)]
pub struct FeedSync {
    pub taken: Taken,
    /// How many of ours the server has since then.
    pub sent: usize,
    /// Whether some of ours could go right away with another sync.
    pub is_more_to_send: bool,
    pub ended: Result<(), SyncError>,
}

/// Whether the server wants to be left alone, or takes no token.
fn ends_sending(status: u16) -> bool {
    matches!(status, 401 | 429 | 503)
}

impl Session {
    /// What both sides have, for the screen on which the user chooses. It changes nothing on either.
    pub async fn compare_feeds(&self) -> Result<Comparison, SyncError> {
        self.start_sync().await;
        let feeds = self.list().await?;
        let seen = blocking(|| self.store.compare_server_feeds(self.id, self.kind, &feeds))?;
        seen.ok_or(SyncError::NotConnected)
    }

    /// Does what the user chose after looking at `compare_feeds`, and takes in the feeds of the server. `seen` is its
    /// `new`. Ours go there with the next `sync_feeds`. After an error nothing is chosen.
    pub async fn choose(&self, choice: FirstChoice, seen: usize) -> Result<Taken, SyncError> {
        self.start_sync().await;
        let feeds = self.list().await?;
        let taken = blocking(|| {
            self.store
                .choose_first_sync(self.id, self.kind, choice, seen, &feeds)
        })?;
        taken.ok_or(SyncError::NotConnected)
    }

    /// Takes in the new feeds of the server, and sends ours. Call `start_sync` before.
    pub async fn sync_feeds(&self) -> FeedSync {
        let mut done = FeedSync {
            taken: Taken::default(),
            sent: 0,
            is_more_to_send: false,
            ended: Ok(()),
        };
        done.ended = self.do_sync_feeds(&mut done).await;
        done
    }

    async fn do_sync_feeds(&self, done: &mut FeedSync) -> Result<(), SyncError> {
        done.taken = self.take().await?;
        let ours = blocking(|| self.store.feeds_to_send(self.id))?;
        if ours.is_empty() {
            return Ok(());
        }
        let sent = self.send(&ours).await;
        if matches!(sent, Err(SyncError::NotConnected | SyncError::Stopped)) {
            return sent;
        }
        // Only the list tells what arrived, whatever the answers said.
        let taken = self.take().await?;
        done.taken = Taken {
            added: done.taken.added + taken.added,
            ..taken
        };
        done.sent = blocking(|| self.store.count_sent(self.id, &ours))?;
        done.is_more_to_send = !blocking(|| self.store.feeds_to_send(self.id))?.is_empty();
        sent
    }

    /// Sends these one after the other. A feed that fails holds up no other.
    async fn send(&self, ours: &[Uuid]) -> Result<(), SyncError> {
        let for_the_rest = self.category_for_the_rest().await?;
        let end = Instant::now() + SENDING;
        let mut silent = 0;
        for feed in ours.iter().take(MAX_SENT) {
            if Instant::now() >= end {
                break;
            }
            // From here on it counts as sent, also after a crash.
            let Some(ours) = blocking(|| self.store.note_sending(self.id, *feed))? else {
                continue;
            };
            let Some(request) = add_feed(&ours.url, ours.folder.as_deref().or(for_the_rest)) else {
                continue;
            };
            match self.ask(&request).await {
                Ok(_) => {}
                Err(SyncError::Server(ServerError::Fetch(FetchError::Timeout))) => {
                    silent += 1;
                    if silent == MAX_SILENT {
                        break;
                    }
                }
                // It is about this feed, except when the server wants to be left alone or takes no token.
                Err(SyncError::Server(ServerError::Status { status, .. }))
                    if !ends_sending(status) =>
                {
                    // A clear no. After any other error the server may have the feed.
                    if (400..500).contains(&status) && status != 408 {
                        blocking(|| self.store.note_refused(self.id, *feed))?;
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// See the function of that name. A server that does not answer this question gets the feeds without a category.
    async fn category_for_the_rest(&self) -> Result<Option<&'static str>, SyncError> {
        if self.kind != Kind::Miniflux {
            return Ok(None);
        }
        match self.ask(&categories()).await {
            Ok(answer) => Ok(blocking(|| category_for_the_rest(self.kind, &answer))),
            Err(SyncError::Server(ServerError::Status { status, .. })) if !ends_sending(status) => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    async fn take(&self) -> Result<Taken, SyncError> {
        let feeds = self.list().await?;
        let taken = blocking(|| self.store.take_server_feeds(self.id, self.kind, &feeds))?;
        match taken {
            ListTaken::Taken(taken) => Ok(taken),
            ListTaken::Outdated => Err(SyncError::NotConnected),
            ListTaken::MustChoose => Err(SyncError::NotChosen),
        }
    }

    async fn list(&self) -> Result<Feeds, SyncError> {
        let answer = self.ask(&feeds()).await?;
        Ok(blocking(|| read_feeds(self.kind, &answer)).map_err(ServerError::from)?)
    }
}
