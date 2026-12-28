//! Two addresses of one feed.

use url::Url;
use uuid::Uuid;

use super::{Store, StoreError};

impl Store {
    /// The feed answered from another spelling of its address. Gives the feed that has it now.
    pub fn settle_address(&self, id: Uuid, _answered: &Url) -> Result<Uuid, StoreError> {
        Ok(id)
    }
}
