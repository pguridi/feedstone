//! What is sent to FreshRSS and Miniflux, and what is read of their answers. It touches no network.
//!
//! Every answer is outside content. Only IDs, marks, addresses and names come out of here, and of an
//! article only hashes. How the two servers differ is in `docs/research/google-reader-servers.md`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::Hash;

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, SeqAccess, Visitor};
use serde_json::value::RawValue;
use url::{Url, form_urlencoded};

use crate::extract::metadata::{plain, without_login, without_tracking};
use crate::hash::fnv1a;
use crate::opml::{clean_name, shown_name, web_address};

/// The largest answers, in bytes after they are unpacked.
const MAX_SMALL_ANSWER: usize = 100_000;
const MAX_LIST_ANSWER: usize = 5_000_000;
const MAX_ITEMS_ANSWER: usize = 30_000_000;
/// How many articles one request asks for, and how many it changes.
const ITEMS_AT_ONCE: usize = 100;
const CHANGES_AT_ONCE: usize = 250;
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
/// How much of a title is compared, in characters.
const MAX_TITLE: usize = 500;

/// What stands before an ID in its long form.
const LONG_ID: &str = "tag:google.com,2005:reader/item/";
const ALL: &str = "user/-/state/com.google/reading-list";
const READ: &str = "user/-/state/com.google/read";
const STARRED: &str = "user/-/state/com.google/starred";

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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Read,
    Saved,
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
    /// same request can be sent again with a new one.
    pub fn body(&self, token: Option<&Token>) -> Option<String> {
        let mut body = encoded(self.form.as_ref()?);
        if self.needs == Needs::LoginAndToken
            && let Some(Token(token)) = token
        {
            body.push('&');
            body += &encoded(&[("T", token.clone())]);
        }
        Some(body)
    }
}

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

/// Adds a feed. Whether it is there then, only the list of feeds tells.
pub fn add_feed(feed: &Url, folder: Option<&str>) -> Request {
    let mut form = vec![("ac", "subscribe".into()), ("s", format!("feed/{feed}"))];
    let folder = folder.map(clean_name).filter(|name| !name.is_empty());
    form.extend(folder.map(|name| ("a", format!("user/-/label/{name}"))));
    Request::post("/reader/api/0/subscription/edit", form, MAX_SMALL_ANSWER)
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

/// The login for [`authorization`].
pub fn read_login(body: &str) -> Result<Login, BadAnswer> {
    let login = body.lines().find_map(|line| line.strip_prefix("Auth="));
    login.and_then(secret).map(Login).ok_or(BadAnswer)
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
        }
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
        let ids = page.refs.values.into_iter().filter_map(|item| {
            let item: WithId = object(item.get())?;
            ItemId::parse(&text(item.id)?)
        });
        // Pages overlap in Miniflux when something changed in between, because it counts from the start.
        let (room, before) = (self.room(), self.ids.len());
        self.ids
            .extend(ids.filter(|id| self.seen.insert(*id)).take(room));
        self.pages += 1;
        // A page without anything new would go on for ever.
        self.next = next.filter(|_| self.ids.len() > before);
        Ok(())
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerFeed {
    pub id: FeedId,
    pub url: Url,
    /// Plain text, as from an OPML file. `None` if it shows nothing or must not be seen.
    pub name: Option<String>,
    /// The name of its first folder, as plain text.
    pub folder: Option<String>,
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
    Ok(Feeds {
        feeds,
        unusable,
        is_whole,
    })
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

/// What is kept of an article's link and title, to find it again. Only hashes, and only for the sync.
/// They are stored, so another form of links or titles needs new ones for all that is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Print {
    /// `None` for an article without a link. It is never found.
    pub link: Option<u64>,
    pub title: u64,
}

impl Print {
    pub fn new(link: Option<&Url>, title: &str) -> Print {
        let title = plain(title, MAX_TITLE).unwrap_or_default();
        Print {
            link: link.map(|link| fnv1a(comparable(link).as_str().as_bytes())),
            title: fnv1a(with_plain_signs(&title).as_bytes()),
        }
    }
}

/// The form of a link that is the same here and on both servers. Miniflux takes out tracking, and
/// then decodes the parameters and sorts them by name. FreshRSS writes `%7E` as `~`.
fn comparable(link: &Url) -> Url {
    let mut link = without_login(without_tracking(link));
    let path = link.path().replace("%7E", "~").replace("%7e", "~");
    link.set_path(&path);
    let parts = link.query().unwrap_or_default().split('&');
    let mut parameters: Vec<_> = parts
        .filter_map(|part| {
            let (name, value) = form_urlencoded::parse(part.as_bytes()).next()?;
            // Bytes that are no text would all become the same sign, so they stay as written.
            let is_text = ![&name, &value].iter().any(|text| text.contains('\u{fffd}'));
            Some(match is_text {
                true => (name.into_owned(), value.into_owned()),
                false => (part.to_string(), String::new()),
            })
        })
        .filter(|(name, _)| !is_more_tracking(name))
        .collect();
    // Those with the same name keep their order.
    parameters.sort_by(|(a, _), (b, _)| a.cmp(b));
    link.set_query(None);
    if !parameters.is_empty() {
        link.query_pairs_mut().extend_pairs(parameters);
    }
    link
}

/// What Miniflux takes out and `without_tracking` leaves.
fn is_more_tracking(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("mtm_") || ["srsltid", "vero_id"].contains(&name.as_str())
}

/// Which of our articles of the same feed is meant: the one with this link, or if several have it the
/// one that also has this title. In doubt, none. It looks at all of ours, so make their prints once for
/// each feed.
pub fn find_item<T>(wanted: Print, ours: impl IntoIterator<Item = (T, Print)>) -> Option<T> {
    wanted.link?;
    let same_link = ours.into_iter().filter(|(_, own)| own.link == wanted.link);
    let mut same_link: Vec<_> = same_link.collect();
    if same_link.len() > 1 {
        same_link.retain(|(_, own)| own.title == wanted.title);
    }
    let found = same_link.pop();
    found.filter(|_| same_link.is_empty()).map(|(item, _)| item)
}

/// What the server says about an article.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerItem {
    pub feed: FeedId,
    pub print: Print,
    pub is_read: bool,
    pub is_saved: bool,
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
    /// those that they do not have.
    pub fn read(&self, body: &str) -> Result<Items, BadAnswer> {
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
                note(&mut known, id, server_item(&item));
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

/// `None` when its feed or one of its marks is not certain: a mark that is missing means "unread" or
/// "no star".
fn server_item(item: &WrittenItem) -> Option<ServerItem> {
    let origin: Origin = object(item.origin?.get())?;
    let feed = FeedId::parse(&text(origin.feed)?)?;
    let categories: Limited<MAX_CATEGORIES> = value(item.categories)?;
    if categories.is_cut {
        return None;
    }
    let (mut is_read, mut is_saved) = (false, false);
    for category in categories.values {
        match mark_of(&text(Some(category))?) {
            Some(Mark::Read) => is_read = true,
            Some(Mark::Saved) => is_saved = true,
            None => {}
        }
    }
    let link = first_link(item.canonical).or_else(|| first_link(item.alternate));
    let title = text(item.title).unwrap_or_default();
    Some(ServerItem {
        feed,
        print: Print::new(link.as_ref(), &title),
        is_read,
        is_saved,
    })
}

/// The mark in `user/<any>/state/com.google/...`. The name of a folder can hold the same words.
fn mark_of(category: &str) -> Option<Mark> {
    let (user, rest) = category.strip_prefix("user/")?.split_once('/')?;
    if user.is_empty() {
        return None;
    }
    match rest {
        "state/com.google/read" => Some(Mark::Read),
        "state/com.google/starred" => Some(Mark::Saved),
        _ => None,
    }
}

fn first_link(links: Option<&RawValue>) -> Option<Url> {
    let links: Limited<MAX_LINKS> = value(links)?;
    links.values.into_iter().find_map(|link| {
        let link: Link = object(link.get())?;
        web_address(&text(link.href)?)
    })
}
