//! Looks inside a downloaded update. Its signature must have been checked before.

use crate::api::UpdateError;

/// Refuses a package that is another app, such as that of the other channel, or another version.
#[cfg(target_os = "macos")]
pub fn check(package: &[u8], identifier: &str, version: &str) -> Result<(), UpdateError> {
    let info = info(package).ok_or(UpdateError::Refused)?;
    let says = |key: &str| info.get(key).and_then(plist::Value::as_string);
    if says("CFBundleIdentifier") == Some(identifier)
        && says("CFBundleShortVersionString") == Some(version)
    {
        Ok(())
    } else {
        Err(UpdateError::Refused)
    }
}

/// Updates are only made for macOS so far.
#[cfg(not(target_os = "macos"))]
pub fn check(_: &[u8], _: &str, _: &str) -> Result<(), UpdateError> {
    Err(UpdateError::Refused)
}

/// How the app in the package describes itself: the file `Contents/Info.plist` in its only folder.
#[cfg(target_os = "macos")]
fn info(package: &[u8]) -> Option<plist::Dictionary> {
    use std::{
        io::{Cursor, Read},
        path::Path,
    };

    const MAX: u64 = 1024 * 1024;

    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(package));
    for entry in archive.entries().ok()? {
        let entry = entry.ok()?;
        let path = entry.path().ok()?;
        // The updater leaves out the first folder too.
        let inside: std::path::PathBuf = path.iter().skip(1).collect();
        if inside == Path::new("Contents/Info.plist") {
            let mut text = Vec::new();
            entry.take(MAX).read_to_end(&mut text).ok()?;
            return plist::Value::from_reader(Cursor::new(text))
                .ok()?
                .into_dictionary();
        }
    }
    None
}
