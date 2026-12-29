//! How far the user is in an episode, between two times that it is saved. The page cannot save it when the
//! app ends: Cmd+Q and the end of the session leave no time to ask. So it tells each second, and this
//! writes the last one.

use std::{
    sync::{Mutex, mpsc},
    thread,
    time::Duration,
};

use feedstone_core::store::StoreError;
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

    /// Writes a place with `write`. While that waits for the store, the app can end, so it is noted first.
    pub fn save(
        &self,
        place: Place,
        write: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        self.note(place);
        write()?;
        // Something newer may have come meanwhile.
        lock(&self.0).take_if(|noted| *noted == place);
        Ok(())
    }
}

/// How long the end of the app waits for the store, which another program or a long write can keep.
const PATIENCE: Duration = Duration::from_secs(1);

/// Writes what was noted last. For the moment before the app ends, on the main thread. When the store takes
/// too long, what was heard since the last save is lost, at most about 10 seconds, or the last jump or pause.
pub fn write<R: Runtime>(app: &AppHandle<R>) {
    let Some((article, seconds)) = lock(&app.state::<Noted>().0).take() else {
        return;
    };
    let (done, written) = mpsc::channel();
    let app = app.clone();
    thread::spawn(move || {
        if let Ok(backend) = backend(&app) {
            let _ = backend.store.set_position(article, seconds);
        }
        let _ = done.send(());
    });
    let _ = written.recv_timeout(PATIENCE);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVED: Place = (Uuid::from_u128(1), 750);
    const NEWER: Place = (Uuid::from_u128(1), 758);

    #[test]
    fn a_place_stays_noted_until_it_is_written() {
        let noted = Noted::default();
        let kept = || *lock(&noted.0);
        let failed = noted.save(SAVED, || {
            assert_eq!(kept(), Some(SAVED), "while it waits for the store");
            Err(StoreError::NotFound)
        });
        assert!(failed.is_err());
        assert_eq!(kept(), Some(SAVED), "after a failure");
        noted.save(SAVED, || Ok(())).unwrap();
        assert_eq!(kept(), None);
    }

    #[test]
    fn a_save_does_not_drop_a_newer_note() {
        let noted = Noted::default();
        let write = || {
            noted.note(NEWER);
            Ok(())
        };
        noted.save(SAVED, write).unwrap();
        assert_eq!(*lock(&noted.0), Some(NEWER));
    }
}
