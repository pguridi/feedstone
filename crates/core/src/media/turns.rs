//! Whose turn it is to ask the server, and to take memory for an answer.

use std::collections::BTreeSet;
use std::pin::pin;
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;
use tokio::sync::futures::Notified;

use super::lock;

/// How many requests run at a time, also while a file takes the place of another.
const MAX_REQUESTS: usize = 2;
/// How long all longer answers together may be while they are made. The chunks that they wait with are
/// shared, and not counted.
const MAX_ANSWERS: u64 = 64 << 20;
/// Up to this length an answer does not wait for memory. The player reads so little after a jump, and must
/// not wait for long reads that it gave up.
const SHORT_ANSWER: u64 = 1 << 20;

/// The newest read goes first: the player does not say when it gave up an older one.
#[derive(Default)]
pub(super) struct Turns {
    state: Mutex<State>,
    /// Told when somebody who waits may have a turn now, or finds what another one loads.
    changed: Notify,
}

#[derive(Default)]
struct State {
    running: usize,
    is_reading_ahead: bool,
    /// The numbers of the reads that wait. Each waits for one chunk at a time.
    waiting: BTreeSet<u64>,
    /// The bytes of all longer answers that are made.
    answers: u64,
    /// The reads that wait for memory.
    hungry: BTreeSet<u64>,
    /// How many reads there were.
    reads: u64,
}

impl Turns {
    /// The number of a new read.
    pub fn next_read(&self) -> u64 {
        let mut state = lock(&self.state);
        state.reads += 1;
        state.reads
    }

    pub fn wait(self: &Arc<Self>, read: u64) -> Place {
        lock(&self.state).waiting.insert(read);
        Place {
            turns: self.clone(),
            read,
        }
    }

    /// Waits until there is memory for an answer, which must be smaller than all together. A short one
    /// takes none.
    pub async fn memory(self: &Arc<Self>, read: u64, bytes: u64) -> Memory {
        let mut memory = Memory {
            turns: self.clone(),
            read,
            bytes: 0,
        };
        if bytes <= SHORT_ANSWER {
            return memory;
        }
        lock(&self.state).hungry.insert(read);
        loop {
            let mut changed = pin!(self.changed());
            changed.as_mut().enable();
            {
                let mut state = lock(&self.state);
                if state.hungry.last() == Some(&read) && state.answers + bytes <= MAX_ANSWERS {
                    state.hungry.remove(&read);
                    state.answers += bytes;
                    memory.bytes = bytes;
                    let is_next = !state.hungry.is_empty();
                    drop(state);
                    // There may be enough for another one.
                    if is_next {
                        self.changed.notify_waiters();
                    }
                    return memory;
                }
            }
            changed.await;
        }
    }

    /// A turn for what nobody waits for yet, if there is room and nobody waits.
    pub fn ahead(self: &Arc<Self>) -> Option<Turn> {
        let mut state = lock(&self.state);
        let is_free =
            state.running < MAX_REQUESTS && !state.is_reading_ahead && state.waiting.is_empty();
        is_free.then(|| {
            state.running += 1;
            state.is_reading_ahead = true;
            self.turn(true)
        })
    }

    pub fn changed(&self) -> Notified<'_> {
        self.changed.notified()
    }

    fn turn(self: &Arc<Self>, is_ahead: bool) -> Turn {
        Turn {
            turns: self.clone(),
            is_ahead,
        }
    }
}

/// A place in the line. Leaves it when it is dropped.
pub(super) struct Place {
    turns: Arc<Turns>,
    read: u64,
}

impl Place {
    pub fn start(&self) -> Option<Turn> {
        let mut state = lock(&self.turns.state);
        let is_next = state.running < MAX_REQUESTS && state.waiting.last() == Some(&self.read);
        is_next.then(|| {
            state.running += 1;
            self.turns.turn(false)
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut state = lock(&self.turns.state);
        let was_next = state.waiting.last() == Some(&self.read);
        state.waiting.remove(&self.read);
        drop(state);
        // Nobody waits for one that was not.
        if was_next {
            self.turns.changed.notify_waiters();
        }
    }
}

/// Holds the memory of an answer, or a place in the line for it, until it is dropped.
pub(super) struct Memory {
    turns: Arc<Turns>,
    read: u64,
    bytes: u64,
}

impl Drop for Memory {
    fn drop(&mut self) {
        let mut state = lock(&self.turns.state);
        state.answers -= self.bytes;
        state.hungry.remove(&self.read);
        let is_next = !state.hungry.is_empty();
        drop(state);
        if is_next {
            self.turns.changed.notify_waiters();
        }
    }
}

/// Holds a request until it is dropped.
pub(super) struct Turn {
    turns: Arc<Turns>,
    is_ahead: bool,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut state = lock(&self.turns.state);
        state.running -= 1;
        state.is_reading_ahead &= !self.is_ahead;
        drop(state);
        self.turns.changed.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[tokio::test]
    async fn memory_goes_to_the_newest_read_that_waits() {
        let turns = Arc::new(Turns::default());
        let full = turns.memory(1, MAX_ANSWERS).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let wait = |read| {
            let (turns, order) = (turns.clone(), order.clone());
            tokio::spawn(async move {
                let _memory = turns.memory(read, MAX_ANSWERS).await;
                order.lock().unwrap().push(read);
            })
        };
        let given_up = wait(5);
        let waiting = [wait(3), wait(4), wait(2)];
        tokio::task::yield_now().await;
        given_up.abort();
        assert!(given_up.await.is_err());
        assert!(order.lock().unwrap().is_empty());
        drop(full);
        for read in waiting {
            read.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), [4, 3, 2]);
        assert_eq!(lock(&turns.state).answers, 0);
    }
}
