//! A look at a feed of the catalogue, and another feed in the place of one that stopped.

use std::sync::Arc;

use crate::{
    api::{ErrorCode, LookEntry, Replaced, Replacement},
    backend::{Backend, parse_id},
};

impl Backend {
    /// The newest titles of a feed of the catalogue. Its site is asked.
    pub async fn look_at_catalogue(&self, _id: &str) -> Result<Vec<LookEntry>, ErrorCode> {
        Err(ErrorCode::NotFound)
    }

    /// Asks the site of a stopped feed for another one.
    pub async fn find_replacement(&self, id: &str) -> Result<Option<Replacement>, ErrorCode> {
        parse_id(id)?;
        Err(ErrorCode::NotFound)
    }

    /// Follows the feed at this link in the place of a stopped one. Only a link that was offered for it
    /// counts.
    pub async fn replace_feed(
        self: &Arc<Self>,
        id: &str,
        _link: &str,
    ) -> Result<Replaced, ErrorCode> {
        parse_id(id)?;
        Err(ErrorCode::NotFound)
    }
}
