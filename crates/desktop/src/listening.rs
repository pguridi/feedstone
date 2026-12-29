//! How far the user is in an episode, between two times that it is saved. The page cannot save it when the
//! app ends: Cmd+Q and the end of the session leave no time to ask. So it tells each second, and this
//! writes the last one.

use std::sync::Mutex;

use feedstone_core::store::{Store, StoreError};
use tauri::{AppHandle, Manager, Runtime};
use uuid::Uuid;

use crate::backend::{backend, lock};

/// An article, and the seconds of its episode.
type Place = (Uuid, u32);

/// The place that is not in the store yet.
#[derive(Default)]
pub struct Noted(Mutex<Option<Place>>);

impl Noted {
    pub fn note(&self, place: Place) {
        *lock(&self.0) = Some(place);
    }

    /// Writes a place. While that waits for the store, the app can end, so it is noted first.
    pub fn save(&self, store: &Store, place: Place) -> Result<(), StoreError> {
        self.note(place);
        store.set_position(place.0, place.1)?;
        // Something newer may have come meanwhile.
        lock(&self.0).take_if(|noted| *noted == place);
        Ok(())
    }
}

/// Writes what was noted last. For the moment before the app ends, on the main thread.
pub fn write<R: Runtime>(app: &AppHandle<R>) {
    let noted = lock(&app.state::<Noted>().0).take();
    if let Some((article, seconds)) = noted
        && let Ok(backend) = backend(app)
    {
        let _ = backend.store.set_position(article, seconds);
    }
}
