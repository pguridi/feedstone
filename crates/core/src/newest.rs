//! Which attempt to connect counts, when the user begins another one or disconnects while the system asks for something.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex, MutexGuard, PoisonError};

use uuid::Uuid;

/// The attempt that the user agreed to last, for each place, while it is being made.
pub(crate) struct Newest<P>(Mutex<HashMap<P, Uuid>>);

impl<P> Default for Newest<P> {
    fn default() -> Self {
        Newest(Mutex::default())
    }
}

impl<P: Eq + Hash> Newest<P> {
    /// From now on no earlier one for this place counts.
    pub fn begin(&self, place: P) -> Uuid {
        let id = Uuid::now_v7();
        self.hold().0.insert(place, id);
        id
    }

    /// It was made, or failed. A newer one goes on.
    pub fn end(&self, place: &P, id: Uuid) {
        let mut held = self.hold();
        if held.is(place, id) {
            held.stop(place);
        }
    }

    /// While the result lives, nothing begins or ends.
    pub fn hold(&self) -> Held<'_, P> {
        // A panic elsewhere left it whole: each change is one step.
        Held(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

pub(crate) struct Held<'a, P>(MutexGuard<'a, HashMap<P, Uuid>>);

impl<P: Eq + Hash> Held<'_, P> {
    pub fn is(&self, place: &P, id: Uuid) -> bool {
        self.0.get(place) == Some(&id)
    }

    pub fn has(&self, place: &P) -> bool {
        self.0.contains_key(place)
    }

    /// The one that is being made for this place does not count any more.
    pub fn stop(&mut self, place: &P) {
        self.0.remove(place);
    }
}
