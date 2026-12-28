//! The search index and its queries.

use rusqlite::Transaction;
use uuid::Uuid;

use super::{Store, StoreError};
use crate::home::{Cursor, Page};
use crate::search::Query;

impl Store {
    /// One page of the articles that a query finds, newest first.
    pub fn search(&self, _query: &Query, _cursor: Option<Cursor>) -> Result<Page, StoreError> {
        Ok(Page::default())
    }

    /// Does a part of the work that an older version of the app left: merges up to `limit` articles,
    /// or indexes them when all are merged. True while work is left.
    pub fn catch_up(&self, _limit: u32) -> Result<bool, StoreError> {
        Ok(false)
    }
}

/// Indexes an article as it is shown now. For one that is no lead, removes it from the index.
pub(super) fn index(_tx: &Transaction, _article: Uuid) -> Result<(), StoreError> {
    Ok(())
}
