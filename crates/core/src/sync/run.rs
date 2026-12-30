//! What a sync does, step by step: first the feeds, then what is read and saved in them.
//!
//! Nothing here runs by itself. Between any two steps the user can disconnect, connect again, or change a feed, so
//! each step reads anew what is stored, and compares the connection in the transaction that writes.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use tokio::time::Instant;
use uuid::Uuid;

use super::connect::{Session, SyncError};
use super::protocol::{
    CHANGES_AT_ONCE, Feeds, ItemId, Items, Kind, Lists, Mark, add_feed, categories,
    category_for_the_rest, feeds, items, read_feeds, set_mark,
};
use crate::fetch::{FetchError, ServerError};
use crate::pipeline::blocking;
use crate::store::{Comparison, FirstChoice, ListTaken, Taken, ToMark};

/// After this time a sync sends no other feed. The server loads each before it answers, and the rest of the sync
/// waits.
const SENDING: Duration = Duration::from_secs(5 * 60);
/// How many feeds one sync sends, and how many may get no answer in time.
const MAX_SENT: usize = 50;
const MAX_SILENT: usize = 3;
/// How many groups of changes may fail in one sync. One bad article in a full group needs 16.
const MAX_FAILED: usize = 100;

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

/// What a sync of the marks did. What stands here was done, also when it ended with an error.
#[derive(Debug)]
pub struct MarkSync {
    /// How often a mark of a story changed here.
    pub taken: usize,
    /// How many changes were sent. Only the next sync tells whether they arrived.
    pub sent: usize,
    /// Whether another sync finds more right away.
    pub is_more: bool,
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

    /// "Nothing was restored, go on", after an error `NotChosen` of a sync: see `Store::trust_server`.
    pub async fn trust(&self) -> Result<Taken, SyncError> {
        self.start_sync().await;
        let feeds = self.list().await?;
        let taken = blocking(|| self.store.trust_server(self.id, self.kind, &feeds))?;
        taken.ok_or(SyncError::NotConnected)
    }

    /// Sends what the user read and saved here, and takes in what changed on the server. Call `sync_feeds` before, in
    /// the same sync.
    pub async fn sync_marks(&self) -> MarkSync {
        let mut done = MarkSync {
            taken: 0,
            sent: 0,
            is_more: false,
            ended: Ok(()),
        };
        done.ended = self.do_sync_marks(&mut done).await;
        done
    }

    async fn do_sync_marks(&self, done: &mut MarkSync) -> Result<(), SyncError> {
        let gone = SyncError::NotConnected;
        let aside = blocking(|| self.store.begin_marks(self.id))?.ok_or(gone)?;
        let mut lists = Lists::new(aside);
        while let Some(request) = lists.request() {
            let answer = self.ask(&request).await?;
            blocking(|| lists.add(&answer)).map_err(ServerError::from)?;
        }
        self.check().await?;

        // First what waits here, so that nothing of the server comes over it.
        let mut sent = HashSet::new();
        let changes = blocking(|| self.store.items_of_changes(self.id))?;
        let changes = changes.ok_or(SyncError::NotConnected)?;
        done.is_more |= changes.is_more;
        self.exchange(&changes.ids, &lists, &mut sent, done).await?;
        let asked: HashSet<_> = changes.ids.into_iter().collect();
        let news = blocking(|| self.store.items_to_ask(self.id, &lists, &asked))?;
        let news = news.ok_or(SyncError::NotConnected)?;
        done.is_more |= news.is_more;
        self.exchange(&news.ids, &lists, &mut sent, done).await?;
        blocking(|| self.store.end_marks(self.id, &lists))?.ok_or(SyncError::NotConnected)
    }

    /// Whether this is still the server that was known: see `Store::is_as_known`.
    async fn check(&self) -> Result<(), SyncError> {
        let checks = blocking(|| self.store.to_check(self.id))?.ok_or(SyncError::NotConnected)?;
        if checks.is_empty() {
            return Ok(());
        }
        let ids: Vec<_> = checks.iter().map(|check| check.id).collect();
        // Their marks are not used.
        let answer = self.items(&ids, &Lists::default()).await?;
        match blocking(|| self.store.is_as_known(self.id, &checks, &answer))? {
            Some(true) => Ok(()),
            Some(false) => Err(SyncError::NotChosen),
            None => Err(SyncError::NotConnected),
        }
    }

    /// Asks for these articles, takes in what they say, and sends what the server does not have yet.
    async fn exchange(
        &self,
        ids: &[ItemId],
        lists: &Lists,
        sent: &mut HashSet<(Uuid, Mark)>,
        done: &mut MarkSync,
    ) -> Result<(), SyncError> {
        if ids.is_empty() {
            return Ok(());
        }
        let answer = self.items(ids, lists).await?;
        let taken = blocking(|| self.store.take_items(self.id, &answer, sent))?;
        let taken = taken.ok_or(SyncError::NotConnected)?;
        done.taken += taken.changed;
        self.send_marks(&taken.to_send, sent, done).await
    }

    async fn items(&self, ids: &[ItemId], lists: &Lists) -> Result<Items, SyncError> {
        let mut all = Items {
            found: HashMap::new(),
            gone: vec![],
        };
        for group in items(ids) {
            let answer = self.ask(&group.request).await?;
            let read = blocking(|| group.read(&answer, lists)).map_err(ServerError::from)?;
            all.found.extend(read.found);
            all.gone.extend(read.gone);
        }
        Ok(all)
    }

    /// A group that fails is split, so that one bad article holds up no other.
    async fn send_marks(
        &self,
        marks: &[ToMark],
        sent: &mut HashSet<(Uuid, Mark)>,
        done: &mut MarkSync,
    ) -> Result<(), SyncError> {
        let mut groups: Vec<Vec<ToMark>> = vec![];
        for mark in Mark::ALL {
            for is_set in [true, false] {
                let same = marks.iter().copied();
                let same = same.filter(|one| (one.mark, one.is_set) == (mark, is_set));
                let same: Vec<_> = same.collect();
                groups.extend(same.chunks(CHANGES_AT_ONCE).map(<[_]>::to_vec));
            }
        }
        let mut failed = 0;
        while let Some(mut group) = groups.pop() {
            let wanted = blocking(|| self.store.note_marks_sent(self.id, &group))?;
            let wanted: HashSet<_> = wanted.ok_or(SyncError::NotConnected)?.into_iter().collect();
            // The user has changed their mind about the others.
            group.retain(|one| wanted.contains(&one.id));
            let Some(first) = group.first() else {
                continue;
            };
            let ids: Vec<_> = group.iter().map(|one| one.id).collect();
            sent.extend(group.iter().map(|one| (one.article, one.mark)));
            for (_, request) in set_mark(&ids, first.mark, first.is_set) {
                match self.ask(&request).await {
                    Ok(_) => done.sent += group.len(),
                    Err(SyncError::Server(ServerError::Status { status, .. }))
                        if !ends_sending(status) =>
                    {
                        failed += 1;
                        if group.len() > 1 && failed < MAX_FAILED {
                            let (left, right) = group.split_at(group.len() / 2);
                            groups.extend([left.to_vec(), right.to_vec()]);
                        }
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    async fn list(&self) -> Result<Feeds, SyncError> {
        let answer = self.ask(&feeds()).await?;
        Ok(blocking(|| read_feeds(self.kind, &answer)).map_err(ServerError::from)?)
    }
}
