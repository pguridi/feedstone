//! Folders, and the places of feeds in them.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::feeds::{chosen_name, is_private, shown_site, start_subscription, title_of};
use super::forest::{Forest, What};
use super::{Id, Link, Store, StoreError, collect_readable, or_missing, search};
use crate::opml::{MAX_LEVELS, clean_name};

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
pub struct RemovedFolder {
    id: Uuid,
    name: String,
    parent: Option<Uuid>,
    position: String,
    /// What it held, in order.
    held: Vec<Held>,
}

#[derive(Clone, Debug)]
struct Held {
    id: Uuid,
    /// What stands one level up for it since then: itself, or the place that its feed had there.
    above: Uuid,
}

/// How many feeds of an import are new, and how many were there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub added: u32,
    pub present: u32,
}

impl Store {
    /// Adds folders and feeds in one transaction. Nothing is fetched. What is there keeps its place
    /// and its name, and a folder with the same name in the same place is used again.
    pub fn add_outlines(&self, outlines: &[Outline]) -> Result<Added, StoreError> {
        self.change_folders(|tx, forest| {
            let mut import = Import {
                tx,
                removed: forest.unfollowed(),
                forest,
                known: HashMap::new(),
                added: Added::default(),
            };
            import.add(outlines, None, 1)?;
            Ok(import.added)
        })
    }

    /// All folders and feeds, and how many private feeds were left out. After several imports it can
    /// be more than fits into a file that `opml::read` takes. Nothing is left out for that, because
    /// other readers may take it: compare the length of what `opml::write` gives with
    /// `opml::MAX_FILE`.
    pub fn export(&self, include_private: bool) -> Result<(Vec<Outline>, u32), StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare_cached(
            "SELECT feed.id, url, title, site, name, private
             FROM feed JOIN subscription ON feed_id = feed.id
             WHERE deleted_at IS NULL",
        )?;
        let feeds = statement.query_map([], |row| {
            let Link(url) = row.get("url")?;
            let is_shared = include_private || !is_private(row, &url)?;
            // Not the host of a feed without a title, which would be its name for ever.
            let name: Option<String> = or_missing(row, "name")?.or(or_missing(row, "title")?);
            let name = clean_name(&name.unwrap_or_default());
            let site: Option<Link> = or_missing(row, "site")?;
            let feed = NewFeed {
                name: (!name.is_empty()).then_some(name),
                site: site.and_then(|Link(site)| shown_site(&site, &url)),
                url,
            };
            Ok((row.get::<_, Id>("id")?.0, is_shared.then_some(feed)))
        })?;
        let feeds: HashMap<_, _> = collect_readable(feeds)?.0.into_iter().collect();
        let left_out = feeds.values().filter(|feed| feed.is_none()).count();
        let tree = Forest::load(&conn)?.shown(None);
        Ok((to_outlines(tree, &feeds), left_out as u32))
    }

    pub fn tree(&self) -> Result<Vec<Node>, StoreError> {
        Ok(Forest::load(&self.conn())?.shown(None))
    }

    /// Makes a folder at the end of another one, or of the top level.
    pub fn create_folder(&self, parent: Option<Uuid>, name: &str) -> Result<Uuid, StoreError> {
        let name = folder_name(name)?;
        self.change_folders(|_, forest| {
            if forest.level(parent)? >= MAX_LEVELS {
                return Err(StoreError::NotAllowed);
            }
            let folder = forest.add(What::Folder(name));
            forest.stand(&[folder], parent, forest.inside(parent).len());
            Ok(folder)
        })
    }

    pub fn rename_folder(&self, id: Uuid, name: &str) -> Result<(), StoreError> {
        let name = folder_name(name)?;
        self.change_folders(|_, forest| {
            forest.folder(id)?;
            forest.rename(id, name);
            Ok(())
        })
    }

    /// Moves a folder or a place, which keeps its ID. `before` is what it then stands before; `None`
    /// is the end. A feed that already stands in that folder keeps its place there, and only leaves
    /// the old one. That one comes back when its ID is moved again, so that Undo works then too.
    pub fn move_node(
        &self,
        id: Uuid,
        folder: Option<Uuid>,
        before: Option<Uuid>,
    ) -> Result<(), StoreError> {
        self.change_folders(|tx, forest| {
            if !forest.has(id) {
                forest.recall(tx, id)?;
            }
            let level = forest.level(folder)?;
            let find = |forest: &Forest, before| {
                let mut beside = forest.inside(folder).iter();
                beside.position(|id| *id == before)
            };
            if before.is_some_and(|before| find(forest, before).is_none()) {
                return Err(StoreError::NotFound);
            }
            if let Some(feed) = forest.feed_at(id) {
                let known = forest.places_in(folder).remove(&feed);
                if known.is_some_and(|known| known != id) {
                    forest.remove(id);
                    return Ok(());
                }
            } else {
                forest.folder(id)?;
                if forest.is_inside(folder, id) || level + forest.height(id) > MAX_LEVELS {
                    return Err(StoreError::NotAllowed);
                }
            }
            if before == Some(id) {
                return Ok(());
            }
            forest.leave(id);
            let at = before.and_then(|before| find(forest, before));
            forest.stand(&[id], folder, at.unwrap_or(forest.inside(folder).len()));
            Ok(())
        })
    }

    /// Takes a feed out of one folder. Never out of the last one: that is `remove_feed`.
    pub fn remove_place(&self, id: Uuid) -> Result<(), StoreError> {
        self.change_folders(|_, forest| {
            let feed = forest.feed_at(id).ok_or(StoreError::NotFound)?;
            if !forest.has_other_place(id, feed) {
                return Err(StoreError::NotAllowed);
            }
            forest.remove(id);
            Ok(())
        })
    }

    /// Removes a folder. What it held takes its place one level up, in the same order. A feed that
    /// already stands there has only that place.
    pub fn remove_folder(&self, id: Uuid) -> Result<RemovedFolder, StoreError> {
        self.change_folders(|_, forest| {
            let name = forest.folder(id)?.to_owned();
            let parent = forest.parent(id);
            let position = forest.position(id).to_owned();
            let above = forest.places_in(parent);
            let feeds = forest.places_in(Some(id));
            let double: HashMap<_, _> = feeds
                .iter()
                .filter_map(|(feed, place)| Some((*place, *above.get(feed)?)))
                .collect();
            let held = forest.inside(Some(id)).iter();
            let held: Vec<_> = held
                .map(|&id| Held {
                    id,
                    above: double.get(&id).copied().unwrap_or(id),
                })
                .collect();
            for place in double.keys() {
                forest.remove(*place);
            }
            let moved = forest.inside(Some(id)).to_vec();
            for id in &moved {
                forest.leave(*id);
            }
            let mut beside = forest.inside(parent).iter();
            let at = beside.position(|other| *other == id).unwrap_or(0);
            forest.remove(id);
            forest.stand(&moved, parent, at);
            Ok(RemovedFolder {
                id,
                name,
                parent,
                position,
                held,
            })
        })
    }

    /// Undoes `remove_folder`. What the user moved to another folder or removed since then stays so.
    /// When the folder above is gone, this one comes to the end of the top level.
    pub fn restore_folder(&self, removed: &RemovedFolder) -> Result<(), StoreError> {
        self.change_folders(|tx, forest| {
            if forest.has(removed.id) {
                return Ok(());
            }
            let place = where_it_went(tx, forest, removed.parent)?;
            let mut back = vec![];
            for held in &removed.held {
                if !forest.has(held.above) || forest.parent(held.above) != place {
                    continue;
                }
                if held.above == held.id {
                    forest.leave(held.id);
                } else if forest.has(held.id) {
                    continue;
                } else {
                    forest.recall(tx, held.id)?;
                }
                back.push(held.id);
            }
            let parent = removed.parent.filter(|parent| forest.has(*parent));
            let beside = forest.inside(parent);
            let at = if parent == removed.parent {
                beside.partition_point(|id| *forest.position(*id) < *removed.position)
            } else {
                beside.len()
            };
            forest.add_again(removed.id, removed.name.clone());
            forest.stand(&[removed.id], parent, at);
            forest.stand(&back, Some(removed.id), 0);
            if forest.level(parent)? + forest.height(removed.id) > MAX_LEVELS {
                return Err(StoreError::NotAllowed);
            }
            Ok(())
        })
    }

    /// Runs a change of the tree in a transaction. The tree is stored as it was shown before.
    fn change_folders<T>(
        &self,
        change: impl FnOnce(&Transaction, &mut Forest) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut forest = Forest::load(&tx)?;
        let result = change(&tx, &mut forest)?;
        forest.save(&tx)?;
        tx.commit()?;
        Ok(result)
    }
}

/// Never empty, though a folder from a file can be.
fn folder_name(name: &str) -> Result<String, StoreError> {
    let name = chosen_name(name);
    if name.is_empty() {
        return Err(StoreError::NotAllowed);
    }
    Ok(name)
}

/// Where the content of a folder is that may be gone: there, or when it was removed as well, in the
/// first folder above it that is left.
fn where_it_went(
    tx: &Transaction,
    forest: &Forest,
    folder: Option<Uuid>,
) -> rusqlite::Result<Option<Uuid>> {
    let mut place = folder;
    // In damaged data they can stand inside each other.
    for _ in 0..MAX_LEVELS {
        let Some(id) = place.filter(|id| !forest.has(*id)) else {
            return Ok(place);
        };
        let parent: Option<Option<Id>> = tx
            .prepare_cached("SELECT parent_id FROM folder WHERE id = ?1")?
            .query_row([Id(id)], |row| or_missing(row, 0))
            .optional()?;
        place = parent.flatten().map(|Id(id)| id);
    }
    Ok(None)
}

/// The tree without what `feeds` has not.
fn to_outlines(tree: Vec<Node>, feeds: &HashMap<Uuid, Option<NewFeed>>) -> Vec<Outline> {
    let outlines = tree.into_iter().filter_map(|node| match node {
        Node::Folder { name, children, .. } => Some(Outline::Folder {
            name: clean_name(&name),
            children: to_outlines(children, feeds),
        }),
        Node::Feed { feed_id, .. } => feeds.get(&feed_id)?.clone().map(Outline::Feed),
    });
    outlines.collect()
}

struct Import<'a> {
    tx: &'a Transaction<'a>,
    forest: &'a mut Forest,
    /// The places of the feeds that the user removed before.
    removed: HashMap<Uuid, Vec<Uuid>>,
    /// The feeds of the outlines so far, by their addresses.
    known: HashMap<&'a Url, Uuid>,
    added: Added,
}

impl<'a> Import<'a> {
    /// Adds outlines to a folder, behind what is there. `level` is that of the folders among them.
    fn add(
        &mut self,
        outlines: &'a [Outline],
        folder: Option<Uuid>,
        level: usize,
    ) -> Result<(), StoreError> {
        // The folders from before the import, by name. The second of a name matches the second.
        let mut old: HashMap<String, VecDeque<Uuid>> = HashMap::new();
        for id in self.forest.inside(folder) {
            if let Ok(name) = self.forest.folder(*id) {
                old.entry(name.to_owned()).or_default().push_back(*id);
            }
        }
        let mut places: HashSet<_> = self.forest.places_in(folder).into_keys().collect();
        let mut new = vec![];
        let mut inner = vec![];
        for outline in outlines {
            match outline {
                Outline::Folder { name, children } => {
                    if level > MAX_LEVELS {
                        return Err(StoreError::NotAllowed);
                    }
                    let name = clean_name(name);
                    let same = old.get_mut(&name).and_then(VecDeque::pop_front);
                    let id = same.unwrap_or_else(|| {
                        let id = self.forest.add(What::Folder(name));
                        new.push(id);
                        id
                    });
                    inner.push((id, children));
                }
                Outline::Feed(feed) => {
                    let (feed, is_back) = self.subscribe(feed)?;
                    if is_back {
                        places.remove(&feed);
                    }
                    if places.insert(feed) {
                        let is_followed = true;
                        new.push(self.forest.add(What::Place { feed, is_followed }));
                    }
                }
            }
        }
        let end = self.forest.inside(folder).len();
        self.forest.stand(&new, folder, end);
        for (id, children) in inner {
            self.add(children, Some(id), level + 1)?;
        }
        Ok(())
    }

    /// Gives the feed, and whether it was removed before and comes back now, without its old places.
    fn subscribe(&mut self, feed: &'a NewFeed) -> Result<(Uuid, bool), StoreError> {
        if let Some(id) = self.known.get(&feed.url) {
            return Ok((*id, false));
        }
        let site = feed.site.as_ref();
        let site = site.and_then(|site| shown_site(site, &feed.url));
        let site = site.as_ref().map(Url::as_str);
        let url = feed.url.as_str();
        let old: Option<Id> = self
            .tx
            .prepare_cached("SELECT id FROM feed WHERE url = ?1")?
            .query_row([url], |row| row.get(0))
            .optional()?;
        let id = old.as_ref().map_or_else(Uuid::now_v7, |Id(id)| *id);
        let title = old.map(|Id(id)| title_of(self.tx, id)).transpose()?;
        if title.is_none() {
            // Its own title comes with the first answer.
            self.tx
                .prepare_cached("INSERT INTO feed (id, url, title, site) VALUES (?1, ?2, '', ?3)")?
                .execute(params![Id(id), url, site])?;
        }
        self.known.insert(&feed.url, id);
        if !start_subscription(self.tx, id)? {
            self.added.present += 1;
            return Ok((id, false));
        }
        self.added.added += 1;
        let name = clean_name(feed.name.as_deref().unwrap_or_default());
        self.tx
            .prepare_cached("UPDATE subscription SET name = nullif(?2, '') WHERE feed_id = ?1")?
            .execute(params![Id(id), name])?;
        if title.is_none() {
            return Ok((id, false));
        }
        for place in self.removed.remove(&id).unwrap_or_default() {
            self.forest.forget(place);
        }
        // So that it is asked at once, as a new one.
        self.tx
            .prepare_cached("DELETE FROM fetch_state WHERE feed_id = ?1")?
            .execute([Id(id)])?;
        self.tx
            .prepare_cached("UPDATE feed SET site = ?2 WHERE id = ?1 AND site IS NULL")?
            .execute(params![Id(id), site])?;
        // Otherwise all its articles would be indexed again for nothing.
        if title != Some(title_of(self.tx, id)?) {
            search::renamed(self.tx, id)?;
        }
        Ok((id, true))
    }
}
