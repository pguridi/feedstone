//! The types the UI and Rust share. `ui/src/api/types.ts` is generated from them.

use std::collections::{BTreeMap, HashMap};

use feedstone_core::{
    blocks::Block,
    catalogue::{Kind, Rhythm, TextLength, Texts},
    extract::ExtractError,
    fetch::FetchError,
    home::InvalidCursor,
    opml::OpmlError,
    pipeline::{self, PipelineError},
    settings::{Interval, ReadingLanguage},
    store::{
        FeedError, StoreError,
        ai::{AskedFeed, JobKind, JobUse},
    },
};
use serde::{Deserialize, Serialize, Serializer, ser::Error};
use serde_json::Value;
#[cfg(test)]
use ts_rs::TS;

use crate::channel::Channel;

#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct Home {
    pub priority: Vec<Card>,
    pub rest: Vec<Card>,
    /// Where the next page of `rest` starts.
    pub next: Option<String>,
    pub can_show_more: bool,
}

#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Page {
    pub items: Vec<Card>,
    pub next: Option<String>,
}

/// Like `Page`, for a folder or feed.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct ListPage {
    pub items: Vec<Card>,
    pub next: Option<String>,
    /// What the list stands for, to give to `doneAll`. Only on the first page.
    pub moment: Option<String>,
}

/// Like `Page`, for a search.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct SearchPage {
    pub items: Vec<Card>,
    pub next: Option<String>,
    /// Whether articles from before are still being indexed, so that some may be missing.
    pub indexing: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Card {
    pub id: String,
    /// Of an article without a title, its first words. Empty when it has none either.
    pub title: String,
    pub site: String,
    pub author: Option<String>,
    pub date: String,
    pub tags: Vec<String>,
    pub read: bool,
    pub saved: bool,
    /// Only in Saved and in a search: the other lists leave it out.
    pub done: bool,
    pub reason: Option<Reason>,
    /// The IDs of the feeds that have it.
    pub feeds: Vec<String>,
    /// The icon of the feed whose words are shown, never beside the name of another site.
    /// A file of 64 hex digits, whose address is `feedstone-image://localhost/small/<file>`. `null` for a letter.
    pub icon: Option<String>,
    /// The same for its picture. `null` when it has none, when it was not made yet, and when the user wants none.
    pub thumbnail: Option<String>,
}

/// What a card shows beside its title now. The UI puts it into the card that it has.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct CardPictures {
    pub id: String,
    /// Whose icon and thumbnail these are, as in `Card`.
    pub site: String,
    pub icon: Option<String>,
    pub thumbnail: Option<String>,
}

/// Why an article is in Priority.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Reason {
    ImportantFeed,
    /// The ID of the topic that the user chose.
    Topic {
        topic: &'static str,
    },
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct ArticleView {
    pub id: String,
    /// Empty when it has none.
    pub title: String,
    /// Its first words when it has no title, as in `Card`. Its blocks say them too.
    pub opening: String,
    pub authors: Vec<String>,
    pub site: String,
    pub url: Option<String>,
    /// A time, or only a day such as `2026-12-27` when the source gave no exact time.
    pub published: Option<String>,
    /// Like `published`.
    pub updated: Option<String>,
    pub language: Option<String>,
    pub tags: Vec<String>,
    /// The topics of its feed: IDs of the list in `Topics`.
    pub topics: Vec<&'static str>,
    pub word_count: u32,
    pub saved: bool,
    pub done: bool,
    pub is_excerpt: bool,
    /// Why the page of the article could not be loaded. `null` while it loads and after it did.
    pub page_error: Option<PageError>,
    /// What is not shown because of `page_error`. `null` exactly when that is.
    pub missing: Option<Missing>,
    /// The feeds that have it. The UI opens a discussion by its position here.
    pub sources: Vec<ArticleSource>,
    #[serde(serialize_with = "without_sounds")]
    pub blocks: Vec<Block>,
    /// What a feed says itself about this text of another site.
    pub comment: Option<Comment>,
    /// As in `Card`.
    pub icon: Option<String>,
    /// Each distinct address once, also those of the comment. The UI opens a link by its position here.
    pub links: Vec<String>,
    /// The same for images. The UI loads one by its position here.
    pub images: Vec<String>,
    /// The episode of a podcast. Its address stays in Rust, because it may hold a token.
    pub episode: Option<Episode>,
    /// The hashes of the addresses of the blocks `Audio` and `Video` with a file, in their order and
    /// also inside other blocks, those of the comment last. The UI plays one by its position here.
    pub media: Vec<String>,
    /// Which earlier or waiting version this is, for `openLink` and the address of a picture. `null` for
    /// what the article shows.
    pub version: Option<String>,
    pub history: ArticleHistory,
}

/// What the reader tells about the versions of an article.
#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct ArticleHistory {
    /// How many there are, with the shown one. 0 when that is the only one, and in an old version.
    pub count: u32,
    /// When the shown text took the place of an earlier one.
    pub updated_at: Option<String>,
    /// The version that "See what changed" compares with the shown text: the one that waits, or else an
    /// earlier one.
    pub compare_with: Option<String>,
    pub waiting: Option<Waiting>,
}

/// A newer text that did not take the place of the shown one.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    /// That of the version.
    pub id: String,
    pub seen_at: String,
    #[cfg_attr(test, ts(inline))]
    pub why: Why,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The user saved the shown one.
    Saved,
    /// It has less than half of the text.
    Short,
}

/// One text in the history of an article.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    /// `null` for the one that is shown.
    pub id: Option<String>,
    /// When it came, or came back.
    pub seen_at: String,
    #[cfg_attr(test, ts(inline))]
    pub source: TextSource,
    pub is_newest: bool,
    /// The first of its source that is kept.
    pub is_first: bool,
    pub is_read: bool,
    pub is_saved: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum TextSource {
    Feed,
    Page,
}

/// The blocks without the addresses of sounds, which can be that of the episode. The UI plays them by
/// their position in `media`.
fn without_sounds<S: Serializer>(blocks: &[Block], serializer: S) -> Result<S::Ok, S::Error> {
    fn remove(value: &mut Value) {
        match value {
            Value::Array(values) => values.iter_mut().for_each(remove),
            Value::Object(fields) => {
                if let Some(Value::Object(audio)) = fields.get_mut("Audio") {
                    audio.remove("src");
                }
                fields.values_mut().for_each(remove);
            }
            _ => {}
        }
    }
    let mut blocks = serde_json::to_value(blocks).map_err(S::Error::custom)?;
    remove(&mut blocks);
    blocks.serialize(serializer)
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Episode {
    /// That of its address, with 8 hex digits. It changes when the address does.
    pub hash: String,
    /// How long the feed says that it is.
    pub seconds: Option<u32>,
    /// How many seconds of it the user heard.
    pub position: u32,
}

/// The own words of a feed, which are never those of the site that the article is on.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Comment {
    /// The name of the feed, which can call itself anything.
    pub feed: String,
    /// The host that answered with the feed, with the owner on a shared one, such as `medium.com/@ana`.
    /// `null` for a feed that the user marked as private, or one at home.
    pub host: Option<String>,
    pub language: Option<String>,
    #[serde(serialize_with = "without_sounds")]
    pub blocks: Vec<Block>,
    /// That of the feed, as in `Card`.
    pub icon: Option<String>,
}

/// What the reader lacks without the page of the article.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// All but an excerpt.
    Article,
    /// The newest version: an older one is shown whole.
    Update,
    /// The pictures that the feed left out. Its whole text is shown.
    Pictures,
    /// The page that the user always wants. The feed's whole text is shown.
    Page,
}

/// What one feed adds to an article.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct ArticleSource {
    pub title: String,
    /// Where people talk about it.
    pub discussion: Option<String>,
    pub points: Option<u32>,
}

/// Without its address, which may hold a token.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct FeedInfo {
    pub id: String,
    /// The name that the user or a file gave it, or else `ownTitle`.
    pub title: String,
    /// What the feed calls itself, or the host of its address.
    pub own_title: String,
    pub named: bool,
    pub site: Option<String>,
    pub important: bool,
    pub private: bool,
    /// Whether it is on this computer or the home network. Exports leave it out then, as if it were private.
    pub at_home: bool,
    /// The host of its address. `null` for a feed that is private or at home.
    pub host: Option<String>,
    pub full_page: bool,
    /// Whether the feed allows to load the pages of its articles.
    pub can_load_pages: bool,
    /// The choice of the user. `null` is as the app does.
    pub interval: Option<Interval>,
    /// In minutes: the interval in use.
    pub checked_every: u32,
    /// Until when its server asked for no more visits. `null` when there is no pause.
    pub paused_until: Option<String>,
    pub last_error: Option<ErrorCode>,
    /// Set when it failed for so long that it is asked only once a month.
    pub stopped: Option<Stopped>,
    /// As in `Card`.
    pub icon: Option<String>,
    /// The topics that count for it now: IDs of the list in `Topics`.
    pub topics: Vec<&'static str>,
    /// The choice of the user.
    pub topic_choice: FeedTopic,
    /// Whether it has none only because its address may have another owner now.
    pub lost_topics: bool,
}

/// Where the topics of a feed come from.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FeedTopic {
    /// As the catalogue says.
    Automatic,
    None,
    Topic {
        id: String,
    },
}

/// The list of topics, and what it means for the user.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Topics {
    /// The whole list, in its order. The names of topics everywhere come from here.
    pub all: Vec<CatalogueTopic>,
    /// All that follow have IDs of the list, and `without` those of feeds.
    pub chosen: Vec<&'static str>,
    /// Topics of the user's feeds that no chosen one includes.
    pub suggested: Vec<&'static str>,
    /// How many of the user's feeds each topic has, with those of the topics below it. None is left out.
    pub feeds: BTreeMap<&'static str, u32>,
    /// The user's feeds without a topic.
    pub without: Vec<String>,
}

/// What the user is told of a feed that stopped, and what they can do.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct Stopped {
    /// When it began to fail.
    pub since: String,
    /// Whether `findReplacement` has a site to look at.
    pub can_look: bool,
    /// A feed of the catalogue from the same site.
    pub replacement: Option<Replacement>,
}

/// A feed that can take the place of one that stopped.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Replacement {
    pub title: String,
    pub host: String,
    /// For `replaceFeed`.
    pub link: String,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct Replaced {
    pub feed: FeedInfo,
    /// Whether the user followed it already. It then keeps its own folders and settings.
    pub was_there: bool,
}

/// The feeds that come with the app.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Catalogue {
    /// Each one stands behind its parent.
    pub topics: Vec<CatalogueTopic>,
    pub feeds: Vec<CatalogueFeed>,
    pub suggestions: Vec<Suggestion>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct CatalogueTopic {
    pub id: &'static str,
    /// `null` on the first of the two levels.
    pub parent: Option<&'static str>,
    pub name: &'static Texts,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct CatalogueFeed {
    pub id: &'static str,
    pub title: &'static str,
    /// That of its site. The UI never gets the address.
    pub host: &'static str,
    pub description: &'static Texts,
    /// The main one first.
    pub topics: &'static [String],
    pub language: ReadingLanguage,
    /// As in ISO 3166-1, when it matters to a reader.
    pub country: Option<&'static str>,
    pub kind: Kind,
    pub rhythm: Rhythm,
    #[cfg_attr(test, ts(inline))]
    pub text: TextLength,
    /// Whether it is offered on the first run.
    pub first_run: bool,
    /// The ID of the feed when the user follows it.
    pub followed: Option<String>,
    /// The name of the icon that ships with the app. A followed feed may have another one in `FeedInfo`. `null`
    /// also when the address of a followed feed has a new owner.
    pub icon: Option<&'static str>,
}

/// A feed of the catalogue that may please the user.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Suggestion {
    pub id: &'static str,
    /// One or two feeds that the user follows, by the ID of the feed.
    pub because: Vec<String>,
}

/// An article that a feed has now, as plain text and without its link.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct LookEntry {
    /// Its first words when it has no title. Empty when it has neither.
    pub title: String,
    pub published: Option<String>,
}

impl From<pipeline::LookEntry> for LookEntry {
    fn from(entry: pipeline::LookEntry) -> Self {
        LookEntry {
            title: entry.title,
            published: entry.published.map(|at| at.to_string()),
        }
    }
}

/// How many articles are unread, by the ID of the feed or folder.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Unread {
    #[cfg_attr(test, ts(type = "Record<string, number>"))]
    pub feeds: HashMap<String, u32>,
    #[cfg_attr(test, ts(type = "Record<string, number>"))]
    pub folders: HashMap<String, u32>,
    /// Feeds that were never asked, whatever the answer.
    pub unchecked: u32,
}

/// Which list to show.
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ListId {
    Folder { id: String },
    Feed { id: String },
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum TreeNode {
    Folder {
        id: String,
        name: String,
        children: Vec<TreeNode>,
    },
    /// `id` is that of this place: a feed has one for each.
    Feed { id: String, feed_id: String },
}

/// What was marked as done, for Undo.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct DoneAll {
    pub at: String,
    pub count: u32,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct Podcast {
    pub title: String,
    pub author: String,
    /// For `addFeed`.
    pub link: String,
}

/// How many feeds of a file are new, were there, or could not be read.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct ImportReport {
    pub added: u32,
    pub present: u32,
    pub skipped: u32,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    /// Private feeds that are not in the file.
    pub left_out: u32,
    /// Whether the file is larger than what feedstone reads. It is whole.
    pub too_large: bool,
}

/// Why a command failed. The UI has a text for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotAFeed,
    InvalidLink,
    BlockedAddress,
    NotFound,
    /// The site says that it is gone for good.
    Gone,
    /// A feed that stopped answers again, but with nothing that is known from before.
    OtherFeed,
    Network,
    Timeout,
    TooLarge,
    Refused,
    Server,
    Storage,
    /// The data was used by a newer version of the app, so this one leaves it alone.
    TooNew,
    /// The file is no list of feeds.
    NotOpml,
    /// A folder inside itself or too deep, an empty name, or the last place of a feed.
    NotAllowed,
    /// The user just refused something, so nothing was asked. In a few seconds it is again.
    TooSoon,
    /// The server does not send parts of a file, so it cannot be played here.
    NoRanges,
    /// The file is neither sound nor video.
    NotMedia,
    /// The article has another file there by now.
    Changed,
    /// Anything else, such as a call that Tauri itself refuses.
    Unknown,
}

/// The sync server, and what is left of one before.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    /// `null` when none is connected.
    #[cfg_attr(test, ts(inline))]
    pub server: Option<SyncServer>,
    /// The password of a server that was disconnected may still be stored. It is deleted at the next start.
    pub password_left: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct SyncServer {
    #[cfg_attr(test, ts(inline))]
    pub kind: ServerKind,
    pub address: String,
    /// Who logs in there.
    pub name: String,
    /// Why nothing is synced until the user acts. `null` when nothing is wrong.
    #[cfg_attr(test, ts(inline))]
    pub waits: Option<Waits>,
    /// The user has yet to choose what the first sync does, or has to choose anew. Until then no feed and no mark
    /// goes in either direction.
    #[serde(rename = "needsChoice")]
    pub needs_choice: bool,
}

/// What both sides have, for the screen on which the user chooses what the first sync does.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct FirstSync {
    /// To give to `chooseFirstSync`, so that the choice counts only for this server and login.
    pub connection: String,
    /// How many feeds the user follows, and how many the server has.
    pub here: u32,
    pub there: u32,
    /// How many of ours the server has.
    pub shared: u32,
    /// How many come from the server with either choice. Give it to `chooseFirstSync` too.
    pub new: u32,
    /// The IDs of our feeds that "Bring both together" sends to the server. The screen lists them.
    pub to_send: Vec<String>,
    /// Those that it sends later, once they have answered.
    pub unanswered: Vec<String>,
    /// How many of ours the server never gets, because they are private or at home.
    pub left_out: u32,
}

/// What the first sync does with the feeds that only this side has.
#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum FirstChoice {
    /// They go to the server.
    Both,
    /// They stay only here.
    Take,
}

/// What came from the server.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct TakenFeeds {
    /// How many feeds the user follows since then.
    pub added: u32,
    /// How many wait for the user: see `ServerFeeds`.
    pub waiting: u32,
}

/// What the user can be told or asked about the feeds of the server.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct ServerFeeds {
    /// To give back with each answer.
    pub connection: String,
    /// The IDs of our feeds that are no longer on the server. They stay until the user answers.
    pub gone: Vec<String>,
    /// Feeds that are only on the server, because more than 100 new ones came in 7 days.
    #[cfg_attr(test, ts(inline))]
    pub waiting: Vec<WaitingFeed>,
    /// Those that are private or at home here, and that the server has or may have: they came from there, or were not
    /// private when they were sent. They can only be removed there.
    pub known_private: Vec<String>,
    /// Those of ours that the server did not take, however often they were sent. They stay only here.
    pub not_taken: Vec<String>,
    /// Those of ours that the server seems to lack, though it has one with the same title at the same site. Nobody
    /// can tell whether they are one feed, so both are here until the user removes one.
    #[cfg_attr(test, ts(inline))]
    pub maybe_same: Vec<MaybeSame>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct MaybeSame {
    /// The ID of the one that the server seems to lack.
    pub feed: String,
    /// The IDs of up to 3 that the server has.
    pub others: Vec<String>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct WaitingFeed {
    pub id: String,
    /// All that is shown of its address, which can hold a token.
    pub host: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum ServerKind {
    Freshrss,
    Miniflux,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Waits {
    /// The password has to be entered again.
    NoPassword,
    /// The user or the system did not let the app read the password.
    NoAccess,
    /// The server did not take the name or password.
    Refused,
    /// Another program answers at the address now.
    OtherKind,
}

/// How a try to connect ended, when nothing failed.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Connecting {
    Connected,
    /// Nothing is connected, but the server may be here.
    Suggestion {
        address: String,
    },
}

/// Why a command of the sync failed: an error like any other, or one that only a sync server has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(untagged)]
pub enum SyncError {
    Error(ErrorCode),
    Problem(#[cfg_attr(test, ts(inline))] SyncProblem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum SyncProblem {
    /// `http` is only for a server at home, and none was found there.
    NeedsHttps,
    /// The name or password is wrong.
    WrongLogin,
    /// What answers is neither FreshRSS nor Miniflux.
    UnknownServer,
    /// The server sends us elsewhere, and does not say where in a way that can be trusted.
    Moved,
    /// The user or the system did not let the app store or delete the password.
    NoAccess,
    /// This system has no working store for passwords.
    NoSecretStore,
    /// Not the server any more for which this was meant, or there is nothing to choose or answer there. What the
    /// screen shows is out of date.
    NotConnected,
    /// Nothing is asked until the user acts: see `SyncServer`.
    Waits,
}

impl From<SyncProblem> for SyncError {
    fn from(problem: SyncProblem) -> Self {
        SyncError::Problem(problem)
    }
}

impl From<ErrorCode> for SyncError {
    fn from(code: ErrorCode) -> Self {
        SyncError::Error(code)
    }
}

impl From<StoreError> for SyncError {
    fn from(error: StoreError) -> Self {
        SyncError::Error(error.into())
    }
}

/// All about the AI that the user set up. It has no key.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct AiStatus {
    pub connections: Vec<AiConnection>,
    /// Only those for which somebody was chosen.
    pub jobs: Vec<AiJob>,
    /// For all keys at the known providers together, in billionths of a dollar.
    #[cfg_attr(test, ts(type = "number"))]
    pub month_limit: u64,
    pub used: Vec<AiUse>,
    /// The feeds whose articles go to an AI outside this computer only if the user allows it.
    pub feeds: Vec<AiFeed>,
    /// The key of an AI that was disconnected may still be stored. It is deleted at the next start.
    pub key_left: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct AiConnection {
    pub id: String,
    pub provider: AiProvider,
    pub address: String,
    pub has_key: bool,
    /// On this computer, so that nothing leaves it.
    pub is_here: bool,
    /// For a month. `null` when none was set.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub token_limit: Option<u64>,
    /// Why nothing is asked until the user acts. `null` when nothing is wrong.
    pub waits: Option<AiProblem>,
    /// Until when automatic work waits by itself.
    pub pause: Option<AiPause>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct AiPause {
    pub until: String,
    pub why: AiProblem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum AiProvider {
    Openai,
    Anthropic,
    Openrouter,
    /// An address of the user.
    Own,
}

/// A type of task that the user chooses a model for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum AiJobKind {
    Labels,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct AiJob {
    pub job: AiJobKind,
    /// The ID of a connection, which can be disconnected.
    pub connection: String,
    /// `null` for "Auto".
    pub model: Option<String>,
    pub automatic: bool,
    /// Why it does nothing until the user acts. `null` when nothing is wrong.
    pub waits: Option<AiProblem>,
}

/// What one job used at one connection. Tokens and billionths of a dollar.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct AiUse {
    pub connection: String,
    /// `null` for the tests of models, and for what nobody knows any more.
    pub job: Option<AiJobKind>,
    #[cfg_attr(test, ts(type = "number"))]
    pub month_tokens: u64,
    #[cfg_attr(test, ts(type = "number"))]
    pub month_cost: u64,
    #[cfg_attr(test, ts(type = "number"))]
    pub today_tokens: u64,
    #[cfg_attr(test, ts(type = "number"))]
    pub today_cost: u64,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct AiFeed {
    pub id: String,
    pub title: String,
    pub allowed: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct AiModels {
    /// In the order of the provider.
    pub models: Vec<AiModel>,
    /// Why they are those of the last time. `null` when they are new.
    pub problem: Option<AiError>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "camelCase")]
pub struct AiModel {
    pub id: String,
    pub name: String,
    pub is_suggested: bool,
    /// `null` when nobody told us.
    pub prices: Option<AiPrices>,
    /// It is asked nothing until the user sets a limit in tokens.
    pub needs_limit: bool,
}

/// In billionths of a dollar for a million tokens.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct AiPrices {
    #[cfg_attr(test, ts(type = "number"))]
    pub input: u64,
    #[cfg_attr(test, ts(type = "number"))]
    pub output: u64,
}

/// A limit for a month. Zero stops all.
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiLimit {
    /// For all keys at the known providers together, in billionths of a dollar.
    Dollars {
        #[cfg_attr(test, ts(type = "number"))]
        most: u64,
    },
    /// For one connection. `null` takes the limit away.
    Tokens {
        connection: String,
        #[cfg_attr(test, ts(type = "number | null"))]
        most: Option<u64>,
    },
}

/// Why a command of the AI failed: an error like any other, or one that only an AI has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(untagged)]
pub enum AiError {
    Error(ErrorCode),
    Problem(AiProblem),
}

/// Also what a connection, a job or a pause waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum AiProblem {
    /// `http` is only for an AI on this computer or at home, and none was found there.
    NeedsHttps,
    /// This cannot be a key.
    BadKey,
    /// What answers has no list of models.
    NoList,
    /// The server sends us elsewhere, and a key follows nobody.
    Moved,
    /// The user or the system did not let the app store, read or delete the key.
    NoAccess,
    /// This system has no working store for keys.
    NoSecretStore,
    /// The key is not stored any more, so it has to be entered again.
    NoKey,
    NotConnected,
    KeyRefused,
    AccountNotAllowed,
    /// Nobody was chosen for this job.
    NoChoice,
    /// "Auto" was chosen, and nothing can pick a model yet.
    Auto,
    /// Too many articles failed one after the other.
    JobPaused,
    ModelGone,
    /// It has no price that we know, so it needs a limit in tokens first.
    NeedsLimit,
    /// Its price is known only in part, so nobody can tell what a request costs at most.
    NoCost,
    Limit,
    Busy,
    /// The money at the provider is used up.
    NoMoney,
    Down,
    /// Nobody offers the model for the price that we know.
    TooDear,
    /// The model gave no answer that can be used.
    ModelFailed,
}

impl From<AiProblem> for AiError {
    fn from(problem: AiProblem) -> Self {
        AiError::Problem(problem)
    }
}

impl From<ErrorCode> for AiError {
    fn from(code: ErrorCode) -> Self {
        AiError::Error(code)
    }
}

impl From<StoreError> for AiError {
    fn from(error: StoreError) -> Self {
        AiError::Error(error.into())
    }
}

impl From<AiJobKind> for JobKind {
    fn from(job: AiJobKind) -> Self {
        match job {
            AiJobKind::Labels => JobKind::Labels,
        }
    }
}

impl AiJobKind {
    /// `None` for one that is no feature.
    pub(crate) fn of(job: JobKind) -> Option<AiJobKind> {
        match job {
            JobKind::Labels => Some(AiJobKind::Labels),
            JobKind::Test => None,
        }
    }
}

impl From<JobUse> for AiUse {
    fn from(used: JobUse) -> Self {
        AiUse {
            connection: used.connection.to_string(),
            job: used.job.and_then(AiJobKind::of),
            month_tokens: used.month.tokens,
            month_cost: used.month.cost,
            today_tokens: used.today.tokens,
            today_cost: used.today.cost,
        }
    }
}

impl From<AskedFeed> for AiFeed {
    fn from(feed: AskedFeed) -> Self {
        AiFeed {
            id: feed.id.to_string(),
            title: feed.title,
            allowed: feed.is_allowed,
        }
    }
}

/// This app, and the update that waits for a restart.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct UpdateInfo {
    pub version: String,
    #[cfg_attr(test, ts(inline))]
    pub channel: Channel,
    /// The version that a restart brings. `null` when there is none.
    pub ready: Option<String>,
}

/// Why there is no update, or why it was not installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum UpdateError {
    /// The server could not be reached.
    Offline,
    /// The server has no usable answer, or this app takes no updates.
    Unavailable,
    /// The update is not one that this app may install.
    Refused,
    /// It is good, but the app could not be replaced.
    NotInstalled,
}

/// Why the page of an article could not be loaded: an error like any other, or what is there instead
/// of the article.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(untagged)]
pub enum PageError {
    Error(ErrorCode),
    Instead(#[cfg_attr(test, ts(inline))] Instead),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Instead {
    /// The home page of the site.
    HomePage,
    /// Another page, such as one to sign in.
    OtherPage,
    /// A file, such as a PDF.
    #[serde(rename = "not_a_page")]
    File,
    /// The start of the article, because the rest is for subscribers.
    SubscribersOnly,
    /// The page, but the feed has more of the article.
    Unusable,
}

impl From<PipelineError> for PageError {
    fn from(error: PipelineError) -> Self {
        match error {
            PipelineError::HomePage => PageError::Instead(Instead::HomePage),
            PipelineError::OtherPage => PageError::Instead(Instead::OtherPage),
            PipelineError::NotAPage => PageError::Instead(Instead::File),
            PipelineError::Extract(ExtractError::Paywalled) => {
                PageError::Instead(Instead::SubscribersOnly)
            }
            // Only for a feed does it matter that it is gone for good.
            PipelineError::Fetch(FetchError::Status(410))
            | PipelineError::NoLink
            | PipelineError::OtherSite => PageError::Error(ErrorCode::NotFound),
            PipelineError::Extract(ExtractError::TooLarge | ExtractError::TooDeep) => {
                PageError::Error(ErrorCode::TooLarge)
            }
            // The page has no article in it.
            PipelineError::Extract(_) => PageError::Error(ErrorCode::Refused),
            error => PageError::Error(error.into()),
        }
    }
}

impl From<FeedError> for ErrorCode {
    fn from(error: FeedError) -> Self {
        match error {
            FeedError::NotAFeed => ErrorCode::NotAFeed,
            FeedError::InvalidLink => ErrorCode::InvalidLink,
            FeedError::BlockedAddress => ErrorCode::BlockedAddress,
            FeedError::NotFound => ErrorCode::NotFound,
            FeedError::Gone => ErrorCode::Gone,
            FeedError::OtherFeed => ErrorCode::OtherFeed,
            FeedError::Network => ErrorCode::Network,
            FeedError::Timeout => ErrorCode::Timeout,
            FeedError::TooLarge => ErrorCode::TooLarge,
            FeedError::Refused => ErrorCode::Refused,
            FeedError::Server => ErrorCode::Server,
            FeedError::Storage => ErrorCode::Storage,
            FeedError::Unknown => ErrorCode::Unknown,
        }
    }
}

impl From<PipelineError> for ErrorCode {
    fn from(error: PipelineError) -> Self {
        match error {
            PipelineError::Store(error) => error.into(),
            error => FeedError::from(&error).into(),
        }
    }
}

/// A place in a list that the UI made up names nothing.
impl From<InvalidCursor> for ErrorCode {
    fn from(_: InvalidCursor) -> Self {
        ErrorCode::NotFound
    }
}

impl From<OpmlError> for ErrorCode {
    fn from(error: OpmlError) -> Self {
        match error {
            OpmlError::NotOpml => ErrorCode::NotOpml,
            OpmlError::TooLarge => ErrorCode::TooLarge,
        }
    }
}

impl From<StoreError> for ErrorCode {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => ErrorCode::NotFound,
            StoreError::Database(_) => ErrorCode::Storage,
            StoreError::TooNew => ErrorCode::TooNew,
            StoreError::NotAllowed => ErrorCode::NotAllowed,
            // Nobody waits for the answer.
            StoreError::Superseded => ErrorCode::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::Path};

    use feedstone_core::{
        blocks::{BlockKind, Cell, Inline, VideoRef},
        changes::{Comparison, How, Line, LineKind, OtherChange, Piece},
        settings::{SIZE, SPACING, SPEED, Settings, WIDTH},
        sources::SourceError,
    };
    use ts_rs::{Config, TS};

    use super::*;

    fn typescript() -> String {
        let config = Config::default();
        let types = [
            Home::decl(&config),
            Page::decl(&config),
            ListPage::decl(&config),
            SearchPage::decl(&config),
            Card::decl(&config),
            CardPictures::decl(&config),
            Reason::decl(&config),
            ArticleView::decl(&config),
            ArticleHistory::decl(&config),
            Waiting::decl(&config),
            VersionInfo::decl(&config),
            Comparison::decl(&config),
            Line::decl(&config),
            LineKind::decl(&config),
            OtherChange::decl(&config),
            Piece::decl(&config),
            How::decl(&config),
            Comment::decl(&config),
            Episode::decl(&config),
            Missing::decl(&config),
            ArticleSource::decl(&config),
            FeedInfo::decl(&config),
            Stopped::decl(&config),
            Replacement::decl(&config),
            Replaced::decl(&config),
            FeedTopic::decl(&config),
            Topics::decl(&config),
            Catalogue::decl(&config),
            CatalogueTopic::decl(&config),
            CatalogueFeed::decl(&config),
            Texts::decl(&config),
            Kind::decl(&config),
            Rhythm::decl(&config),
            Suggestion::decl(&config),
            LookEntry::decl(&config),
            Unread::decl(&config),
            ListId::decl(&config),
            TreeNode::decl(&config),
            DoneAll::decl(&config),
            Podcast::decl(&config),
            ImportReport::decl(&config),
            ExportReport::decl(&config),
            Settings::decl(&config),
            Interval::decl(&config),
            ReadingLanguage::decl(&config),
            ErrorCode::decl(&config),
            SyncStatus::decl(&config),
            Connecting::decl(&config),
            FirstSync::decl(&config),
            FirstChoice::decl(&config),
            TakenFeeds::decl(&config),
            ServerFeeds::decl(&config),
            SyncError::decl(&config),
            AiStatus::decl(&config),
            AiConnection::decl(&config),
            AiPause::decl(&config),
            AiProvider::decl(&config),
            AiJobKind::decl(&config),
            AiJob::decl(&config),
            AiUse::decl(&config),
            AiFeed::decl(&config),
            AiModels::decl(&config),
            AiModel::decl(&config),
            AiPrices::decl(&config),
            AiLimit::decl(&config),
            AiError::decl(&config),
            AiProblem::decl(&config),
            UpdateInfo::decl(&config),
            UpdateError::decl(&config),
            PageError::decl(&config),
            Block::decl(&config),
            BlockKind::decl(&config),
            Cell::decl(&config),
            VideoRef::decl(&config),
            Inline::decl(&config),
        ];
        let mut file =
            "// Generated from crates/desktop/src/api.rs. Do not edit: see its test.\n\n"
                .to_owned();
        for declaration in types {
            file += &format!("export {declaration}\n\n");
        }
        let limits = [("size", SIZE), ("width", WIDTH), ("spacing", SPACING)]
            .map(|(name, (min, max))| format!("  {name}: [{min}, {max}],\n"));
        file += &format!(
            "export const readerLimits = {{\n{}}} as const;\n",
            limits.concat()
        );
        let (slowest, fastest) = SPEED;
        file += &format!("export const speedLimits = [{slowest}, {fastest}] as const;\n");
        file
    }

    /// Run with `UPDATE_TYPES=1` to write the file after changing a type.
    #[test]
    fn typescript_types_are_up_to_date() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/api/types.ts");
        let expected = typescript();
        if env::var_os("UPDATE_TYPES").is_some() {
            fs::write(&path, &expected).unwrap();
        }
        let current = fs::read_to_string(&path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert!(
            current == expected,
            "ui/src/api/types.ts is out of date: run UPDATE_TYPES=1 cargo test -p feedstone-desktop"
        );
    }

    #[test]
    fn each_error_of_core_has_its_code() {
        for (error, code) in [
            (FetchError::BlockedAddress, ErrorCode::BlockedAddress),
            (FetchError::BadScheme, ErrorCode::InvalidLink),
            (FetchError::TooLarge, ErrorCode::TooLarge),
            (FetchError::TooManyRedirects, ErrorCode::Server),
            (FetchError::Timeout, ErrorCode::Timeout),
            (FetchError::Status(404), ErrorCode::NotFound),
            (FetchError::Status(410), ErrorCode::Gone),
            (FetchError::Status(403), ErrorCode::Refused),
            (FetchError::Status(429), ErrorCode::Refused),
            (FetchError::Status(503), ErrorCode::Server),
            (FetchError::Status(302), ErrorCode::Server),
            (FetchError::Network, ErrorCode::Network),
        ] {
            assert_eq!(
                ErrorCode::from(PipelineError::from(error)),
                code,
                "{error:?}"
            );
        }
        for (error, code) in [
            (
                PipelineError::from(SourceError::NotAFeed),
                ErrorCode::NotAFeed,
            ),
            (SourceError::Malformed.into(), ErrorCode::NotAFeed),
            (PipelineError::OtherFeed, ErrorCode::OtherFeed),
            (StoreError::NotFound.into(), ErrorCode::NotFound),
            (StoreError::TooNew.into(), ErrorCode::TooNew),
            (StoreError::NotAllowed.into(), ErrorCode::NotAllowed),
            (StoreError::Superseded.into(), ErrorCode::Unknown),
        ] {
            let name = format!("{error:?}");
            assert_eq!(ErrorCode::from(error), code, "{name}");
        }
    }

    #[test]
    fn each_error_of_a_page_has_its_code() {
        for (error, code) in [
            (PipelineError::NoLink, "not_found"),
            (PipelineError::OtherSite, "not_found"),
            (ExtractError::NoArticle.into(), "refused"),
            (ExtractError::Paywalled.into(), "subscribers_only"),
            (ExtractError::TooLarge.into(), "too_large"),
            (FetchError::Timeout.into(), "timeout"),
            (FetchError::Status(410).into(), "not_found"),
            (PipelineError::HomePage, "home_page"),
            (PipelineError::OtherPage, "other_page"),
            (PipelineError::NotAPage, "not_a_page"),
            (PipelineError::PagesNotAllowed, "refused"),
        ] {
            let name = format!("{error:?}");
            assert_eq!(serde_json::json!(PageError::from(error)), code, "{name}");
        }
    }
}
