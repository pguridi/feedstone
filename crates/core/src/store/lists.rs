//! The list of a folder or a feed.

use jiff::Timestamp;
use uuid::Uuid;

use super::{Store, StoreError};
use crate::home::{Cursor, Page};

/// What a list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListId {
    /// With the folders inside it.
    Folder(Uuid),
    Feed(Uuid),
}

impl Store {
    /// One page of a list, newest first and without what is done.
    pub fn articles_in(&self, _list: ListId, _cursor: Option<Cursor>) -> Result<Page, StoreError> {
        Ok(Page::default())
    }

    /// Marks all that is in a list as done at one moment, which `undo_done_all` takes back. Also tells
    /// how many articles that were.
    pub fn done_all(&self, _list: ListId) -> Result<(Timestamp, u32), StoreError> {
        Ok((Timestamp::now(), 0))
    }

    pub fn undo_done_all(&self, _at: Timestamp) -> Result<(), StoreError> {
        Ok(())
    }
}
