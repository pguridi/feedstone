//! The tree of folders and places in memory: read and repaired at once, changed, and then stored.

use std::collections::{HashMap, HashSet};
use std::iter::successors;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;

use super::address::is_followed;
use super::folders::Node;
use super::position::{is_valid, run_between};
use super::{Id, StoreError, Time, collect_readable, or_missing, readable};
use crate::opml::MAX_LEVELS;

/// The tree as it is shown. Reading never fails because of what sync or damage left: what stands in a
/// folder that is gone, in a circle or below the last level is at the top level, and so is a feed
/// without a place. `save` stores these repairs with the changes.
#[derive(Default)]
pub(super) struct Forest {
    nodes: HashMap<Uuid, Stored>,
    /// What stands in each folder in order. `None` is the top level.
    inside: HashMap<Option<Uuid>, Vec<Uuid>>,
    /// Differ from what is stored. One can be here twice.
    changed: Vec<Uuid>,
    removed: Vec<(Uuid, What)>,
    /// The rows of places that cannot be shown.
    broken: Vec<i64>,
}

struct Stored {
    parent: Option<Uuid>,
    position: String,
    what: What,
}

/// A folder or the place of a feed.
#[derive(Clone, Debug)]
pub(super) enum What {
    Folder(String),
    Place {
        feed: Uuid,
        /// The places of a feed that was removed stay for its return, and are not shown.
        is_followed: bool,
    },
}

impl Forest {
    pub fn load(conn: &Connection) -> rusqlite::Result<Forest> {
        let mut forest = Forest::default();
        forest.load_folders(conn)?;
        forest.break_circles();
        forest.limit_levels();
        let without_place = forest.load_places(conn)?;
        forest.sort(without_place);
        Ok(forest)
    }

    fn load_folders(&mut self, conn: &Connection) -> rusqlite::Result<()> {
        let mut statement = conn.prepare_cached(
            "SELECT id, parent_id, name, position FROM folder WHERE deleted_at IS NULL",
        )?;
        let folders = statement.query_map([], |row| {
            let folder = Stored {
                // One that is damaged leads nowhere.
                parent: readable(row.get(1))?
                    .unwrap_or(Some(Id(Uuid::nil())))
                    .map(|Id(id)| id),
                position: or_missing(row, 3)?.unwrap_or_default(),
                what: What::Folder(or_missing(row, 2)?.unwrap_or_default()),
            };
            Ok((row.get::<_, Id>(0)?.0, folder))
        })?;
        self.nodes = collect_readable(folders)?.0.into_iter().collect();
        for id in self.sorted_ids() {
            if self.nodes[&id]
                .parent
                .is_some_and(|parent| !self.has(parent))
            {
                self.lift(id);
            }
        }
        Ok(())
    }

    fn sorted_ids(&self) -> Vec<Uuid> {
        let mut ids: Vec<_> = self.nodes.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// Puts a folder at the top level.
    fn lift(&mut self, id: Uuid) {
        self.node(id).parent = None;
        self.changed.push(id);
    }

    fn node(&mut self, id: Uuid) -> &mut Stored {
        self.nodes.get_mut(&id).expect("a node that was found")
    }

    /// Folders that stand inside each other are at the top level with the one of the lowest ID.
    fn break_circles(&mut self) {
        let mut safe = HashSet::new();
        for id in self.sorted_ids() {
            let mut way = vec![];
            let mut next = Some(id);
            while let Some(id) = next.filter(|id| !safe.contains(id)) {
                if let Some(start) = way.iter().position(|seen| *seen == id) {
                    let lowest = way[start..].iter().min();
                    self.lift(*lowest.unwrap_or(&id));
                    break;
                }
                way.push(id);
                next = self.nodes[&id].parent;
            }
            safe.extend(way);
        }
    }

    fn limit_levels(&mut self) {
        let mut inside: HashMap<_, Vec<_>> = HashMap::new();
        for (id, folder) in &self.nodes {
            inside.entry(folder.parent).or_default().push(*id);
        }
        let top = inside.remove(&None).unwrap_or_default();
        let mut open: Vec<_> = top.into_iter().map(|id| (id, 1)).collect();
        while let Some((id, mut level)) = open.pop() {
            if level > MAX_LEVELS {
                self.lift(id);
                level = 1;
            }
            let children = inside.remove(&Some(id)).unwrap_or_default();
            open.extend(children.into_iter().map(|id| (id, level + 1)));
        }
    }

    /// Gives the feeds without a place, in the order in which they were added.
    fn load_places(&mut self, conn: &Connection) -> rusqlite::Result<Vec<Uuid>> {
        let mut statement = conn.prepare_cached(
            "SELECT feed_id, added_at FROM subscription WHERE deleted_at IS NULL",
        )?;
        let followed = statement.query_map([], |row| {
            // Fixed length, so it sorts as text.
            let added_at: Option<String> = or_missing(row, 1)?;
            Ok((row.get::<_, Id>(0)?.0, added_at))
        })?;
        let mut homeless: HashMap<_, _> = collect_readable(followed)?.0.into_iter().collect();
        let followed: HashSet<_> = homeless.keys().copied().collect();

        let mut statement = conn.prepare_cached(
            "SELECT rowid, id, folder_id, feed_id, position FROM folder_feed
             WHERE deleted_at IS NULL",
        )?;
        let rows = statement.query_map([], |row| {
            let id: Option<Id> = readable(row.get(1))?;
            let folder: Option<Option<Id>> = readable(row.get(2))?;
            let feed: Option<Id> = readable(row.get(3))?;
            let position = or_missing(row, 4)?.unwrap_or_default();
            Ok((row.get(0)?, id, folder, feed, position))
        })?;
        let mut places = vec![];
        for row in rows {
            let (row, id, folder, feed, position) = row?;
            let (Some(Id(id)), Some(Id(feed))) = (id, feed) else {
                self.broken.push(row);
                continue;
            };
            let folder = folder.map(|folder| folder.map(|Id(id)| id));
            let is_there = folder.is_some_and(|folder| folder.is_none_or(|id| self.has(id)));
            let parent = folder.flatten().filter(|_| is_there);
            let what = What::Place {
                feed,
                is_followed: followed.contains(&feed),
            };
            let place = Stored {
                parent,
                position,
                what,
            };
            places.push((!is_there, id, row, feed, place));
        }
        // Of two for one folder, the one that was there stays, or else the one with the lower ID.
        places.sort_unstable_by_key(|(is_lost, id, ..)| (*is_lost, *id));
        let mut taken = HashSet::new();
        for (is_lost, id, row, feed, place) in places {
            if !taken.insert((place.parent, feed)) {
                self.broken.push(row);
                continue;
            }
            homeless.remove(&feed);
            self.nodes.insert(id, place);
            if is_lost {
                self.changed.push(id);
            }
        }

        let mut homeless: Vec<_> = homeless.into_iter().collect();
        homeless.sort_unstable_by(|(a, a_added), (b, b_added)| (a_added, a).cmp(&(b_added, b)));
        Ok(homeless.into_iter().map(|(feed, _)| feed).collect())
    }

    /// Puts all in order, with these feeds at the end of the top level, and gives a position to each
    /// that has none it can keep.
    fn sort(&mut self, without_place: Vec<Uuid>) {
        for (id, node) in &self.nodes {
            self.inside.entry(node.parent).or_default().push(*id);
        }
        for beside in self.inside.values_mut() {
            beside.sort_unstable_by_key(|id| (&self.nodes[id].position, *id));
        }
        for feed in without_place {
            let what = What::Place {
                feed,
                is_followed: true,
            };
            // The screens know it by the ID of the feed.
            self.nodes.insert(feed, Stored::new(what));
            self.inside.entry(None).or_default().push(feed);
        }
        for beside in self.inside.values() {
            let mut at = 0;
            while at < beside.len() {
                let is_kept = |id: &Uuid| is_valid(&self.nodes[id].position);
                let next = beside[at..].iter().position(is_kept);
                let next = next.map_or(beside.len(), |next| at + next);
                let position = |at: usize| Some(&*self.nodes[beside.get(at)?].position);
                let after = at.checked_sub(1).and_then(position);
                let run = run_between(after, position(next), next - at);
                for (id, position) in beside[at..next].iter().zip(run) {
                    if let Some(node) = self.nodes.get_mut(id) {
                        node.position = position;
                    }
                    self.changed.push(*id);
                }
                at = next + 1;
            }
        }
    }

    /// What is shown in a folder, with all that is inside it.
    pub fn shown(&self, folder: Option<Uuid>) -> Vec<Node> {
        let nodes = self.inside(folder).iter();
        let shown = nodes.filter_map(|&id| match &self.nodes[&id].what {
            What::Folder(name) => Some(Node::Folder {
                id,
                name: name.clone(),
                children: self.shown(Some(id)),
            }),
            What::Place { feed, is_followed } => {
                is_followed.then_some(Node::Feed { id, feed_id: *feed })
            }
        });
        shown.collect()
    }

    /// The feeds that are followed in a folder and in those inside it.
    pub fn feeds_in(&self, folder: Uuid) -> Result<HashSet<Uuid>, StoreError> {
        self.folder(folder)?;
        let mut feeds = HashSet::new();
        let mut open = vec![folder];
        while let Some(folder) = open.pop() {
            for id in self.inside(Some(folder)) {
                match &self.nodes[id].what {
                    What::Folder(_) => open.push(*id),
                    What::Place { feed, is_followed } if *is_followed => {
                        feeds.insert(*feed);
                    }
                    What::Place { .. } => {}
                }
            }
        }
        Ok(feeds)
    }

    /// Each folder, with the feeds of `feeds_in`.
    pub fn feeds_of_folders(&self) -> impl Iterator<Item = (Uuid, HashSet<Uuid>)> {
        let ids = self.nodes.keys();
        ids.filter_map(|id| Some((*id, self.feeds_in(*id).ok()?)))
    }

    pub fn has(&self, id: Uuid) -> bool {
        self.nodes.contains_key(&id)
    }

    /// The name of a folder.
    pub fn folder(&self, id: Uuid) -> Result<&str, StoreError> {
        match self.nodes.get(&id).map(|node| &node.what) {
            Some(What::Folder(name)) => Ok(name),
            _ => Err(StoreError::NotFound),
        }
    }

    /// The feed that stands at a place. One that was removed has no places that can be changed.
    pub fn feed_at(&self, id: Uuid) -> Option<Uuid> {
        match self.nodes.get(&id)?.what {
            What::Place { feed, is_followed } if is_followed => Some(feed),
            _ => None,
        }
    }

    pub fn inside(&self, folder: Option<Uuid>) -> &[Uuid] {
        self.inside.get(&folder).map_or(&[], Vec::as_slice)
    }

    pub fn parent(&self, id: Uuid) -> Option<Uuid> {
        self.nodes.get(&id)?.parent
    }

    /// Where in a folder a node with this position and ID would be, in the order of `sort`.
    pub fn index_of(&self, folder: Option<Uuid>, position: &str, id: Uuid) -> usize {
        let beside = self.inside(folder);
        beside.partition_point(|other| (self.position(*other), *other) < (position, id))
    }

    pub fn position(&self, id: Uuid) -> &str {
        &self.nodes[&id].position
    }

    /// The places of the feeds in a folder, those of removed ones too. None from the folders inside.
    pub fn places_in(&self, folder: Option<Uuid>) -> HashMap<Uuid, Uuid> {
        let places = self.inside(folder).iter();
        let places = places.filter_map(|id| match self.nodes[id].what {
            What::Place { feed, .. } => Some((feed, *id)),
            What::Folder(_) => None,
        });
        places.collect()
    }

    /// The places of the feeds that were removed.
    pub fn unfollowed(&self) -> HashMap<Uuid, Vec<Uuid>> {
        let mut places: HashMap<_, Vec<_>> = HashMap::new();
        for (id, node) in &self.nodes {
            if let What::Place { feed, is_followed } = node.what
                && !is_followed
            {
                places.entry(feed).or_default().push(*id);
            }
        }
        places
    }

    pub fn has_other_place(&self, id: Uuid, feed: Uuid) -> bool {
        self.nodes.iter().any(|(other, node)| {
            matches!(node.what, What::Place { feed: its, .. } if its == feed) && *other != id
        })
    }

    /// A folder and those it is inside of, from the inner to the outer.
    fn way_up(&self, folder: Option<Uuid>) -> impl Iterator<Item = Uuid> {
        successors(folder, |id| self.parent(*id))
    }

    /// How deep a folder is, from 1. The top level is 0.
    pub fn level(&self, folder: Option<Uuid>) -> Result<usize, StoreError> {
        if let Some(id) = folder {
            self.folder(id)?;
        }
        Ok(self.way_up(folder).count())
    }

    /// How many levels a node needs. A place needs none.
    pub fn height(&self, id: Uuid) -> usize {
        if self.folder(id).is_err() {
            return 0;
        }
        let inside = self.inside(Some(id)).iter();
        1 + inside.map(|id| self.height(*id)).max().unwrap_or(0)
    }

    /// Whether a folder is this node or inside it.
    pub fn is_inside(&self, folder: Option<Uuid>, id: Uuid) -> bool {
        self.way_up(folder).any(|folder| folder == id)
    }

    /// Adds a node with this ID, which stands nowhere yet.
    pub fn add(&mut self, id: Uuid, what: What) -> Uuid {
        self.nodes.insert(id, Stored::new(what));
        id
    }

    /// Brings back a place that was removed. It stands nowhere yet.
    pub fn recall(&mut self, tx: &Transaction, id: Uuid) -> Result<(), StoreError> {
        let feed: Option<Id> = tx
            .prepare_cached("SELECT feed_id FROM folder_feed WHERE id = ?1")?
            .query_row([Id(id)], |row| row.get(0))
            .optional()?;
        let Id(feed) = feed.ok_or(StoreError::NotFound)?;
        let is_followed = is_followed(tx, feed)?;
        self.add(id, What::Place { feed, is_followed });
        Ok(())
    }

    pub fn rename(&mut self, folder: Uuid, name: String) {
        self.node(folder).what = What::Folder(name);
        self.changed.push(folder);
    }

    /// Puts nodes that stand nowhere into a folder, in this order, before the one that is `at` there
    /// now. Those with the same position as the one before them move on. Nothing may come to stand
    /// below the last level.
    pub fn stand(
        &mut self,
        nodes: &[Uuid],
        folder: Option<Uuid>,
        at: usize,
    ) -> Result<(), StoreError> {
        let height = nodes.iter().map(|id| self.height(*id)).max().unwrap_or(0);
        if self.level(folder)? + height > MAX_LEVELS {
            return Err(StoreError::NotAllowed);
        }
        let beside = self.inside.entry(folder).or_default();
        let position = |id: Option<&Uuid>| Some(&*self.nodes[id?].position);
        let after = position(at.checked_sub(1).and_then(|at| beside.get(at)));
        let is_equal = |id: &&Uuid| position(Some(*id)) <= after;
        let equal = beside[at..].iter().take_while(is_equal).count();
        let count = nodes.len() + equal;
        let run = run_between(after, position(beside.get(at + equal)), count);
        beside.splice(at..at, nodes.iter().copied());
        let moved = beside[at..at + count].to_vec();
        for (id, position) in moved.into_iter().zip(run) {
            let node = self.node(id);
            node.parent = folder;
            node.position = position;
            self.changed.push(id);
        }
        Ok(())
    }

    /// Takes a node out of its folder, to stand elsewhere.
    pub fn leave(&mut self, id: Uuid) {
        let parent = self.parent(id);
        if let Some(beside) = self.inside.get_mut(&parent) {
            beside.retain(|other| *other != id);
        }
    }

    /// Takes a node away without a trace, for a row that somebody else removes.
    pub fn forget(&mut self, id: Uuid) -> Option<What> {
        self.leave(id);
        Some(self.nodes.remove(&id)?.what)
    }

    pub fn remove(&mut self, id: Uuid) {
        if let Some(what) = self.forget(id) {
            self.removed.push((id, what));
        }
    }

    /// Stores what differs. Nothing is written when nothing does.
    pub fn save(self, tx: &Transaction) -> rusqlite::Result<()> {
        let now = Time(Timestamp::now());
        // First, so that another place can take theirs.
        for row in &self.broken {
            tx.prepare_cached(
                "UPDATE folder_feed SET
                     deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
                 WHERE rowid = ?1",
            )?
            .execute(params![row, now])?;
        }
        for (id, what) in &self.removed {
            let sql = match what {
                What::Folder(_) => {
                    "UPDATE folder SET
                         deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
                     WHERE id = ?1"
                }
                What::Place { .. } => {
                    "UPDATE folder_feed SET
                         deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
                     WHERE id = ?1"
                }
            };
            tx.prepare_cached(sql)?.execute(params![Id(*id), now])?;
        }
        // A folder may be stored before the one that it stands in. Ends with the transaction.
        tx.pragma_update(None, "defer_foreign_keys", true)?;
        let mut stored = HashSet::new();
        for id in &self.changed {
            let Some(node) = self.nodes.get(id).filter(|_| stored.insert(id)) else {
                continue;
            };
            let parent = node.parent.map(Id);
            match &node.what {
                What::Folder(name) => tx
                    .prepare_cached(
                        "INSERT INTO folder (id, parent_id, name, position, updated_at, device_id)
                         VALUES (?1, ?2, ?3, ?4, ?5, (SELECT id FROM device))
                         ON CONFLICT (id) DO UPDATE SET
                             parent_id = excluded.parent_id,
                             name = excluded.name,
                             position = excluded.position,
                             updated_at = excluded.updated_at,
                             device_id = excluded.device_id,
                             deleted_at = NULL",
                    )?
                    .execute(params![Id(*id), parent, name, node.position, now])?,
                What::Place { feed, .. } => tx
                    .prepare_cached(
                        "INSERT INTO folder_feed
                             (id, folder_id, feed_id, position, updated_at, device_id)
                         VALUES (?1, ?2, ?3, ?4, ?5, (SELECT id FROM device))
                         ON CONFLICT (id) DO UPDATE SET
                             folder_id = excluded.folder_id,
                             feed_id = excluded.feed_id,
                             position = excluded.position,
                             updated_at = excluded.updated_at,
                             device_id = excluded.device_id,
                             deleted_at = NULL",
                    )?
                    .execute(params![Id(*id), parent, Id(*feed), node.position, now])?,
            };
        }
        Ok(())
    }
}

impl Stored {
    /// Without a place, which `stand` gives.
    fn new(what: What) -> Stored {
        Stored {
            parent: None,
            position: String::new(),
            what,
        }
    }
}
