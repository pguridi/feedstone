//! Folders, and the places of feeds in them.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::address::with_plain_codes;
use super::feeds::{
    allowed_hosts, chosen_name, fill_site, is_at_home, is_private, private_page, shown_site,
    start_subscription, title_of,
};
use super::forest::{Forest, What};
use super::{Id, Link, Store, StoreError, collect_readable, is_spelling_of, or_missing, search};
use crate::extract::metadata::page_key;
use crate::opml::{MAX_LEVELS, clean_name, shown_name};
use crate::sources::looks_private;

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
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let added = add_outlines(&tx, outlines)?;
        tx.commit()?;
        Ok(added)
    }

    /// All folders and feeds, and how many private feeds were left out: see `PrivateAddresses`. The
    /// address of such a feed is not in it as a name or a site either. After several imports it can
    /// be more than fits into a file that `opml::read` takes. Nothing is left out for that, because
    /// other readers may take it: compare the length of what `opml::write` gives with
    /// `opml::MAX_FILE`.
    pub fn export(&self, include_private: bool) -> Result<(Vec<Outline>, u32), StoreError> {
        let conn = self.conn();
        let (feeds, private, left_out) = exported(&conn, include_private)?;
        let is_hidden = |url: &Url, is_link| !include_private && private.has(url, is_link);
        let tree = Forest::load(&conn)?.shown(None);
        Ok((to_outlines(tree, &feeds, &is_hidden), left_out as u32))
    }

    pub fn tree(&self) -> Result<Vec<Node>, StoreError> {
        Ok(Forest::load(&self.conn())?.shown(None))
    }

    /// Makes a folder at the end of another one, or of the top level.
    pub fn create_folder(&self, parent: Option<Uuid>, name: &str) -> Result<Uuid, StoreError> {
        let name = folder_name(name)?;
        self.change_folders(|_, forest| {
            let folder = forest.add(Uuid::now_v7(), What::Folder(name));
            forest.stand(&[folder], parent, forest.inside(parent).len())?;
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
                if forest.is_inside(folder, id) {
                    return Err(StoreError::NotAllowed);
                }
            }
            if before == Some(id) {
                return Ok(());
            }
            forest.leave(id);
            let at = before.and_then(|before| find(forest, before));
            forest.stand(&[id], folder, at.unwrap_or(forest.inside(folder).len()))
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
            let feeds = forest.places_in(Some(id)).into_iter();
            let double: HashMap<_, _> = feeds
                .filter_map(|(feed, place)| Some((place, *above.get(&feed)?)))
                .collect();
            let held = forest.inside(Some(id)).iter();
            let held: Vec<_> = held
                .map(|&id| Held {
                    id,
                    above: double.get(&id).copied().unwrap_or(id),
                })
                .collect();
            let mut moved = vec![];
            for held in &held {
                if held.above == held.id {
                    forest.leave(held.id);
                    moved.push(held.id);
                } else {
                    forest.remove(held.id);
                }
            }
            let mut beside = forest.inside(parent).iter();
            let at = beside.position(|other| *other == id).unwrap_or(0);
            forest.remove(id);
            forest.stand(&moved, parent, at)?;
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
            let above = forest.places_in(place);
            let is_there = |forest: &Forest, held: &Held| {
                forest.has(held.above) && forest.parent(held.above) == place
            };
            let own = removed.held.iter().filter(|held| is_there(forest, held));
            let mut feeds: HashSet<_> = own.filter_map(|held| forest.feed_at(held.above)).collect();
            let mut back = vec![];
            for held in &removed.held {
                let was_moved = held.above == held.id;
                if is_there(forest, held) {
                    if was_moved {
                        forest.leave(held.id);
                    } else if forest.has(held.id) {
                        continue;
                    } else {
                        forest.recall(tx, held.id)?;
                    }
                    back.push(held.id);
                } else if !forest.has(held.above)
                    && let Some((feed, position)) = merged_into(tx, held.above)?
                    && let Some(place) = above.get(&feed)
                    && feeds.insert(feed)
                {
                    // Either the merge put it where the other one was, or it stood there before and
                    // stays.
                    if was_moved && forest.position(*place) == position {
                        forest.leave(*place);
                        back.push(*place);
                    } else {
                        let is_followed = true;
                        let place = What::Place { feed, is_followed };
                        back.push(forest.add(Uuid::now_v7(), place));
                    }
                }
            }
            let parent = removed.parent.filter(|parent| forest.has(*parent));
            let at = if parent == removed.parent {
                forest.index_of(parent, &removed.position, removed.id)
            } else {
                forest.inside(parent).len()
            };
            forest.add(removed.id, What::Folder(removed.name.clone()));
            // With what it holds, so that all of it counts for the last level.
            forest.stand(&back, Some(removed.id), 0)?;
            forest.stand(&[removed.id], parent, at)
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

/// The feeds of an export, what else must not be in it, and how many feeds were left out.
fn exported(
    conn: &Connection,
    include_private: bool,
) -> rusqlite::Result<(HashMap<Uuid, NewFeed>, PrivateAddresses, usize)> {
    let mut statement = conn.prepare_cached(
        "SELECT feed.id, url, title, site, name, private,
             deleted_at IS NULL AS is_followed
         FROM feed
         JOIN subscription ON subscription.feed_id = feed.id",
    )?;
    let mut private = PrivateAddresses {
        hosts: allowed_hosts(conn)?,
        ..PrivateAddresses::default()
    };
    let feeds = statement.query_map([], |row| {
        let Link(url) = row.get("url")?;
        private.add(row, &url)?;
        if !row.get::<_, bool>("is_followed")? {
            return Ok(None);
        }
        let is_out = !include_private && is_private(row, &url)?;
        // Not the host of a feed without a title, which would be its name for ever.
        let names: [Option<String>; 2] = [or_missing(row, "name")?, or_missing(row, "title")?];
        let site: Option<Link> = or_missing(row, "site")?;
        Ok(Some((row.get::<_, Id>("id")?.0, url, names, site, is_out)))
    })?;
    let mut feeds: Vec<_> = collect_readable(feeds)?.0.into_iter().flatten().collect();
    let is_hidden = |url: &Url, is_link| !include_private && private.has(url, is_link);

    let all = feeds.len();
    feeds.retain(|(_, url, _, _, is_out)| !is_out && !is_hidden(url, true));
    let left_out = all - feeds.len();
    let feeds = feeds.into_iter().map(|(id, url, names, site, _)| {
        let mut names = names.iter().flatten();
        let site = site.and_then(|Link(site)| shown_site(&site, &url));
        let feed = NewFeed {
            name: names.find_map(|name| shown_name(name, Some(&url), is_hidden)),
            site: site.filter(|site| !is_hidden(site, true)),
            url,
        };
        (id, feed)
    });
    let feeds: HashMap<_, _> = feeds.collect();
    Ok((feeds, private, left_out))
}

/// The feeds that an export without the private ones has, and what else it would not say.
pub(super) fn shareable(
    conn: &Connection,
) -> rusqlite::Result<(Vec<(Uuid, Url)>, PrivateAddresses)> {
    let (feeds, private, _) = exported(conn, false)?;
    let feeds = feeds.into_iter().map(|(id, feed)| (id, feed.url));
    Ok((feeds.collect(), private))
}

/// The name of the first folder in which a feed stands, unless an export would not say it.
pub(super) fn first_folder(
    conn: &Connection,
    feed: Uuid,
    private: &PrivateAddresses,
) -> Result<Option<String>, StoreError> {
    fn find(nodes: &[Node], feed: Uuid) -> Option<&str> {
        nodes.iter().find_map(|node| match node {
            Node::Folder { name, children, .. } => {
                let is_it =
                    |node: &Node| matches!(node, Node::Feed { feed_id, .. } if *feed_id == feed);
                match children.iter().any(is_it) {
                    true => Some(&**name),
                    false => find(children, feed),
                }
            }
            Node::Feed { .. } => None,
        })
    }
    let nodes = Forest::load(conn)?.shown(None);
    let name = find(&nodes, feed);
    Ok(name.and_then(|name| shown_name(name, None, |url, is_link| private.has(url, is_link))))
}

/// `Store::add_outlines` in a transaction.
pub(super) fn add_outlines(tx: &Transaction, outlines: &[Outline]) -> Result<Added, StoreError> {
    let mut forest = Forest::load(tx)?;
    let mut import = Import {
        tx,
        removed: forest.unfollowed(),
        forest: &mut forest,
        known: HashMap::new(),
        added: Added::default(),
    };
    import.add(outlines, None)?;
    let added = import.added;
    forest.save(tx)?;
    Ok(added)
}

/// Never empty, though a folder from a file can be.
fn folder_name(name: &str) -> Result<String, StoreError> {
    let name = chosen_name(name);
    if name.is_empty() {
        return Err(StoreError::NotAllowed);
    }
    Ok(name)
}

/// The feed into which that of a removed place was merged, and the position that the place had. A
/// merge ends both the place and the subscription at one moment, and nothing else does.
fn merged_into(tx: &Transaction, place: Uuid) -> rusqlite::Result<Option<(Uuid, String)>> {
    let old = tx
        .prepare_cached(
            "SELECT url, position
             FROM folder_feed
             JOIN feed ON feed.id = folder_feed.feed_id
             JOIN subscription ON subscription.feed_id = feed.id
             WHERE folder_feed.id = ?1 AND subscription.deleted_at = folder_feed.deleted_at",
        )?
        .query_row([Id(place)], |row| {
            let url: Option<Link> = or_missing(row, 0)?;
            Ok(url.zip(or_missing(row, 1)?))
        })
        .optional()?;
    let Some((Link(old), position)) = old.flatten() else {
        return Ok(None);
    };
    let mut followed = tx.prepare_cached(
        "SELECT feed.id FROM feed JOIN subscription ON feed_id = feed.id
         WHERE url = ?1 AND deleted_at IS NULL",
    )?;
    // The other one differs by https, by one last slash, or by both.
    let path = old.path();
    let paths = [
        path,
        path.strip_suffix('/').unwrap_or(path),
        &format!("{path}/"),
    ];
    for scheme in [old.scheme(), "https"] {
        for path in paths {
            let mut other = old.clone();
            // Fails only for links that are not of the web.
            let _ = other.set_scheme(scheme);
            other.set_path(path);
            let feed = followed.query_row([other.as_str()], |row| row.get(0));
            if let Some(Id(feed)) = feed.optional()?
                && is_spelling_of(&other, &old)
            {
                return Ok(Some((feed, position)));
            }
        }
    }
    Ok(None)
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

/// The addresses that an export must not have: those of private feeds in any spelling, also when the
/// feed was removed, those with a secret, and those on this computer or the home network.
#[derive(Default)]
pub(super) struct PrivateAddresses {
    /// What keeps out a feed, whoever has it: see `private_page`, and `plain_page` for how it is written.
    pages: HashSet<String>,
    /// The `plain_page` of every feed. A name that is one of them is an address, also without a scheme.
    feeds: HashSet<String>,
    /// Those that the user allowed for a feed, because they are on the home network.
    hosts: HashSet<String>,
}

/// The `page_key`, equal also when only one of two addresses has a code such as `%7E` for a sign.
fn plain_page(url: &Url) -> String {
    with_plain_codes(&page_key(url)).into_owned()
}

impl PrivateAddresses {
    fn add(&mut self, row: &Row, url: &Url) -> rusqlite::Result<()> {
        let page = private_page(row, url)?;
        self.pages
            .extend(page.map(|page| with_plain_codes(&page).into_owned()));
        self.feeds.insert(plain_page(url));
        Ok(())
    }

    /// Those at home count only as a whole link, because "10" and "localhost" are ordinary names too.
    /// So is "me@home", unless a feed is there. A whole link with a secret is not decided here: it can be
    /// the address of a feed that the user made public, and `shown_name` hides it as a name.
    fn has(&self, url: &Url, is_link: bool) -> bool {
        let page = plain_page(url);
        self.pages.contains(&page)
            || match is_link {
                true => is_at_home(url, &self.hosts),
                false => looks_private(url) && self.feeds.contains(&page),
            }
    }
}

/// The tree without the feeds that `feeds` has not.
fn to_outlines(
    tree: Vec<Node>,
    feeds: &HashMap<Uuid, NewFeed>,
    is_hidden: &impl Fn(&Url, bool) -> bool,
) -> Vec<Outline> {
    let outlines = tree.into_iter().filter_map(|node| match node {
        Node::Folder { name, children, .. } => Some(Outline::Folder {
            name: shown_name(&name, None, is_hidden).unwrap_or_default(),
            children: to_outlines(children, feeds, is_hidden),
        }),
        Node::Feed { feed_id, .. } => feeds.get(&feed_id).cloned().map(Outline::Feed),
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
    /// Adds outlines to a folder, behind what is there.
    fn add(&mut self, outlines: &'a [Outline], folder: Option<Uuid>) -> Result<(), StoreError> {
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
                    let name = clean_name(name);
                    let same = old.get_mut(&name).and_then(VecDeque::pop_front);
                    let id = same.unwrap_or_else(|| {
                        let id = self.forest.add(Uuid::now_v7(), What::Folder(name));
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
                        let place = What::Place { feed, is_followed };
                        new.push(self.forest.add(Uuid::now_v7(), place));
                    }
                }
            }
        }
        let end = self.forest.inside(folder).len();
        self.forest.stand(&new, folder, end)?;
        for (id, children) in inner {
            self.add(children, Some(id))?;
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
        if !start_subscription(self.tx, id, feed.site.as_ref())? {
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
        fill_site(self.tx, id, site)?;
        // Otherwise all its articles would be indexed again for nothing.
        if title != Some(title_of(self.tx, id)?) {
            search::renamed(self.tx, id)?;
        }
        Ok((id, true))
    }
}
