//! Icons of sites and thumbnails of articles: small copies that we make, so that a list never shows
//! a file of a stranger.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "the worker that uses it comes next")
)]

mod find;
mod small;
mod worker;

/// The SHA-256 of a small copy. Its file is named after it, so a changed icon gets another name.
pub type FileKey = [u8; 32];

/// Its 64 hex digits, as in the address of a small copy.
pub fn file_name(key: &FileKey) -> String {
    key.iter().map(|byte| format!("{byte:02x}")).collect()
}
