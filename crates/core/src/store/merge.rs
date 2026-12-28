//! Groups of articles that lead to the same page. Until they are made, each article stands for itself.

use rusqlite::{Connection, Transaction};
use uuid::Uuid;

use super::StoreError;

/// The article that stands for this one in lists, which has the states of the user.
#[expect(dead_code, reason = "used once articles are merged")]
pub(super) fn lead(_conn: &Connection, article: Uuid) -> rusqlite::Result<Uuid> {
    Ok(article)
}

/// The article whose content is shown for a lead.
#[expect(dead_code, reason = "used once articles are merged")]
pub(super) fn shown(_conn: &Connection, lead: Uuid) -> rusqlite::Result<Uuid> {
    Ok(lead)
}

/// Puts up to `limit` articles in their groups that an older version of the app saved, or whose link
/// changed just before a crash. True while more are left.
pub(super) fn backlog(_conn: &mut Connection, _limit: u32) -> Result<bool, StoreError> {
    Ok(false)
}

/// Puts articles of one feed in their groups. Called once after a whole document is saved, with each
/// of its articles that is stored, changed or not, and after a page is saved, with its article.
pub(super) fn place(_tx: &Transaction, _feed: Uuid, _articles: &[Uuid]) -> Result<(), StoreError> {
    Ok(())
}
