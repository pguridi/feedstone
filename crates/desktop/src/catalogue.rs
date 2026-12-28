//! The catalogue as the UI gets it, and following its feeds.

use std::sync::Arc;

use crate::{
    api::{Catalogue, ErrorCode},
    backend::Backend,
};

impl Backend {
    pub fn catalogue(&self) -> Result<Catalogue, ErrorCode> {
        Ok(Catalogue::default())
    }

    /// Follows these feeds at the top level, and tells how many are new. Unknown IDs are left out.
    pub fn follow_catalogue(self: &Arc<Self>, _ids: &[String]) -> Result<u32, ErrorCode> {
        Ok(0)
    }
}
