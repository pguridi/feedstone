//! What is sent to FreshRSS and Miniflux, and what is read of their answers. It touches no network.
//!
//! Every answer is outside content. Only IDs, marks, addresses and names come out of here, and of an
//! article only its marks, its date and hashes. How the two servers differ is in `docs/research/google-reader-servers.md`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::Hash;

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, SeqAccess, Visitor};
use serde_json::value::RawValue;
use url::{Url, form_urlencoded};

use crate::extract::metadata::{decode, plain, start_of, without_login, without_tracking};
use crate::hash::fnv1a;
use crate::opml::{clean_name, shown_name, web_address};

/// The largest answers, in bytes after they are unpacked.
const MAX_SMALL_ANSWER: usize = 100_000;
const MAX_LIST_ANSWER: usize = 5_000_000;
const MAX_ITEMS_ANSWER: usize = 30_000_000;
/// How many articles one request asks for, and how many it changes.
const ITEMS_AT_ONCE: usize = 100;
pub(super) const CHANGES_AT_ONCE: usize = 250;
/// How many articles of an answer are read. It should have only those that were asked for.
const MAX_ITEMS: usize = 1_000;
const MAX_FEEDS: usize = 5_000;
/// How many IDs one page has. Miniflux gives no more, and FreshRSS gives 20 if we do not say.
const PAGE: usize = 10_000;
const MAX_PAGES: usize = 10;
/// How many IDs of a list are kept.
const MAX_NEWEST: usize = 10_000;
const MAX_IDS: usize = 50_000;
/// How many folders, labels and marks of one feed or article are read, and how many of its links.
const MAX_CATEGORIES: usize = 1_000;
const MAX_LINKS: usize = 10;
/// The longest ID of a feed or a page, and the longest login or token, in bytes.
const MAX_ID: usize = 64;
const MAX_SECRET: usize = 1_000;
/// How much of a title is read, in bytes, and how much of what is left is compared, in characters. Our own
/// titles are cut at 500 characters.
const MAX_TITLE_READ: usize = 2_000;
const MAX_TITLE: usize = 200;
/// How far the dates of one article may be apart here and there, in seconds. Without an offset in the feed,
/// each reader chooses its own.
const MAX_APART: u64 = 12 * 60 * 60;
/// How many of our articles may share a link and a title. With more, none of them is meant.
const MAX_TWINS: usize = 100;

/// What stands before an ID in its long form.
const LONG_ID: &str = "tag:google.com,2005:reader/item/";
const ALL: &str = "user/-/state/com.google/reading-list";
const READ: &str = "user/-/state/com.google/read";
const STARRED: &str = "user/-/state/com.google/starred";
/// What FreshRSS writes on an article of a feed that the user hid everywhere. No list has such articles.
const HIDDEN: &str = "user/-/state/org.freshrss/hidden";
/// The places of feeds in FreshRSS whose articles are in [`ALL`].
const IN_MAIN_STREAM: [&str; 2] = ["main", "important"];

/// Which server it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    FreshRss,
    Miniflux,
}

/// An article there. Both servers count them with whole numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(pub i64);

impl ItemId {
    /// Reads the decimal form, which lists have, and the long one, which stands beside contents. Hex
    /// digits without what makes them the long form are refused, because some of them look decimal.
    pub fn parse(text: &str) -> Option<ItemId> {
        if let Some(hex) = text.strip_prefix(LONG_ID) {
            let is_hex = hex.len() == 16 && hex.bytes().all(|byte| byte.is_ascii_hexdigit());
            let bits = is_hex.then(|| u64::from_str_radix(hex, 16).ok())??;
            return Some(ItemId(bits.cast_signed()));
        }
        // Rust would also take a plus.
        (!text.starts_with('+')).then(|| text.parse().ok().map(ItemId))?
    }
}

/// A feed there, such as `feed/5`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FeedId(String);

impl FeedId {
    pub fn parse(text: &str) -> Option<FeedId> {
        let number = text.strip_prefix("feed/")?;
        let is_good = text.len() <= MAX_ID && !number.is_empty() && number.bytes().all(is_id_sign);
        is_good.then(|| FeedId(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_id_sign(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte)
}

/// What is the same here and there for an article.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    Read,
    Saved,
}

impl Mark {
    pub const ALL: [Mark; 2] = [Mark::Read, Mark::Saved];
}

/// What [`authorization`] needs. It has no `Debug`, because it opens the account.
pub struct Login(String);

/// What each change needs beside the login. It has no `Debug` either.
pub struct Token(String);

/// What must go with a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    /// Only for the login itself.
    Nothing,
    /// The header of [`authorization`].
    Login,
    /// That header, and the token in the form.
    LoginAndToken,
}

/// A request without the address of the server. It has no `Debug`, because it can hold the password.
pub struct Request {
    /// Below the address of the server.
    pub path: &'static str,
    /// The most bytes to accept, counted after decompression.
    pub max_bytes: usize,
    pub needs: Needs,
    query: Vec<(&'static str, String)>,
    /// Only for a `POST`.
    form: Option<Vec<(&'static str, String)>>,
}

impl Request {
    fn get(path: &'static str, query: Vec<(&'static str, String)>, max_bytes: usize) -> Request {
        Request {
            path,
            max_bytes,
            query,
            form: None,
            needs: Needs::Login,
        }
    }

    fn post(path: &'static str, form: Vec<(&'static str, String)>, max_bytes: usize) -> Request {
        Request {
            path,
            max_bytes,
            query: vec![],
            form: Some(form),
            needs: Needs::LoginAndToken,
        }
    }

    pub fn query(&self) -> Option<String> {
        (!self.query.is_empty()).then(|| encoded(&self.query))
    }

    /// The form of a `POST`, or `None` for a `GET`. The token is given here and not kept, so that the
    /// same request can be sent again with a new one. It must be there when the request [`Needs`] it:
    /// FreshRSS would also take a change without one.
    pub fn body(&self, token: Option<&Token>) -> Result<Option<String>, NoToken> {
        let Some(form) = &self.form else {
            return Ok(None);
        };
        let mut body = encoded(form);
        if self.needs == Needs::LoginAndToken {
            let Token(token) = token.ok_or(NoToken)?;
            body.push('&');
            body += &encoded(&[("T", token.clone())]);
        }
        Ok(Some(body))
    }
}

/// A request that needs a token was to be sent without one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a request without its token")]
pub struct NoToken;

fn encoded(pairs: &[(&'static str, String)]) -> String {
    let mut form = form_urlencoded::Serializer::new(String::new());
    form.extend_pairs(pairs).finish()
}

fn as_json() -> (&'static str, String) {
    ("output", "json".into())
}

/// Asks for the login that [`authorization`] needs. It is the only request with the password.
pub fn login(name: &str, password: &str) -> Request {
    let form = vec![("Email", name.into()), ("Passwd", password.into())];
    Request {
        needs: Needs::Nothing,
        ..Request::post("/accounts/ClientLogin", form, MAX_SMALL_ANSWER)
    }
}

/// The header `Authorization` for every other request.
pub fn authorization(login: &Login) -> String {
    format!("GoogleLogin auth={}", login.0)
}

pub fn token() -> Request {
    Request::get("/reader/api/0/token", vec![], MAX_SMALL_ANSWER)
}

pub fn feeds() -> Request {
    let path = "/reader/api/0/subscription/list";
    Request::get(path, vec![as_json()], MAX_LIST_ANSWER)
}

/// All categories, also those without a feed, which the list of feeds does not show.
pub fn categories() -> Request {
    let path = "/reader/api/0/tag/list";
    Request::get(path, vec![as_json()], MAX_LIST_ANSWER)
}

/// Adds a feed. Whether it is there then, only the list of feeds tells. `None` for an address with a
/// login, which must not leave this computer.
pub fn add_feed(feed: &Url, folder: Option<&str>) -> Option<Request> {
    if without_login(feed.clone()) != *feed {
        return None;
    }
    let mut form = vec![("ac", "subscribe".into()), ("s", format!("feed/{feed}"))];
    let folder = folder.map(clean_name).filter(|name| !name.is_empty());
    form.extend(folder.map(|name| ("a", format!("user/-/label/{name}"))));
    let path = "/reader/api/0/subscription/edit";
    Some(Request::post(path, form, MAX_SMALL_ANSWER))
}

/// Asks for some articles with their marks, and reads the answer.
pub struct ItemsRequest<'a> {
    pub request: Request,
    ids: &'a [ItemId],
}

/// Asks for articles in groups.
pub fn items(ids: &[ItemId]) -> impl Iterator<Item = ItemsRequest<'_>> {
    ids.chunks(ITEMS_AT_ONCE).map(|ids| {
        let form = [as_json()].into_iter().chain(id_values(ids)).collect();
        let path = "/reader/api/0/stream/items/contents";
        ItemsRequest {
            request: Request::post(path, form, MAX_ITEMS_ANSWER),
            ids,
        }
    })
}

/// Sets a mark or takes it away, in groups. Both servers say `OK` also for an article that they do
/// not have, so only the article itself tells whether it worked.
pub fn set_mark(
    ids: &[ItemId],
    mark: Mark,
    is_set: bool,
) -> impl Iterator<Item = (&[ItemId], Request)> {
    let change = if is_set { "a" } else { "r" };
    let state = match mark {
        Mark::Read => READ,
        Mark::Saved => STARRED,
    };
    ids.chunks(CHANGES_AT_ONCE).map(move |group| {
        let form = [(change, state.into())].into_iter();
        let form = form.chain(id_values(group)).collect();
        let path = "/reader/api/0/edit-tag";
        (group, Request::post(path, form, MAX_SMALL_ANSWER))
    })
}

fn id_values(ids: &[ItemId]) -> impl Iterator<Item = (&'static str, String)> {
    ids.iter().map(|id| ("i", id.0.to_string()))
}

/// The server said something else than what was asked: an error page, an answer that is cut, or `[]`
/// for a call that it does not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not the answer of a sync server")]
pub struct BadAnswer;

/// The login for [`authorization`], and which server gave it. Only these two are known, so an answer that
/// is neither like the one of FreshRSS nor like that of Miniflux is an error.
pub fn read_login(body: &str) -> Result<(Login, Kind), BadAnswer> {
    let kind = match (value_of(body, "SID="), value_of(body, "LSID=")) {
        (_, Some("null")) => Kind::FreshRss,
        (Some(id), Some(same)) if id == same && !id.is_empty() => Kind::Miniflux,
        _ => return Err(BadAnswer),
    };
    let login = value_of(body, "Auth=").and_then(secret);
    Ok((login.map(Login).ok_or(BadAnswer)?, kind))
}

/// What stands behind a name, if that begins exactly one line.
fn value_of<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let mut values = body.lines().filter_map(|line| line.strip_prefix(name));
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

pub fn read_token(body: &str) -> Result<Token, BadAnswer> {
    // The token of Miniflux begins with a name, which can have any letters.
    let is_other = body.trim_start().starts_with(['<', '[', '{']);
    let token = secret(body).filter(|_| !is_other);
    token.map(Token).ok_or(BadAnswer)
}

/// One line that can stand in a header.
fn secret(text: &str) -> Option<String> {
    let text = text.trim();
    let is_good = (1..=MAX_SECRET).contains(&text.len()) && !text.contains(char::is_control);
    is_good.then(|| text.to_string())
}

/// The answer to a change. See [`set_mark`] and [`add_feed`] for what it is worth.
pub fn read_ok(body: &str) -> Result<(), BadAnswer> {
    (body.trim() == "OK").then_some(()).ok_or(BadAnswer)
}

/// The first `MAX` values of a list, each as it is written, so that a damaged one costs no other.
/// The rest never takes memory.
struct Limited<'a, const MAX: usize> {
    values: Vec<&'a RawValue>,
    is_cut: bool,
}

impl<'de: 'a, 'a, const MAX: usize> Deserialize<'de> for Limited<'a, MAX> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ListVisitor<const MAX: usize>;

        impl<'de, const MAX: usize> Visitor<'de> for ListVisitor<MAX> {
            type Value = Limited<'de, MAX>;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a list")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while values.len() < MAX
                    && let Some(value) = list.next_element()?
                {
                    values.push(value);
                }
                let is_cut = list.next_element::<IgnoredAny>()?.is_some();
                IgnoredAny.visit_seq(list)?;
                Ok(Limited { values, is_cut })
            }
        }

        deserializer.deserialize_seq(ListVisitor::<MAX>)
    }
}

/// Reads an object. `serde` would also take a list, with the fields in their order.
fn object<'a, T: Deserialize<'a>>(json: &'a str) -> Option<T> {
    let is_object = json.trim_start().starts_with('{');
    is_object.then(|| serde_json::from_str(json).ok())?
}

/// The value of a field. One of another type counts as missing.
fn value<'a, T: Deserialize<'a>>(field: Option<&'a RawValue>) -> Option<T> {
    serde_json::from_str(field?.get()).ok()
}

fn text(field: Option<&RawValue>) -> Option<String> {
    value(field)
}

/// A list of articles. It only says where to look, because it can be cut or old.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Newest,
    Unread,
    Saved,
}

/// The IDs of a list, page by page.
pub struct IdList {
    list: List,
    ids: Vec<ItemId>,
    seen: HashSet<ItemId>,
    pages: usize,
    /// What the server calls the next page.
    next: Option<String>,
    /// Whether the server named more than what is here.
    is_cut: bool,
}

#[derive(Deserialize)]
struct IdPage<'a> {
    #[serde(borrow, rename = "itemRefs")]
    refs: Limited<'a, MAX_IDS>,
    continuation: Option<String>,
}

#[derive(Deserialize)]
struct WithId<'a> {
    #[serde(borrow)]
    id: Option<&'a RawValue>,
}

impl IdList {
    pub fn new(list: List) -> IdList {
        IdList {
            list,
            ids: vec![],
            seen: HashSet::new(),
            pages: 0,
            next: None,
            is_cut: false,
        }
    }

    /// Whether an article that is not here is not in the list of the server.
    fn is_whole(&self) -> bool {
        self.pages > 0 && self.next.is_none() && !self.is_cut
    }

    pub fn ids(&self) -> &[ItemId] {
        &self.ids
    }

    /// How many more IDs are kept.
    fn room(&self) -> usize {
        let max = match self.list {
            List::Newest => MAX_NEWEST,
            List::Unread | List::Saved => MAX_IDS,
        };
        max - self.ids.len()
    }

    /// Asks for the next page. `None` when the list has ended or is long enough.
    pub fn request(&self) -> Option<Request> {
        let is_first = self.pages == 0;
        let is_over = !is_first && self.next.is_none();
        if is_over || self.pages >= MAX_PAGES || self.room() == 0 {
            return None;
        }
        // FreshRSS answers with all articles when it does not know a stream, so these are fixed.
        let stream = match self.list {
            List::Newest | List::Unread => ALL,
            List::Saved => STARRED,
        };
        let mut query = vec![as_json(), ("s", stream.into())];
        if self.list == List::Unread {
            query.push(("xt", READ.into()));
        }
        query.push(("n", self.room().min(PAGE).to_string()));
        query.extend(self.next.clone().map(|next| ("c", next)));
        let path = "/reader/api/0/stream/items/ids";
        Some(Request::get(path, query, MAX_LIST_ANSWER))
    }

    /// Takes the answer to [`IdList::request`]. IDs that are none are left out.
    pub fn add(&mut self, body: &str) -> Result<(), BadAnswer> {
        let page: IdPage = object(body).ok_or(BadAnswer)?;
        let next = page.continuation.filter(|next| !next.is_empty());
        let is_odd = |next: &String| next.len() > MAX_ID || !next.bytes().all(is_id_sign);
        if next.as_ref().is_some_and(is_odd) {
            return Err(BadAnswer);
        }
        let before = self.ids.len();
        self.is_cut |= page.refs.is_cut;
        for item in page.refs.values {
            let id = object::<WithId>(item.get()).and_then(|item| ItemId::parse(&text(item.id)?));
            match id {
                Some(id) if !self.seen.insert(id) => {}
                Some(id) if self.room() > 0 => self.ids.push(id),
                _ => self.is_cut = true,
            }
        }
        self.pages += 1;
        // Pages overlap in Miniflux when something changed in between, because it counts from the start.
        // One without anything new would go on for ever.
        let is_stuck = next.is_some() && self.ids.len() == before;
        self.is_cut |= is_stuck;
        self.next = next.filter(|_| !is_stuck);
        Ok(())
    }
}

/// The lists of one sync. They say which articles to ask for, and which marks are true: FreshRSS puts the
/// categories of an entry beside its own marks, so a feed can write there that its articles are read or
/// saved. The lists come from what the server itself noted.
pub struct Lists {
    /// In the order in which they are asked for. The unread come last, so that each article that one of
    /// the lists names was already there when the server was asked for them. If one came later, and its
    /// feed wrote "read" on it, it would count as read.
    lists: [IdList; 3],
    /// The feeds with `ServerFeed::is_aside`.
    aside: HashSet<FeedId>,
}

impl Default for Lists {
    fn default() -> Lists {
        Lists::new(HashSet::new())
    }
}

impl Lists {
    /// `aside` are the feeds with [`ServerFeed::is_aside`].
    pub fn new(aside: HashSet<FeedId>) -> Lists {
        Lists {
            lists: [List::Newest, List::Saved, List::Unread].map(IdList::new),
            aside,
        }
    }

    /// Asks for the next page of the next list. `None` when all is there.
    pub fn request(&self) -> Option<Request> {
        self.lists.iter().find_map(IdList::request)
    }

    /// Takes the answer to [`Lists::request`]. It is an error when nothing was asked.
    pub fn add(&mut self, body: &str) -> Result<(), BadAnswer> {
        let mut lists = self.lists.iter_mut();
        let open = lists.find(|list| list.request().is_some());
        open.ok_or(BadAnswer)?.add(body)
    }

    pub fn ids(&self, list: List) -> &[ItemId] {
        let found = self.lists.iter().find(|ids| ids.list == list);
        found.map_or(&[], IdList::ids)
    }

    /// Whether a list names an article.
    pub fn has(&self, list: List, id: ItemId) -> bool {
        let mut lists = self.lists.iter();
        lists.any(|ids| ids.list == list && ids.seen.contains(&id))
    }

    /// Whether an article that is not in this list is not in that of the server.
    pub fn is_whole(&self, list: List) -> bool {
        let mut lists = self.lists.iter();
        lists.any(|ids| ids.list == list && ids.is_whole())
    }

    /// Whether the lists tell which articles are read. Without that, "read" is not taken from the server.
    pub fn tells_read(&self) -> bool {
        self.is_whole(List::Unread)
    }

    /// Whether these lists say nothing about "read" of this article, because its feed may be in none of them.
    pub fn leaves_out(&self, id: ItemId, feed: &FeedId) -> bool {
        self.aside.contains(feed) && !self.has(List::Newest, id)
    }

    /// Whether an article that seems to have a mark has it. `None` when the lists do not tell. One
    /// that was set after they were loaded is not there yet. Only for articles that these lists name, or
    /// that were known before.
    pub fn confirm(&self, id: ItemId, feed: &FeedId, mark: Mark) -> Option<bool> {
        let [_, saved, unread] = &self.lists;
        let (list, is_set_there) = match mark {
            Mark::Read if self.leaves_out(id, feed) => return None,
            Mark::Read => (unread, false),
            Mark::Saved => (saved, true),
        };
        match list.seen.contains(&id) {
            true => Some(is_set_there),
            false => list.is_whole().then_some(!is_set_there),
        }
    }
}

/// Notes what an answer says about something. If it says two things about it, neither counts, which
/// is `None`, as when it cannot be read.
fn note<K: Eq + Hash, V: PartialEq>(known: &mut HashMap<K, Option<V>>, key: K, value: Option<V>) {
    let first = known.entry(key);
    first
        .and_modify(|first| {
            if *first != value {
                *first = None;
            }
        })
        .or_insert(value);
}

/// A feed there.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerFeed {
    pub id: FeedId,
    pub url: Url,
    /// Plain text, as from an OPML file. `None` if it shows nothing or must not be seen.
    pub name: Option<String>,
    /// The name of its first folder, as plain text. `None` also when the server only has it where it puts feeds without
    /// one: see `for_the_rest`.
    pub folder: Option<String>,
    /// Whether the list of all articles may leave out those of this feed, because the user took it out of the main
    /// stream of FreshRSS. So does that of the unread ones, and what is not in it is not read for that.
    pub is_aside: bool,
}

/// Its address can hold a secret.
impl fmt::Debug for ServerFeed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("ServerFeed")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// The list of feeds.
#[derive(Debug)]
pub struct Feeds {
    pub feeds: Vec<ServerFeed>,
    /// These are there too, but without a usable address, or the server says two things about them.
    pub unusable: Vec<FeedId>,
    /// Whether a feed that is in neither list is not there. Not when something could not be read.
    pub is_whole: bool,
}

#[derive(Deserialize)]
struct FeedsAnswer<'a> {
    #[serde(borrow)]
    subscriptions: Limited<'a, MAX_FEEDS>,
}

#[derive(Deserialize)]
struct WrittenFeed<'a> {
    #[serde(borrow)]
    id: Option<&'a RawValue>,
    #[serde(borrow)]
    url: Option<&'a RawValue>,
    #[serde(borrow)]
    title: Option<&'a RawValue>,
    #[serde(borrow)]
    categories: Option<&'a RawValue>,
    #[serde(borrow, rename = "frss:priority")]
    place: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Folder<'a> {
    #[serde(borrow)]
    label: Option<&'a RawValue>,
}

pub fn read_feeds(kind: Kind, body: &str) -> Result<Feeds, BadAnswer> {
    let answer: FeedsAnswer = object(body).ok_or(BadAnswer)?;
    let mut is_whole = !answer.subscriptions.is_cut;
    let mut order = vec![];
    let mut known = HashMap::new();
    for written in answer.subscriptions.values {
        let feed = object::<WrittenFeed>(written.get());
        let named = feed.and_then(|feed| Some((FeedId::parse(&text(feed.id)?)?, feed)));
        let Some((id, feed)) = named else {
            is_whole = false;
            continue;
        };
        if !known.contains_key(&id) {
            order.push(id.clone());
        }
        let feed = server_feed(kind, &id, &feed);
        note(&mut known, id, feed);
    }
    let mut feeds = vec![];
    let mut unusable = vec![];
    for id in order {
        match known.remove(&id).flatten() {
            Some(feed) => feeds.push(feed),
            None => unusable.push(id),
        }
    }
    // A server has one such category, so with two such names nobody can tell which one the user made.
    let folders = feeds.iter().filter_map(|feed| feed.folder.clone());
    let rest: HashSet<_> = folders.filter(|name| is_for_the_rest(kind, name)).collect();
    if rest.len() == 1 {
        for feed in &mut feeds {
            feed.folder.take_if(|name| rest.contains(name));
        }
    }
    Ok(Feeds {
        feeds,
        unusable,
        is_whole,
    })
}

#[derive(Deserialize)]
struct CategoriesAnswer<'a> {
    #[serde(borrow)]
    tags: Limited<'a, MAX_FEEDS>,
}

#[derive(Deserialize)]
struct WrittenCategory<'a> {
    #[serde(borrow)]
    id: Option<&'a RawValue>,
    #[serde(borrow)]
    label: Option<&'a RawValue>,
}

/// The category to name for a feed that has no folder here, from the answer to `categories`. Only Miniflux needs it:
/// without one it takes the first by name. `None` also when it has no "All" any more, because naming it would make a new
/// one, and when the answer cannot be read.
pub fn category_for_the_rest(kind: Kind, body: &str) -> Option<&'static str> {
    if kind != Kind::Miniflux {
        return None;
    }
    let answer: CategoriesAnswer = object(body)?;
    let is_there = |name: &str| {
        answer.tags.values.iter().any(|written| {
            let written = object::<WrittenCategory>(written.get());
            let named = written.and_then(|one| Some((text(one.id)?, text(one.label)?)));
            named.is_some_and(|(id, label)| id.contains("/label/") && label == name)
        })
    };
    let names = for_the_rest(kind).iter().copied();
    names.into_iter().find(|name| is_there(name))
}

/// Whether a category has the name of the one where this server puts feeds without a category. Nothing else in its
/// answers tells it. The name must be the same to the letter, and "All" on FreshRSS is one of the user.
fn is_for_the_rest(kind: Kind, name: &str) -> bool {
    for_the_rest(kind)
        .iter()
        .any(|rest| clean_name(rest) == name)
}

/// The names of that category. Miniflux has one name for all languages, which the user can change. FreshRSS always
/// gives the name in the language of the user there: these are the answers of version 1.31.1.
fn for_the_rest(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Miniflux => &["All"],
        Kind::FreshRss => &[
            "Uncategorized",
            "غير مصنف",
            "Kateqoriyasız",
            "Без катэгорыі",
            "Nezařazeno",
            "Unkategorisiert",
            "Μη κατηγοριοποιημένα",
            "Sin categorizar",
            "دسته\u{200c}بندی\u{200c}نشده",
            "Luokittelematon",
            "Sans catégorie",
            "ללא קטגוריה",
            "बिना श्रेणी",
            "Kategória nélküli",
            "Tidak ada kategori",
            "Senza categoria",
            "未分類",
            "분류 없음",
            "Be kategorijos",
            "Neklasificēts",
            "Niet ingedeeld",
            "Pas triat",
            "Brak kategorii",
            "Sem categoria",
            "Fără categorie",
            "Без категории",
            "Bez kategórie",
            "Okategoriserade",
            "Kategorisiz",
            "Без категорії",
            "未分类",
        ],
    }
}

/// `None` without a usable address.
fn server_feed(kind: Kind, id: &FeedId, feed: &WrittenFeed) -> Option<ServerFeed> {
    let url = web_address(&text(feed.url)?)?;
    let name = text(feed.title).map(|name| match kind {
        Kind::FreshRss => with_plain_signs(&name),
        Kind::Miniflux => name,
    });
    let name = name.and_then(|name| shown_name(&name, Some(&url), |_, _| false));
    let folders: Option<Limited<MAX_CATEGORIES>> = value(feed.categories);
    let mut folders = folders.into_iter().flat_map(|list| list.values);
    let folder = folders.find_map(|folder| {
        let folder: Folder = object(folder.get())?;
        Some(clean_name(&text(folder.label)?)).filter(|name| !name.is_empty())
    });
    Some(ServerFeed {
        id: id.clone(),
        url,
        name,
        folder,
        // Also when an older version does not say where it is.
        is_aside: kind == Kind::FreshRss
            && !text(feed.place).is_some_and(|place| IN_MAIN_STREAM.contains(&&*place)),
    })
}

/// FreshRSS writes these signs as wide ones: the first three in titles, all in names of feeds.
fn with_plain_signs(text: &str) -> String {
    let plain = |c| match c {
        '＆' => '&',
        '＜' => '<',
        '＞' => '>',
        '＂' => '"',
        '／' => '/',
        _ => c,
    };
    text.chars().map(plain).collect()
}

/// What is kept of an article to find it on the other side. It is stored, so another form of links or titles
/// needs new ones for all that is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Print {
    /// A hash. `None` for an article without a link. It is never found.
    pub link: Option<u64>,
    /// A hash. `None` without a title. Both servers then make one up from the text.
    pub title: Option<u64>,
    /// When it was published, in seconds since 1970.
    pub date: Option<i64>,
}

impl Print {
    /// The number of this form. It goes up with each change to how a link or a title is made comparable, and
    /// then what is known of a server is loaded again.
    pub const FORM: u32 = 1;

    pub fn new(link: Option<&Url>, title: Option<&str>, date: Option<i64>) -> Print {
        let title = title.and_then(comparable_title);
        Print {
            link: link.map(|link| fnv1a(comparable_link(link).as_str().as_bytes())),
            title: title.map(|title| fnv1a(title.as_bytes())),
            date,
        }
    }
}

/// The form of a title that is the same here and on both servers. Some leave tags in it, or signs such as
/// `&#8217;`, where others read them. Upper and lower case count as the same, because `item.title_key` has only
/// the latter. That one is always the title that the feed says now, also when a saved article keeps an older text.
fn comparable_title(title: &str) -> Option<String> {
    let title = with_plain_signs(&start_of(title, MAX_TITLE_READ).to_lowercase());
    plain(&without_tags(&decode(&title)).to_lowercase(), MAX_TITLE)
}

/// A `<` that begins no tag stays, as in `1 < 2`.
fn without_tags(text: &str) -> String {
    let mut kept = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('<') {
        kept += before;
        let Some((_, behind)) = after.split_once('>') else {
            // No other can end either.
            return kept + "<" + after;
        };
        if after.starts_with(|c: char| c == '/' || c.is_ascii_alphabetic()) {
            rest = behind;
        } else {
            kept.push('<');
            rest = after;
        }
    }
    kept + rest
}

/// The form of a link that is the same here and on both servers. Miniflux takes out tracking, and
/// then decodes the parameters and sorts them by name. FreshRSS writes `%7E` as `~`.
fn comparable_link(link: &Url) -> Url {
    let mut link = without_login(without_tracking(link));
    let path = link.path().replace("%7E", "~").replace("%7e", "~");
    link.set_path(&path);
    let parts = link.query().unwrap_or_default().split('&');
    let mut parameters: Vec<_> = parts
        .filter(|part| !part.is_empty())
        .map(|part| part.split_once('=').unwrap_or((part, "")))
        .map(|(name, value)| (decoded(name), decoded(value)))
        .filter(|(name, _)| !is_more_tracking(name))
        .collect();
    // Those with the same name keep their order.
    parameters.sort_by(|(a, _), (b, _)| a.cmp(b));
    let query: Vec<String> = parameters
        .iter()
        .map(|(name, value)| {
            let [name, value] = [name, value].map(|bytes| form_urlencoded::byte_serialize(bytes));
            name.chain(["="]).chain(value).collect()
        })
        .collect();
    link.set_query((!query.is_empty()).then(|| query.join("&")).as_deref());
    link
}

/// A name or value of a query as bytes, because it may be no text.
fn decoded(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let digit = |at: usize| char::from(*after.get(at)?).to_digit(16);
        let escaped = (*first == b'%')
            .then(|| Some(digit(0)? * 16 + digit(1)?))
            .flatten();
        let escaped = escaped.and_then(|byte| u8::try_from(byte).ok());
        bytes.push(match (first, escaped) {
            (_, Some(byte)) => byte,
            (b'+', _) => b' ',
            _ => *first,
        });
        rest = escaped.map_or(after, |_| &after[2..]);
    }
    bytes
}

/// What Miniflux takes out and `without_tracking` leaves.
fn is_more_tracking(name: &[u8]) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with(b"mtm_") || [&b"srsltid"[..], b"vero_id"].contains(&&name[..])
}

/// Which article there is which of ours. Both lists hold all that is known of one feed, because one that is
/// missing cannot be told from the others. Those that are gone there are left out: they may have come back
/// with another ID.
///
/// The link and the title must be the same, and the dates close when ours has one. Without a title of ours,
/// the date must be the same to the second. When that is so for several, on either side, none is meant.
pub fn pairs<T: Copy>(theirs: &[(ItemId, Print)], ours: &[(T, Print)]) -> Vec<(ItemId, T)> {
    let mut groups: HashMap<_, Vec<usize>> = HashMap::new();
    for (at, (_, own)) in ours.iter().enumerate() {
        if let Some(link) = own.link {
            groups.entry((link, own.title)).or_default().push(at);
        }
    }
    let mut found = vec![];
    let mut times_found = vec![0_u32; ours.len()];
    let mut crowded = HashSet::new();
    for (id, their) in theirs {
        let Some(link) = their.link else {
            continue;
        };
        let titled = their
            .title
            .and_then(|title| groups.get(&(link, Some(title))));
        let near = titled.into_iter().chain(groups.get(&(link, None)));
        let near: Vec<_> = near.flatten().copied().take(MAX_TWINS + 1).collect();
        // A feed can give one link and one title to all its articles.
        if near.len() > MAX_TWINS {
            crowded.extend([(their.link, their.title), (their.link, None)]);
            continue;
        }
        let same = near.into_iter();
        let same: Vec<_> = same
            .filter(|at| have_same_date(their, &ours[*at].1))
            .collect();
        for at in &same {
            times_found[*at] += 1;
        }
        if let [at] = same[..] {
            found.push((*id, at));
        }
    }
    found.retain(|(_, at)| {
        let own = &ours[*at].1;
        // One that was skipped may mean any that fits it.
        times_found[*at] == 1 && !crowded.contains(&(own.link, own.title))
    });
    found.into_iter().map(|(id, at)| (id, ours[at].0)).collect()
}

fn have_same_date(their: &Print, own: &Print) -> bool {
    match (own.title, own.date, their.date) {
        (Some(_), None, _) => true,
        (Some(_), Some(own), Some(their)) => own.abs_diff(their) <= MAX_APART,
        (None, Some(own), Some(their)) => own == their,
        (_, _, None) | (None, None, _) => false,
    }
}

/// What the server says about an article.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerItem {
    pub feed: FeedId,
    pub print: Print,
    /// `None` when it is not told for certain. Nothing may follow from that.
    pub is_read: Option<bool>,
    /// As `is_read`.
    pub is_saved: Option<bool>,
}

impl ServerItem {
    /// As `is_read`, for either mark.
    pub fn has(&self, mark: Mark) -> Option<bool> {
        match mark {
            Mark::Read => self.is_read,
            Mark::Saved => self.is_saved,
        }
    }
}

/// What the server says about the articles that were asked for. One that is in neither list is in
/// doubt: nothing may follow from that.
#[derive(Debug)]
pub struct Items {
    pub found: HashMap<ItemId, ServerItem>,
    /// These are not there any more. Empty when a part of the answer could not be read.
    pub gone: Vec<ItemId>,
}

#[derive(Deserialize)]
struct ItemsAnswer<'a> {
    #[serde(borrow)]
    items: Limited<'a, MAX_ITEMS>,
    /// There is another page, so articles are missing here.
    #[serde(borrow)]
    continuation: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct WrittenItem<'a> {
    #[serde(borrow)]
    id: Option<&'a RawValue>,
    #[serde(borrow)]
    title: Option<&'a RawValue>,
    #[serde(borrow)]
    published: Option<&'a RawValue>,
    #[serde(borrow)]
    canonical: Option<&'a RawValue>,
    #[serde(borrow)]
    alternate: Option<&'a RawValue>,
    #[serde(borrow)]
    categories: Option<&'a RawValue>,
    #[serde(borrow)]
    origin: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Origin<'a> {
    #[serde(borrow, rename = "streamId")]
    feed: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Link<'a> {
    #[serde(borrow)]
    href: Option<&'a RawValue>,
}

impl ItemsRequest<'_> {
    /// Reads the articles that were asked for, by their IDs: the servers keep no order, and leave out
    /// those that they do not have. The lists must be of the same sync, and tell which marks are true.
    pub fn read(&self, body: &str, lists: &Lists) -> Result<Items, BadAnswer> {
        let answer: ItemsAnswer = object(body).ok_or(BadAnswer)?;
        let asked_for: HashSet<_> = self.ids.iter().collect();
        let mut is_whole = !answer.items.is_cut && answer.continuation.is_none();
        let mut known = HashMap::new();
        for written in answer.items.values {
            let item = object::<WrittenItem>(written.get());
            let named = item.and_then(|item| Some((ItemId::parse(&text(item.id)?)?, item)));
            let Some((id, item)) = named else {
                is_whole = false;
                continue;
            };
            if asked_for.contains(&id) {
                note(&mut known, id, server_item(id, &item, lists));
            }
        }
        let gone = self
            .ids
            .iter()
            .filter(|id| is_whole && !known.contains_key(id));
        let gone = gone.copied().collect();
        let found = known.into_iter();
        Ok(Items {
            found: found.filter_map(|(id, item)| Some((id, item?))).collect(),
            gone,
        })
    }
}

/// `None` when its feed or its marks are not told: a mark that is missing means "unread" or "no star".
fn server_item(id: ItemId, item: &WrittenItem, lists: &Lists) -> Option<ServerItem> {
    let origin: Origin = object(item.origin?.get())?;
    let feed = FeedId::parse(&text(origin.feed)?)?;
    let categories: Limited<MAX_CATEGORIES> = value(item.categories)?;
    if categories.is_cut {
        return None;
    }
    let categories: Option<Vec<_>> = categories
        .values
        .into_iter()
        .map(|c| text(Some(c)))
        .collect();
    let categories = categories?;
    let has = |state: &str| categories.iter().any(|category| is_state(category, state));
    // Every article has this one, so without it the server did not tell the marks.
    if !has(ALL) {
        return None;
    }
    let mark = |state, mark| match has(state) {
        // The user hid its feed since the feeds were loaded.
        true if has(HIDDEN) => None,
        true => lists.confirm(id, &feed, mark),
        false => Some(false),
    };
    let link = first_link(item.canonical).or_else(|| first_link(item.alternate));
    let title: Option<String> = text(item.title);
    let print = Print::new(link.as_ref(), title.as_deref(), value(item.published));
    let (is_read, is_saved) = (mark(READ, Mark::Read), mark(STARRED, Mark::Saved));
    Some(ServerItem {
        feed,
        print,
        is_read,
        is_saved,
    })
}

/// Whether this is a state such as [`READ`], with whatever stands there for the user. The name of a folder
/// can hold the same words.
fn is_state(category: &str, state: &str) -> bool {
    let named = category
        .strip_prefix("user/")
        .and_then(|rest| rest.split_once('/'));
    named
        .is_some_and(|(user, rest)| !user.is_empty() && state.strip_prefix("user/-/") == Some(rest))
}

fn first_link(links: Option<&RawValue>) -> Option<Url> {
    let links: Limited<MAX_LINKS> = value(links)?;
    links.values.into_iter().find_map(|link| {
        let link: Link = object(link.get())?;
        web_address(&text(link.href)?)
    })
}
