//! Icons of sites and thumbnails of articles: small copies that we make, so that a list never shows
//! a file of a stranger.

mod find;
mod small;
mod worker;

pub use small::smaller_icon;
pub use worker::{MOST_IN_VIEW, Pictures};

/// The SHA-256 of a small copy. Its file is named after it, so a changed icon gets another name.
pub type FileKey = [u8; 32];

/// Its 64 hex digits, as in the address of a small copy.
pub fn file_name(key: FileKey) -> String {
    key.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The key with this name, as `file_name` writes it. `None` for everything else.
pub fn file_key(name: &str) -> Option<FileKey> {
    let mut key = FileKey::default();
    for (byte, digits) in key.iter_mut().zip(name.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(str::from_utf8(digits).ok()?, 16).ok()?;
    }
    (file_name(key) == name).then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_has_one_name() {
        let key: FileKey = std::array::from_fn(|n| n as u8 * 8);
        let name = file_name(key);
        assert_eq!(file_key(&name), Some(key));
        let not = [
            String::new(),
            name[1..].to_owned(),
            name[2..].to_owned(),
            format!("{name}0"),
            format!("{name}00"),
            name.to_uppercase(),
            format!("+0{}", &name[2..]),
            format!("{}g", &name[1..]),
            format!("é{}", &name[2..]),
            format!("..{}", &name[2..]),
        ];
        for name in not {
            assert_eq!(file_key(&name), None, "{name}");
        }
    }
}
