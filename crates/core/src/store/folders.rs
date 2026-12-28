//! Folders, and the places of feeds in them.

use std::fmt;

use url::Url;
use uuid::Uuid;

use super::{Id, Store, StoreError, collect_readable};

/// A feed to subscribe to, which is not fetched yet.
#[derive(Clone, PartialEq, Eq)]
pub struct NewFeed {
    /// May hold a private token: never log it.
    pub url: Url,
    /// What the user or a file calls it. It stays when the feed has another title.
    pub name: Option<String>,
    pub site: Option<Url>,
}

impl fmt::Debug for NewFeed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("NewFeed")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Folders and feeds as in an OPML file, in their order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outline {
    Folder {
        name: String,
        children: Vec<Outline>,
    },
    Feed(NewFeed),
}

/// Folders and feeds as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Folder {
        id: Uuid,
        name: String,
        children: Vec<Node>,
    },
    Feed {
        /// Of this place: a feed has one for each. A feed without a place is shown at the end of the
        /// top level, and that place has the ID of the feed.
        id: Uuid,
        feed_id: Uuid,
    },
}

/// What the removal of a folder changed, for `restore_folder`.
#[derive(Clone, Debug)]
pub struct RemovedFolder(());

/// How many feeds of an import are new, and how many were there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub added: u32,
    pub present: u32,
}

impl Store {
    /// Adds folders and feeds in one transaction. Nothing is fetched.
    pub fn add_outlines(&self, _outlines: &[Outline]) -> Result<Added, StoreError> {
        Err(StoreError::NotFound)
    }

    /// All folders and feeds, and how many private feeds were left out.
    pub fn export(&self, _include_private: bool) -> Result<(Vec<Outline>, u32), StoreError> {
        Ok((vec![], 0))
    }

    pub fn tree(&self) -> Result<Vec<Node>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare_cached(
            "SELECT ifnull(folder_feed.id, subscription.feed_id), subscription.feed_id
             FROM subscription
             LEFT JOIN folder_feed ON folder_feed.feed_id = subscription.feed_id
                 AND folder_feed.deleted_at IS NULL
             WHERE subscription.deleted_at IS NULL
             ORDER BY position IS NULL, position, folder_feed.id, subscription.feed_id",
        )?;
        let nodes = statement.query_map([], |row| {
            let (Id(id), Id(feed_id)) = (row.get(0)?, row.get(1)?);
            Ok(Node::Feed { id, feed_id })
        })?;
        Ok(collect_readable(nodes)?.0)
    }

    pub fn create_folder(&self, _parent: Option<Uuid>, _name: &str) -> Result<Uuid, StoreError> {
        Err(StoreError::NotFound)
    }

    pub fn rename_folder(&self, _id: Uuid, _name: &str) -> Result<(), StoreError> {
        Err(StoreError::NotFound)
    }

    /// Moves a folder or a place. `before` is what it then stands before; `None` is the end.
    pub fn move_node(
        &self,
        _id: Uuid,
        _folder: Option<Uuid>,
        _before: Option<Uuid>,
    ) -> Result<(), StoreError> {
        Err(StoreError::NotFound)
    }

    /// Takes a feed out of one folder. Never out of the last one: that is `remove_feed`.
    pub fn remove_place(&self, _id: Uuid) -> Result<(), StoreError> {
        Err(StoreError::NotFound)
    }

    /// Removes a folder. What it held moves one level up.
    pub fn remove_folder(&self, _id: Uuid) -> Result<RemovedFolder, StoreError> {
        Err(StoreError::NotFound)
    }

    /// Undoes `remove_folder`.
    pub fn restore_folder(&self, _removed: &RemovedFolder) -> Result<(), StoreError> {
        Err(StoreError::NotFound)
    }
}
