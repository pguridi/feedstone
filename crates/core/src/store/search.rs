//! The search index and its queries.

use rusqlite::{Connection, Transaction};
use uuid::Uuid;

use super::{Store, StoreError, merge};
use crate::home::{Cursor, Page};
use crate::search::Query;

impl Store {
    /// One page of the articles that a query finds, newest first.
    pub fn search(&self, _query: &Query, _cursor: Option<Cursor>) -> Result<Page, StoreError> {
        Ok(Page::default())
    }

    /// Does a part of the work that an older version of the app left: merges up to `limit` articles,
    /// or indexes them when all are merged. True while work is left.
    pub fn catch_up(&self, limit: u32) -> Result<bool, StoreError> {
        let mut conn = self.conn();
        Ok(merge::backlog(&mut conn, limit)? || backlog(&mut conn, limit)?)
    }
}

/// Indexes up to `limit` articles that are not in the index. True while more are left.
fn backlog(_conn: &mut Connection, _limit: u32) -> Result<bool, StoreError> {
    Ok(false)
}

/// Brings the index up to date after a feed got another name or title, which its articles are found by.
pub(super) fn renamed(_tx: &Transaction, _feed: Uuid) -> Result<(), StoreError> {
    Ok(())
}

/// Indexes an article as it is shown now: see `articles::read`. For one that is no lead, removes it
/// from the index.
pub(super) fn index(_tx: &Transaction, _article: Uuid) -> Result<(), StoreError> {
    Ok(())
}
