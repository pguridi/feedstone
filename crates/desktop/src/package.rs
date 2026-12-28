//! Looks inside the package of an update, and at the app on the disk.

#[cfg(target_os = "macos")]
pub use macos::{check, installed};

/// Updates are only made for macOS so far.
#[cfg(not(target_os = "macos"))]
pub fn check(_: &[u8], _: &str, _: &str) -> Result<(), crate::api::UpdateError> {
    Err(crate::api::UpdateError::Refused)
}

#[cfg(not(target_os = "macos"))]
pub fn installed(_: &std::path::Path) -> Option<semver::Version> {
    None
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        collections::HashSet,
        io::{Cursor, Read},
        path::{Component, Path},
    };

    use flate2::read::GzDecoder;
    use plist::{Dictionary, Value};
    use semver::Version;
    use tar::{Archive, EntryType};

    use crate::api::UpdateError;

    /// The description of an app is a few kilobytes.
    const MAX_INFO: u64 = 1024 * 1024;

    /// Refuses a package that is another app, such as that of the other channel, or another version,
    /// or that the updater could unpack as something else than what was read here. Its signature must
    /// have been checked before.
    pub fn check(package: &[u8], identifier: &str, version: &str) -> Result<(), UpdateError> {
        let info = info(package).ok_or(UpdateError::Refused)?;
        if text(&info, "CFBundleIdentifier") == Some(identifier)
            && text(&info, "CFBundleShortVersionString") == Some(version)
        {
            Ok(())
        } else {
            Err(UpdateError::Refused)
        }
    }

    /// The version of the app on the disk that this program belongs to. Another copy of the app can
    /// have updated it since this one started.
    pub fn installed(program: &Path) -> Option<Version> {
        let contents = program.parent()?.parent()?;
        let info = Value::from_file(contents.join("Info.plist")).ok()?;
        text(info.as_dictionary()?, "CFBundleShortVersionString")?
            .parse()
            .ok()
    }

    fn text<'a>(info: &'a Dictionary, key: &str) -> Option<&'a str> {
        info.get(key)?.as_string()
    }

    /// Reads the whole package, and gives how the app in it describes itself: the file
    /// `Contents/Info.plist` in its folder. `None` when anything in it is not as in our packages.
    fn info(package: &[u8]) -> Option<Dictionary> {
        let mut archive = Archive::new(GzDecoder::new(package));
        let mut info = None;
        let mut seen = HashSet::new();
        let mut links = Vec::new();
        for entry in archive.entries().ok()? {
            let entry = entry.ok()?;
            let path = entry.path().ok()?;
            let kind = entry.header().entry_type();
            // The updater leaves out the first folder, whatever its name.
            let inside = plain(&path)?.split_first()?.1.join("/");
            let is_fine = match kind {
                EntryType::Directory => true,
                EntryType::Regular => !inside.is_empty(),
                // Without a way up, no chain of links leaves the app.
                EntryType::Symlink => {
                    !inside.is_empty() && plain(&entry.link_name().ok()??).is_some()
                }
                _ => false,
            };
            // macOS takes `INFO.plist` for `Info.plist`.
            let name = inside.to_ascii_lowercase();
            if kind == EntryType::Symlink {
                links.push(format!("{name}/"));
            }
            if !is_fine || !seen.insert(name) {
                return None;
            }
            if inside == "Contents/Info.plist" {
                let mut text = Vec::new();
                entry.take(MAX_INFO).read_to_end(&mut text).ok()?;
                info = Value::from_reader(Cursor::new(text))
                    .ok()?
                    .into_dictionary();
            }
        }
        // A path through a link would land on another file than its name says.
        let is_through_a_link = |name: &String| links.iter().any(|link| name.starts_with(link));
        if seen.iter().any(is_through_a_link) {
            return None;
        }
        info
    }

    /// The parts of a path that only goes down. ASCII only, because macOS takes some different
    /// spellings of an accent for the same name.
    fn plain(path: &Path) -> Option<Vec<&str>> {
        let part = |part| match part {
            Component::Normal(name) => name.to_str().filter(|name| name.is_ascii()),
            _ => None,
        };
        path.components().map(part).collect()
    }
}
