//! feedstone's core: fetches feeds and pages, extracts clean articles and stores them.

pub mod ai;
pub mod blocks;
pub mod catalogue;
pub mod changes;
pub mod extract;
pub mod fetch;
mod hash;
pub mod home;
pub mod images;
pub mod media;
mod newest;
pub mod opml;
pub mod pictures;
pub mod pipeline;
mod rank;
pub mod search;
pub mod secrets;
pub mod settings;
pub mod sources;
pub mod store;
pub mod suggest;
pub mod sync;
#[cfg(test)]
#[path = "../tests/it/common/folder.rs"]
mod test_folder;
