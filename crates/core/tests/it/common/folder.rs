//! The folder of a test. The tests inside the crate use this file too.

use std::{ops::Deref, path::Path};

use tempfile::TempDir;

/// A new folder that goes when it is dropped, also when the test fails. What has a file open in it must
/// be dropped before, because Windows removes no open file: in a struct it stands above this one.
pub struct TestFolder(TempDir);

impl TestFolder {
    pub fn new() -> TestFolder {
        let folder = tempfile::Builder::new().prefix("feedstone-").tempdir();
        TestFolder(folder.unwrap())
    }
}

impl Deref for TestFolder {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.0.path()
    }
}
