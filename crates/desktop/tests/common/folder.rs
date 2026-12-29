//! The folder of a test. The tests inside the crate use this file too.

use std::{fs, path::PathBuf, thread, time::Duration};

use tempfile::TempDir;

/// The folder of an app. No test may use the one of the real app.
pub struct Folder(pub PathBuf, Option<TempDir>);

impl Folder {
    /// A new one that goes when it is dropped, also when the test fails. What has a file open in it must
    /// be dropped before: in a struct it stands above this one.
    pub fn new() -> Folder {
        let folder = tempfile::Builder::new().prefix("feedstone-").tempdir();
        let folder = folder.unwrap();
        Folder(folder.path().to_owned(), Some(folder))
    }

    /// One that somebody else removes, such as the test that kills this process.
    #[allow(dead_code)] // Not every program needs it.
    pub fn of_another(path: impl Into<PathBuf>) -> Folder {
        Folder(path.into(), None)
    }
}

impl Drop for Folder {
    /// An app works in the background until the tests end. What it writes meanwhile can stop the removal,
    /// or bring the folder back a moment later. When it comes even later, `scripts/queue.sh` removes it.
    fn drop(&mut self) {
        let Some(folder) = &self.1 else { return };
        for _ in 0..50 {
            let _ = fs::remove_dir_all(folder.path());
            thread::sleep(Duration::from_millis(10));
            if !folder.path().exists() {
                return;
            }
        }
        eprintln!("the folder of a test stays: {}", folder.path().display());
    }
}
