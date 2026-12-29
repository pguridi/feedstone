//! The icons of the feeds of the catalogue, which ship with the app, so that Discover shows them and asks
//! nobody. `examples/catalogue.rs` loads them, and `docs/catalogue.md` says how to renew them.
//!
//! They are small copies that the app made, one behind the other in one file. A list says whose they are, with a
//! line `<feed> <name> <bytes>` for each feed. Feeds with the same icon share one. Both files are a part of the
//! program that is only read from the disk once it is used.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use sha2::{Digest, Sha256};

use crate::pictures::file_name;

pub const LIST: &str = include_str!("../starter/icons.txt");
pub const PICTURES: &[u8] = include_bytes!("../starter/icons.bin");

/// The most pixels on a side. A row of Discover shows 20, which are 40 on a screen with small pixels.
pub const SIDE: u32 = 40;

#[derive(Debug, Default, PartialEq, Eq)]
struct Icons<'a> {
    /// The name of its icon, by the ID of the feed.
    names: HashMap<&'a str, &'a str>,
    /// By name.
    pictures: HashMap<&'a str, &'a [u8]>,
}

static ICONS: LazyLock<Icons> =
    LazyLock::new(|| read(LIST, PICTURES).expect("a test reads the files"));

/// The name of the icon that ships for this feed of the catalogue. `None` for a letter.
pub fn name_for(feed: &str) -> Option<&'static str> {
    ICONS.names.get(feed).copied()
}

/// The icon with this name. Only names from the list have one.
pub fn named(name: &str) -> Option<&'static [u8]> {
    ICONS.pictures.get(name).copied()
}

/// The name of an icon, made from what is in it, so that a changed one has another address. It is short because
/// the UI gets hundreds at once, and no name of a small copy in the folder of the app is.
pub fn name_of(icon: &[u8]) -> String {
    let mut name = file_name(Sha256::digest(icon).into());
    name.truncate(8);
    name
}

/// The two files for these icons, each with the ID of its feed.
pub fn write<'a>(icons: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> (String, Vec<u8>) {
    let (mut list, mut pictures) = (String::new(), vec![]);
    let mut written = HashSet::new();
    for (feed, icon) in icons {
        list += &format!("{feed} {} {}\n", name_of(icon), icon.len());
        if written.insert(icon) {
            pictures.extend(icon);
        }
    }
    (list, pictures)
}

/// `None` when the files do not belong together. It looks at no picture, so that none is read from the disk before
/// it is shown. A test compares their names.
fn read<'a>(list: &'a str, pictures: &'a [u8]) -> Option<Icons<'a>> {
    let mut icons = Icons::default();
    let mut rest = pictures;
    for line in list.lines() {
        let mut words = line.split(' ');
        let (feed, name) = (words.next()?, words.next()?);
        let length = words.next()?.parse().ok()?;
        if words.next().is_some() || icons.names.insert(feed, name).is_some() {
            return None;
        }
        let icon = match icons.pictures.get(name) {
            Some(icon) => icon,
            None => {
                let (icon, after) = rest.split_at_checked(length)?;
                rest = after;
                icons.pictures.insert(name, icon);
                icon
            }
        };
        if icon.len() != length {
            return None;
        }
    }
    rest.is_empty().then_some(icons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let icons: [(&str, &[u8]); 3] = [("lwn", b"penguin"), ("nasa", b"moon"), ("esa", b"moon")];
        let (list, pictures) = write(icons);
        // The same one is there once.
        assert_eq!(pictures, b"penguinmoon");
        // Git on Windows may end the lines with \r\n.
        for list in [list.clone(), list.replace('\n', "\r\n")] {
            let read = read(&list, &pictures).unwrap();
            assert_eq!(read.names.len(), 3);
            assert_eq!(read.pictures.len(), 2);
            for (feed, icon) in icons {
                assert_eq!(read.pictures[read.names[feed]], icon, "{feed}");
            }
        }
        assert_eq!(read("", b""), Some(Icons::default()));
    }

    #[test]
    fn a_name_says_what_is_in_the_icon() {
        assert_eq!(name_of(b"moon"), name_of(b"moon"));
        assert_ne!(name_of(b"moon"), name_of(b"noon"));
        // One of a small copy in the folder has 64.
        assert_eq!(name_of(b"").len(), 8);
        assert!(name_of(b"").bytes().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn files_that_do_not_belong_together_are_noticed() {
        let (list, pictures) = write([("lwn", &b"penguin"[..]), ("nasa", b"moon")]);
        let longer = [&pictures[..], b"!"].concat();
        let twice = format!("{list}{}\n", list.lines().next().unwrap());
        let name = name_of(b"moon");
        for (list, pictures) in [
            (&*list, &pictures[1..]),
            (&list, &pictures[..5]),
            (&list, &*longer),
            (&twice, &pictures),
            (&list.replace(" 7", ""), &pictures),
            (&list.replace(" 7", " 7 7"), &pictures),
            (&list.replace(" 7", " -7"), &pictures),
            (&list.replace(" 7", " 99999999999999999999"), &pictures),
            (&format!("lwn {name} 4\nnasa {name} 5\n"), b"moon"),
        ] {
            assert_eq!(read(list, pictures), None, "{list}");
        }
    }

    #[test]
    fn only_names_from_the_list_have_an_icon() {
        for name in ["", ".", "../icons.bin", "lwn", "/etc/passwd", "zzzzzzzz"] {
            assert_eq!(named(name), None, "{name}");
        }
        assert_eq!(name_for("no such feed"), None);
    }
}
