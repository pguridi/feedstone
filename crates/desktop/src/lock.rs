//! Keeps a second copy of the app from starting on the same data.

use std::{
    fs::{File, TryLockError},
    io,
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// How often to look whether another copy has ended.
const LOOK: Duration = Duration::from_millis(50);

/// Takes the lock of a data folder, which lasts as long as the file is open. `None` when another
/// copy of the app still has it after this time. The system frees it when a process ends in any way.
pub fn take(folder: &Path, patience: Duration) -> io::Result<Option<File>> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("feedstone.lock"))?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::Error(error)) => return Err(error),
            Err(TryLockError::WouldBlock) if start.elapsed() >= patience => return Ok(None),
            Err(TryLockError::WouldBlock) => thread::sleep(LOOK),
        }
    }
}
