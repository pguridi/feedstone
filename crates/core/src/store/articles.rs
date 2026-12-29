//! Queries for articles and their content.

use std::borrow::Cow;
use std::collections::hash_map::{Entry, HashMap};
use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::Ordering;

use jiff::{SignedDuration, Timestamp};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{
    Connection, OptionalExtension, Params, Row, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;
use url::Url;
use uuid::Uuid;

use super::ai::{TextForAi, may_read};
use super::feeds::{fetch_state, own_title, public_site, title_of};
use super::merge::{self, BeforePage, Shown, Use};
use super::pictures::icon_beside;
use super::topics::topics_of_story;
use super::versions::{History, Outcome, Standing, Texts};
use super::{
    Id, Json, Link, Store, StoreError, Time, collect_readable, is_spelling_of, not_found,
    or_missing, pictures, readable, search, settings, states, stopped, to_sql_error, versions,
};
use crate::blocks::{
    BLOCK_FORMAT, Block, descriptions, plain_text, remove_forced_direction, remove_links,
};
use crate::extract::choose::{Extracted, letters, more_complete, with_cut_end, with_pictures};
use crate::extract::metadata::{
    Metadata, date_of, is_hidden, is_visible, merge as merge_metadata, page_alone, page_key, plain,
    same_owner, same_page, sort_date, value, without_login, without_tracking,
};
use crate::extract::own_words::Page;
use crate::extract::tags::{PublisherTag, clean_tags};
use crate::extract::words::count_words;
use crate::fetch::Reach;
use crate::hash::fnv1a;
use crate::home::Reason;
use crate::pictures::FileKey;
use crate::sources::Audio;

/// The longest name that an article without a title gets from its text.
const MAX_OPENING: usize = 200;

/// A tag is site-wide when more than half of a feed's latest items have it.
const RECENT_ITEMS: u32 = 50;
/// With fewer items than this, no tag is site-wide.
const MIN_ITEMS: u32 = 10;

/// How much new content one feed may add in `CONTENT_WINDOW`, in bytes of all that is stored of its
/// entries. It is kept forever, so a hostile feed could otherwise fill the disk.
const MAX_NEW_CONTENT: u64 = 50_000_000;
/// The same for all feeds together. After that, a feed may still add something as long as it added
/// no more than `MAX_LATE_CONTENT` in the same time, so that small ones are not silenced by the others.
const MAX_ALL_CONTENT: u64 = 2_000_000_000;
const MAX_LATE_CONTENT: u64 = 250_000;
const CONTENT_WINDOW: SignedDuration = SignedDuration::from_hours(24);

/// One entry of a feed, ready to be saved. `text` is the plain text of `blocks`.
pub struct NewItem {
    pub feed_id: Uuid,
    /// The entry's ID within its feed.
    pub item_key: String,
    pub link: Option<Url>,
    pub metadata: Metadata,
    pub tags: Vec<PublisherTag>,
    pub blocks: Vec<Block>,
    pub text: String,
    /// Whether the feed probably has only part of the article.
    pub is_excerpt: bool,
    /// Whether the feed left out pictures of the article.
    pub lacks_pictures: bool,
    /// Where people talk about it.
    pub discussion: Option<Url>,
    /// What readers gave it there. `None` when it is not known now: the last ones stay.
    pub points: Option<u32>,
    /// The episode. Its address goes no further than `Article`, because it may hold a secret.
    pub audio: Option<Audio>,
    /// The site that answered with the feed: see `site_of`.
    pub origin: Option<Url>,
}

/// What happened to the article of a saved item, with the article's ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    Created(Uuid),
    Updated(Uuid),
    Unchanged(Uuid),
    /// Nothing was saved, because the feed brought too much new content in the last day. The item
    /// can be saved later.
    LeftOut,
}

/// What to store for the page of an article.
pub struct NewPage {
    /// From the `Article` that the page was loaded for. If the feed changed since, the page is
    /// outdated from the start.
    pub loaded_for: FeedVersion,
    /// The address that answered.
    pub final_url: Url,
    pub metadata: Metadata,
    pub tags: Vec<PublisherTag>,
    pub blocks: Vec<Block>,
    pub text: String,
}

impl Saved {
    /// The article, if it is stored.
    fn article(&self) -> Option<Uuid> {
        match self {
            Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => Some(*id),
            Saved::LeftOut => None,
        }
    }
}

/// What is known about an article.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentSource {
    /// Only what the feed says.
    Feed,
    /// Also what the article's own page says. The text is that of the more complete one.
    Page,
}

/// What the feed said about an article at some moment. Two are equal when it said the same.
/// The default is that of no article.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeedVersion {
    pub(super) fingerprint: i64,
    /// Missing for a page that was already outdated in an older version of the app, and when it is
    /// damaged.
    pub(super) story: Option<Story>,
    /// The article whose entry it is, when that is known. A page belongs only to this one, also when
    /// another article of its group is shown by then.
    article: Option<Uuid>,
}

/// What tells one story from another.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) struct Story {
    /// Normalized.
    link: Option<String>,
    title_key: Option<String>,
    published: Option<Timestamp>,
}

/// Where the link of an entry leads, compared with another one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    SamePage,
    /// The same page but for the query, which may hold a token or the number of a post.
    OtherQuery,
    OtherPage,
}

/// An article as the reader shows it. When several feeds have the story, that is the content of one
/// of them: see `Use`.
#[derive(Clone, Debug, PartialEq)]
pub struct Article {
    /// That of the article which stands for the story, whichever was asked for.
    pub id: Uuid,
    /// The feed whose entry is shown.
    pub feed_id: Uuid,
    /// The entry's ID within its feed.
    pub item_key: String,
    /// Where what is shown can be opened.
    pub link: Option<Url>,
    /// Where the entry leads now, which is what to load. Another page may still be shown: see `Use`.
    pub entry_link: Option<Url>,
    pub content_source: ContentSource,
    /// The feed's entry is not the one the page was loaded for, so load the page again. When it may
    /// be another story, the article is shown as if it had no page.
    pub page_outdated: bool,
    /// Give it back to `save_page` with the page that was loaded for it.
    pub feed_version: FeedVersion,
    pub metadata: Metadata,
    /// Without site-wide tags.
    pub tags: Vec<PublisherTag>,
    pub blocks: Vec<Block>,
    /// Whether `blocks` are probably only part of the article.
    pub is_excerpt: bool,
    /// Whether the feed probably has only part of the article, also when the page has all of it.
    pub feed_is_excerpt: bool,
    /// Whether the feed left out pictures of the article, also when the page has them.
    pub feed_lacks_pictures: bool,
    /// As in `ArticleSummary`.
    pub opening: Option<String>,
    /// The name of its site or, without one, of its feed.
    pub site: String,
    pub saved: bool,
    pub done: bool,
    /// The feeds that have it.
    pub sources: Vec<ArticleSource>,
    /// Those of the feed whose article is shown, or else of the first other one that has any.
    pub topics: Vec<&'static str>,
    /// The episode of the entry that is shown, and never that of another one. Nothing of another site
    /// stands beside it.
    pub audio: Option<Audio>,
    /// Whether the page is there and up to date, but the feed's whole text is shown instead, though
    /// pictures or the full page were wanted.
    pub page_unused: bool,
    /// Whether the page must not be fetched, because one of its feeds does not allow it, or it would
    /// not be shown beside the episode.
    pub no_pages: bool,
    /// Whether the user always wants the full page for one of its feeds.
    pub full_page: bool,
    /// What a feed says itself about the text of another site that is shown.
    pub comment: Option<Comment>,
    /// That of the feed whose words are shown. `None` for a letter, as beside the page of another site.
    pub icon: Option<FileKey>,
    /// Whose words `blocks` are.
    pub text_source: ContentSource,
    /// Empty when the shown text is the only one.
    pub history: History,
}

/// The own words of a feed about a story on another site. They never stand under the name of that site.
#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    /// The name of the feed, as in `ArticleSource`.
    pub feed: String,
    /// The host that answered with the feed, because it can give itself any name, with the owner of the
    /// pages on a shared host. `None` when that is not to be shown: see `public_site`.
    pub host: Option<String>,
    pub language: Option<String>,
    pub blocks: Vec<Block>,
    /// That of the feed.
    pub icon: Option<FileKey>,
}

/// What one feed adds to an article.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArticleSource {
    pub feed_id: Uuid,
    /// As in `FeedInfo`.
    pub title: String,
    pub discussion: Option<Url>,
    pub points: Option<u32>,
}

/// An article as shown in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArticleSummary {
    pub id: Uuid,
    pub title: Option<String>,
    /// The first words of its text, only for one without a title, such as a post.
    pub opening: Option<String>,
    /// The name of its site or, without one, of its feed.
    pub site: String,
    /// The first one.
    pub author: Option<String>,
    pub sort_date: Timestamp,
    pub read: bool,
    pub saved: bool,
    pub done: bool,
    /// Only for an article in Priority.
    pub reason: Option<Reason>,
    /// Without site-wide tags.
    pub tags: Vec<PublisherTag>,
    /// The feeds that have it.
    pub feeds: Vec<Uuid>,
    /// As in `Article`.
    pub icon: Option<FileKey>,
    /// Of what is shown. `None` without a picture, before it was made, and when the user wants none in lists.
    pub thumbnail: Option<FileKey>,
}

/// The form of a link by which items are matched to an article.
pub fn normalize_link(url: &Url) -> String {
    without_tracking(url).into()
}

impl Store {
    /// Saves an item. Its article is that of an item of the same feed, the first that has
    /// 1. the same ID and clearly the same story: the same title, or the same page and date;
    /// 2. the same link and title, because feeds change IDs. Not when the dates differ, because
    ///    all episodes of a podcast may have one link and one title;
    /// 3. the same ID, unless it is clearly another story: see `KnownItem::kinship`. That is a new
    ///    article, and the old one stays as it is;
    /// 4. the same title and exact date, and a link that differs only in its query, which may hold
    ///    a token. Only for an unknown ID.
    ///
    /// Other feeds are never matched, so none can replace another's article.
    ///
    /// Only what the feed says is replaced. When it changed, the article's page is kept but becomes
    /// outdated. Text of the same story that shrinks to less than half waits, because the feed
    /// probably cut it, and so does any other text beside a saved one: see `versions::place`.
    pub fn save_item(&self, item: NewItem) -> Result<Saved, StoreError> {
        let mut saved = self.save_items(vec![item], None)?;
        Ok(saved.remove(0))
    }

    /// Saves the items of one document, which are of one feed, in turn. Two that differ only in the
    /// query of their link are two articles, because the document has both.
    ///
    /// `answered` is the address that answered, after redirects. A link that is only this address or
    /// the feed's own is not stored for the reader, because it may hold a token. Such a link still
    /// counts when entries are compared, so that no stored entry seems new or edited without it. A
    /// login does not count: an entry that was stored with one in a link is updated once, or stored
    /// again when that link is all that tells it apart.
    pub fn save_items(
        &self,
        mut items: Vec<NewItem>,
        answered: Option<&Url>,
    ) -> Result<Vec<Saved>, StoreError> {
        let Some(feed) = items.first().map(|item| item.feed_id) else {
            return Ok(vec![]);
        };
        // The login of the user is only for the feed.
        for item in &mut items {
            item.link = item.link.take().map(without_login);
            item.discussion = item.discussion.take().map(without_login);
            item.audio = item.audio.take().and_then(Audio::checked);
            if let Some(image) = &mut item.metadata.image {
                image.value = without_login(image.value.clone());
            }
        }
        let address = super::feeds::address(&self.conn(), feed)?;
        let answered = answered.filter(|url| {
            let is_same = |address| is_spelling_of(url, address);
            !address.as_ref().is_some_and(is_same)
        });
        let own: Vec<_> = address.iter().chain(answered).collect();
        let looks: Vec<_> = items
            .iter()
            .map(|item| {
                let mut story = Story::of(item);
                story.link = story.link.map(|link| without_query(&link).to_string());
                (item.feed_id, story)
            })
            .collect();
        let mut alike = HashMap::new();
        for look in &looks {
            *alike.entry(look).or_insert(0) += 1;
        }
        let mut document = Document {
            own: &own,
            others: None,
            sounds: vec![],
        };
        let articles: Vec<_> = items.iter().map(|item| &item.metadata).collect();
        let old = states::old_ones(&self.conn(), feed, &articles)?;
        let saved = items
            .into_iter()
            .zip(&looks)
            .zip(old)
            .map(|((item, look), is_old)| {
                self.save_one(item, alike[look] > 1, is_old, &mut document)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let stored: Vec<_> = saved.iter().filter_map(Saved::article).collect();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut changed = BTreeSet::new();
        for (row, article, audio) in &document.sounds {
            let before = Shown::alone(&tx, *article)?.how;
            if save_sound(&tx, *row, *article, audio.as_ref(), before)? {
                changed.insert(*article);
            }
        }
        changed.append(&mut merge::place(&tx, feed, &stored)?);
        // Later, because hundreds can come together at once, and everything waits for the store.
        search::mark(&tx, &changed)?;
        tx.commit()?;
        Ok(saved)
    }

    fn save_one(
        &self,
        item: NewItem,
        has_twin: bool,
        is_old: bool,
        document: &mut Document,
    ) -> Result<Saved, StoreError> {
        let feed = Id(item.feed_id);
        let is_own = |link: &Url| document.own.iter().any(|own| is_spelling_of(link, own));
        let link = item.link.as_ref().filter(|link| !is_own(link));
        let link = link.map(Url::as_str);
        let story = Story::of(&item);
        let fingerprint = fingerprint(BLOCK_FORMAT, &item, story.link.as_deref())?;

        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Of several stories with this ID, the likeliest. Otherwise the newest item, because older
        // ones may hold what the feed said long ago. `kinship` then decides.
        let same_key = find_item(
            &tx,
            "SELECT id, article_id, fingerprint, normalized_link, title_key, published
             FROM item
             WHERE feed_id = ?1 AND item_key = ?2
             ORDER BY
                 ifnull(title_key = ?4, 0) OR ifnull(normalized_link = ?3 AND published = ?5, 0)
                     DESC,
                 ifnull(normalized_link = ?3, 0) DESC,
                 id DESC
             LIMIT 1",
            params![
                feed,
                item.item_key,
                story.link,
                story.title_key,
                story.published.map(Time)
            ],
        )?;
        let kinship = match &same_key {
            Some(known) => known.kinship(&tx, &story)?,
            None => Kinship::Other,
        };
        let same_key = same_key.filter(|_| kinship != Kinship::Other);
        let mut by_link = match kinship {
            Kinship::Same => None,
            _ => find_by_link(&tx, &feed, &story)?,
        };
        let is_exact = value(&item.metadata.published).is_some_and(|date| date.exact);
        if same_key.is_none() && by_link.is_none() && is_exact && !has_twin {
            by_link = find_with_other_query(&tx, &feed, &story)?;
        }
        // The row of another item with this ID stays as it is.
        let own_row = match &by_link {
            Some(_) => None,
            None => same_key.as_ref().map(|known| known.row),
        };
        let is_same_story = by_link.is_some() || kinship == Kinship::Same;
        let known = by_link.or(same_key);

        let id = known
            .as_ref()
            .map_or_else(Uuid::now_v7, |known| known.article);
        let saved = match &known {
            None => Saved::Created(id),
            Some(known) if known.fingerprint == fingerprint => Saved::Unchanged(id),
            Some(_) => Saved::Updated(id),
        };

        if let Saved::Created(_) = saved {
            tx.prepare_cached(
                "INSERT INTO article (id, first_seen, sort_date) VALUES (?1, ?2, ?2)",
            )?
            .execute(params![Id(id), Time(Timestamp::now())])?;
            if is_old {
                states::mark_old(&tx, id)?;
            }
        }
        let mut stored = match &known {
            Some(_) => readable(stored_version(&tx, id, ContentSource::Feed))?.flatten(),
            None => None,
        };
        let is_unchanged = matches!(saved, Saved::Unchanged(_));
        // Whether only an update of the app made a difference, by counting words in another way.
        let recounted = match (&saved, &known, &stored) {
            (Saved::Updated(_), Some(known), Some(stored))
                if stored.metadata.word_count != item.metadata.word_count =>
            {
                let metadata = Metadata {
                    word_count: stored.metadata.word_count,
                    ..item.metadata.clone()
                };
                let link = story.link.as_deref();
                let before =
                    fingerprint_with(BLOCK_FORMAT, &item, &metadata, stored.is_excerpt, link)?;
                (before == known.fingerprint).then_some(before)
            }
            _ => None,
        };
        // Older versions of the app stored what is left out now.
        let had_more = is_unchanged
            && stored.as_mut().is_some_and(|stored| {
                stored.remove_links(&is_own) | stored.remove_forced_direction()
            });
        // An article that is damaged is saved again.
        let is_written =
            !is_unchanged || had_more || stored.is_none() || !lists_are_readable(&tx, id)?;
        let old_link = merge::link(&tx, id)?;
        let showed_page = is_written && shows_page(&tx, id)?;
        if let Some(before) = recounted {
            // The feed changed nothing, so the page is as good as it was. Before the entry is
            // saved, because that writes the lists, which show the page.
            tx.prepare_cached(
                "UPDATE article_content SET feed_version = ?2
                 WHERE article_id = ?1 AND feed_version = ?3",
            )?
            .execute(params![Id(id), fingerprint, before])?;
        }
        let source = ContentSource::Feed;
        // An unchanged one whose text is not the stored one may wait since before.
        let says_other =
            |stored: &Version| !is_unchanged || stored.entry.fingerprint != fingerprint;
        let has_new_owner = stored.as_ref().is_some_and(says_other) && is_from_old_owner(&tx, id)?;
        // One that is only counted in another way may be stored: its text is the same.
        let may_wait = known.is_some() && (has_new_owner || (!is_unchanged && recounted.is_none()));
        let is_frozen = may_wait && is_frozen(&tx, id)?;
        if is_frozen {
            note_former_entry(&tx, id)?;
        }
        // A new owner of the address may not lead a saved article anywhere either.
        let is_refused = has_new_owner && is_frozen;
        let mut placed = None;
        if is_written
            && is_unchanged
            && let Some(stored) = &mut stored
        {
            // Repairs what is stored, which may be another text than that of the entry.
            save_version(&tx, id, source, stored, &is_own)?;
        } else if is_written {
            let mut version = Version {
                entry: FeedVersion {
                    fingerprint,
                    story: Some(story.clone()),
                    article: Some(id),
                },
                metadata: item.metadata,
                tags: item.tags,
                block_format: BLOCK_FORMAT,
                content: Extracted {
                    blocks: item.blocks,
                    text: item.text,
                },
                is_excerpt: item.is_excerpt,
                is_covered: false,
                lacks_pictures: item.lacks_pictures,
                origin: item.origin,
                text_of: None,
            };
            version.remove_links(&is_own);
            let place = match &mut stored {
                None => Outcome::Takes,
                Some(stored) => {
                    stored.remove_links(&is_own);
                    stored.remove_forced_direction();
                    let site = |version| versions::site_of_text(&tx, id, source, version);
                    let (new, old) = (site(&version)?, site(stored)?);
                    let is_from_others = !(new.as_ref().zip(old.as_ref()))
                        .is_some_and(|(new, old)| same_owner(new, old));
                    let standing = Standing {
                        is_saved: is_frozen,
                        is_excerpt: is_frozen
                            && stored.is_excerpt
                            && !stored.is_covered
                            && read(&tx, id)?.is_none_or(|article| article.is_excerpt),
                        is_kin: is_same_story && !has_new_owner && is_same_host(new, old),
                    };
                    let place = versions::place(stored, &version, standing);
                    if place == Outcome::Takes && (has_new_owner || is_from_others) {
                        pictures::words_moved(&tx, id)?;
                    }
                    place
                }
            };
            placed = Some(place);
            match (place, &stored) {
                // The entry of what is stored was completed or counted again since it was read.
                (Outcome::Takes, _) if is_frozen || recounted.is_some() => {
                    save_version(&tx, id, source, &mut version, &is_own)?;
                }
                (Outcome::Takes, _) | (_, None) => {
                    save_over(&tx, id, source, stored.as_ref(), &mut version)?;
                }
                (Outcome::Waits, _) => {
                    versions::keep_refused(&tx, id, source, &mut version)?;
                    if !is_frozen {
                        note_entry(&tx, id, &version.entry)?;
                    }
                }
                (Outcome::Drops, Some(stored)) => {
                    if !has_new_owner {
                        versions::note_return(&tx, id, source, stored)?;
                    }
                }
            }
        }

        let mut leads = Leads {
            link: link.map(Cow::Borrowed),
            normalized_link: story.link.as_deref().map(Cow::Borrowed),
            discussion: (item.discussion.as_ref())
                .filter(|link| !is_own(link))
                .map(|link| Cow::Borrowed(link.as_str())),
            points: item.points,
            audio: item.audio.filter(|audio| !is_own(&audio.url)),
        };
        if let Some(known) = known.as_ref().filter(|_| is_refused) {
            leads = Leads::of(&tx, known.row)?;
        }
        let audio = leads.audio;
        let before = Shown::alone(&tx, id)?.how;
        // The link may differ even in an unchanged entry, in what `normalize_link` removes. The
        // discussion and its points are no change of the entry.
        let written = tx
            .prepare_cached(
                "INSERT INTO item (
                 id, feed_id, item_key, article_id, link, normalized_link, title_key, published,
                 fingerprint, discussion, points
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT (id) DO UPDATE SET
                 link = excluded.link,
                 normalized_link = excluded.normalized_link,
                 title_key = excluded.title_key,
                 published = excluded.published,
                 fingerprint = excluded.fingerprint,
                 discussion = excluded.discussion,
                 points = ifnull(excluded.points, points)
             WHERE fingerprint <> excluded.fingerprint OR link IS NOT excluded.link
                 OR discussion IS NOT excluded.discussion
                 OR points IS NOT ifnull(excluded.points, points)",
            )?
            .execute(params![
                own_row,
                feed,
                item.item_key,
                Id(id),
                leads.link,
                leads.normalized_link,
                story.title_key,
                story.published.map(Time),
                fingerprint,
                leads.discussion,
                leads.points
            ])
            .map_err(not_found)?;
        // The address of an episode may have a new token each time, which is no change of the entry. Those
        // of a whole document are written together, because each commit may wait for the disk.
        let is_shown_anew = match own_row {
            Some(row) if is_unchanged => {
                if !has_audio(&tx, row, audio.as_ref())? {
                    document.sounds.push((row, id, audio));
                }
                false
            }
            _ => {
                let row = own_row.unwrap_or_else(|| tx.last_insert_rowid());
                save_sound(&tx, row, id, audio.as_ref(), before)?
            }
        };
        // An ID that is new at each refresh adds an item, even when nothing else changes.
        if !is_unchanged || own_row.is_none() {
            let others = match document.others {
                Some(others) => others,
                None => *document.others.insert(content_of_others(&tx, &feed)?),
            };
            if !has_room(&tx, &feed, id, others)? {
                return Ok(Saved::LeftOut); // and the transaction rolls back
            }
        }
        // `place` works the key out again, or `catch_up` when the app is closed before that.
        let leads_elsewhere =
            written > 0 && !merge::is_same_link(&old_link, &merge::link(&tx, id)?);
        let may_have_moved = leads_elsewhere || (is_written && showed_page != shows_page(&tx, id)?);
        if known.is_some() && may_have_moved {
            merge::edited(&tx, id)?;
        }
        if matches!(placed, Some(Outcome::Waits | Outcome::Drops)) {
            update_lists(&tx, &BTreeSet::from([id]))?;
        }
        // Last, because the names and the site-wide tags of its feeds come through its items.
        if is_written || is_shown_anew {
            search::index(&tx, id)?;
        }
        tx.commit()?;
        Ok(saved)
    }

    /// Saves what an article's page says, as it is: the feed's version is kept beside it. The article may keep
    /// the one that it shows, and then the new one waits: see `versions::place`.
    /// The article may move in the lists: see `Cursor`.
    ///
    /// In a group it is stored for the article whose entry it was loaded for.
    ///
    /// Gives `false` for a page that is not that of a saved article: see `is_misplaced`. Nothing changes then.
    pub fn save_page(&self, article: Uuid, page: NewPage) -> Result<bool, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if merge::members(&tx, merge::lead(&tx, article)?)?.is_empty() {
            return Err(StoreError::NotFound);
        }
        let article = page.loaded_for.article.unwrap_or(article);
        let is_new_owners = is_of_new_owner(&tx, article, &page.final_url)?;
        // The user may have saved it meanwhile.
        let is_frozen = is_frozen(&tx, article)?;
        let source = ContentSource::Page;
        let mut version = Version {
            entry: page.loaded_for,
            metadata: page.metadata,
            tags: page.tags,
            block_format: BLOCK_FORMAT,
            content: Extracted {
                blocks: page.blocks,
                text: page.text,
            },
            is_excerpt: false,
            is_covered: false,
            lacks_pictures: false,
            origin: Some(without_login(page.final_url)),
            text_of: None,
        };
        if is_frozen
            && !is_new_owners
            && let Some(address) = &version.origin
        {
            let lead = merge::lead(&tx, article)?;
            let shown = merge::stored_choice(&tx, lead, &merge::members(&tx, lead)?)?;
            // A damaged page is not shown.
            let shows_page = || -> Result<bool, StoreError> {
                let stored = || readable(stored_version(&tx, article, source));
                Ok(shown.shows_page(&tx)? && stored()?.flatten().is_some())
            };
            if is_misplaced(&tx, &shown, address, &version.entry, &version.metadata)?
                && !shows_page()?
            {
                return Ok(false);
            }
        }
        let place = place_of_page(&tx, article, &version, is_frozen, is_new_owners)?;
        if place != Outcome::Takes {
            match place {
                Outcome::Waits => versions::keep_refused(&tx, article, source, &mut version)?,
                _ => {
                    if let Some(shown) = readable(stored_version(&tx, article, source))?.flatten() {
                        versions::note_return(&tx, article, source, &shown)?;
                    }
                }
            }
            let loaded_for = version.entry.fingerprint;
            if !is_frozen {
                keep_page(&tx, article, Some(loaded_for))?;
            } else if newest_entry(&tx, article)?.is_some_and(|one| one.fingerprint == loaded_for) {
                count_as_loaded(&tx, article, loaded_for)?;
            }
            // The title of the shown page may count again.
            let changed = BTreeSet::from([article]);
            update_lists(&tx, &changed)?;
            search::index_all(&tx, &changed)?;
            tx.commit()?;
            return Ok(true);
        }
        let before = BeforePage::of(&tx, article)?;
        save_version(&tx, article, source, &mut version, &|_| false)?;
        if is_frozen {
            // The excerpt that is saved belongs to an older entry, but this is the page that it waited for.
            count_feed_as(&tx, article, version.entry.fingerprint)?;
        }
        versions::page_came(&tx, article)?;
        pictures::page_came(&tx, article, value(&version.metadata.image))?;
        if is_new_owners {
            pictures::words_moved(&tx, article)?;
        }
        merge::page_changed(&tx, article, &before)?;
        let mut changed = match feed_of(&tx, article)? {
            Some(feed) => merge::place(&tx, feed, &[article])?,
            None => BTreeSet::new(),
        };
        changed.insert(article);
        if is_frozen {
            // Again, because that entry tells now whether the page is shown.
            update_lists(&tx, &BTreeSet::from([article]))?;
        }
        search::index_all(&tx, &changed)?;
        tx.commit()?;
        Ok(true)
    }

    /// An article, combined from what its feed and its page say. A damaged page counts as not
    /// loaded, so that it is loaded again.
    pub fn article(&self, id: Uuid) -> Result<Option<Article>, StoreError> {
        // The store is free again before two long texts are compared, which takes a while.
        let (stored, texts, comments) = {
            let conn = self.conn();
            let Some(stored) = stored(&conn, id)? else {
                return Ok(None);
            };
            let comments = possible_comments(&conn, &stored)?;
            let texts = Texts::of(&conn, &stored.shown, stored.items.len() == 1)?;
            (stored, texts, comments)
        };
        let mut article = stored.combine();
        if let Some(texts) = texts {
            article.history = texts.history(&article);
        }
        // Beside an excerpt, nobody can tell a comment from the rest of the article.
        if !article.is_excerpt {
            article.comment = first_comment(&article, comments);
        }
        Ok(Some(article))
    }

    /// The words of an article as the reader shows them, for an AI with this reach. The permission is read in the same
    /// moment, and without it there is no text: `NotAllowed`. An AI on this computer needs none.
    ///
    /// Of a story that several feeds have, only the one whose text is shown decides, also for a page that was loaded
    /// for it. Nothing of the others is in it, so no comment of another feed, and no name or address of a feed.
    pub fn text_for_ai(&self, article: Uuid, reach: Reach) -> Result<TextForAi, StoreError> {
        let (stored, feeds, is_private) = {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            let stored = stored(&tx, article)?.ok_or(StoreError::NotFound)?;
            let feeds = own_feeds(&tx, stored.shown.article)?;
            let is_private = may_read(&tx, &feeds, reach)?.ok_or(StoreError::NotAllowed)?;
            (stored, feeds, is_private)
        };
        let article = stored.combine();
        Ok(TextForAi::new(
            article.metadata.title.map(|title| title.value),
            plain_text(&article.blocks),
            is_private,
            feeds,
        ))
    }

    /// The newest articles, by `sort_date`. Damaged ones are left out: see `skipped`.
    pub fn latest(&self, limit: u32) -> Result<Vec<ArticleSummary>, StoreError> {
        let (latest, skipped) = cards(
            &self.conn(),
            "SELECT * FROM article_card ORDER BY sort_date DESC, id DESC",
            [],
            limit,
            List::Other,
        )?;
        self.skipped_articles.store(skipped, Ordering::Relaxed);
        Ok(latest)
    }
}

/// `Store::article` for code that has the connection already, such as inside a transaction. It never has
/// a comment, which only the reader shows.
pub(super) fn read(conn: &Connection, id: Uuid) -> Result<Option<Article>, StoreError> {
    Ok(stored(conn, id)?.map(Stored::combine))
}

/// The same with what is shown of its story.
pub(super) fn read_shown(
    conn: &Connection,
    id: Uuid,
) -> Result<Option<(Article, Shown)>, StoreError> {
    let stored = stored(conn, id)?;
    Ok(stored.map(|stored| {
        let shown = stored.shown;
        (stored.combine(), shown)
    }))
}

/// A former text of `article` as the reader shows it, with what its story has now. Nothing is mixed in from
/// the shown one.
pub(super) fn as_article(
    conn: &Connection,
    story: Article,
    article: Uuid,
    source: ContentSource,
    version: Version,
) -> Result<Article, StoreError> {
    let is_page = source == ContentSource::Page;
    let feed = feed_of(conn, article)?;
    let tags = without_site_wide(conn, feed.as_slice(), version.tags, &mut HashMap::new())?;
    let (metadata, link) = match is_page {
        true => (
            page_alone(version.metadata, version.origin.as_ref()),
            version.origin,
        ),
        false => (version.metadata, version.entry.link()),
    };
    let feed_title = newest_item(conn, article)?.feed_title;
    Ok(Article {
        entry_link: link.clone(),
        link,
        content_source: source,
        text_source: source,
        page_outdated: false,
        feed_version: version.entry,
        tags,
        opening: match &metadata.title {
            Some(_) => None,
            None => start_of_words(&version.content.text)
                .or_else(|| start_of_descriptions(&version.content.blocks)),
        },
        site: value(&metadata.site_name).cloned().unwrap_or(feed_title),
        metadata,
        blocks: version.content.blocks,
        is_excerpt: version.is_excerpt,
        feed_is_excerpt: version.is_excerpt,
        feed_lacks_pictures: version.lacks_pictures,
        audio: None,
        page_unused: false,
        comment: None,
        icon: story.icon.filter(|_| !is_page),
        history: History::default(),
        ..story
    })
}

/// An article as it would be shown without the others of its group.
pub(super) fn read_alone(conn: &Connection, id: Uuid) -> Result<Option<Article>, StoreError> {
    let lead = merge::lead(conn, id)?;
    Ok(stored_as(conn, lead, &[id], Shown::alone(conn, id)?)?.map(Stored::combine))
}

/// What all items of one document share while they are saved.
struct Document<'a> {
    /// The addresses of the feed itself.
    own: &'a [&'a Url],
    /// What the other feeds added in the last day. Read once, when something is new.
    others: Option<NewContent>,
    /// The new episodes of unchanged entries, each with its row in `item` and its article.
    sounds: Vec<(i64, Uuid, Option<Audio>)>,
}

/// Whether a row of `item` has exactly this episode, or none as well.
fn has_audio(conn: &Connection, row: i64, audio: Option<&Audio>) -> rusqlite::Result<bool> {
    conn.prepare_cached("SELECT 1 FROM item WHERE id = ?1 AND audio IS ?2 AND audio_seconds IS ?3")?
        .exists(params![
            row,
            audio.map(|audio| audio.url.as_str()),
            audio.and_then(|audio| audio.seconds)
        ])
}

/// Stores the episode of an entry in its row. When the article is then shown in another way than
/// `before` the entry was saved, its lists are written again, and the answer is true.
fn save_sound(
    tx: &Transaction,
    row: i64,
    article: Uuid,
    audio: Option<&Audio>,
    before: Use,
) -> Result<bool, StoreError> {
    tx.prepare_cached("UPDATE item SET audio = ?2, audio_seconds = ?3 WHERE id = ?1")?
        .execute(params![
            row,
            audio.map(|audio| audio.url.as_str()),
            audio.and_then(|audio| audio.seconds)
        ])?;
    if Shown::alone(tx, article)?.how == before {
        let lead = merge::lead(tx, article)?;
        let shown = merge::stored_choice(tx, lead, &merge::members(tx, lead)?)?;
        merge::note_sound(tx, &shown)?;
        return Ok(false);
    }
    update_lists(tx, &BTreeSet::from([article]))?;
    // A page that is not shown any more does not tell where the article leads, and the other way round.
    merge::edited(tx, article)?;
    Ok(true)
}

/// The feeds with an entry of this one article, and not of its group.
fn own_feeds(conn: &Connection, article: Uuid) -> rusqlite::Result<Vec<Uuid>> {
    let mut feeds =
        conn.prepare_cached("SELECT DISTINCT feed_id FROM item WHERE article_id = ?1")?;
    let feeds = feeds.query_map([Id(article)], |row| Ok(row.get::<_, Id>(0)?.0))?;
    feeds.collect()
}

/// What is stored about an article, before it is combined.
struct Stored {
    lead: Uuid,
    /// The article whose content is shown, and how.
    shown: Shown,
    feed: Version,
    page: Option<Version>,
    /// Whether the page belongs to another entry than the text of the feed beside it.
    is_apart: bool,
    page_outdated: bool,
    /// The newest one, also when its text only waits.
    entry: FeedVersion,
    opening: Option<String>,
    tags: Vec<PublisherTag>,
    /// The newest item of each article of the group, and that of the one that is shown.
    items: Vec<Newest>,
    newest: Newest,
    /// That of the feed whose article is shown.
    icon: Option<FileKey>,
    topics: Vec<&'static str>,
    no_pages: bool,
    saved: bool,
    done: bool,
}

fn stored(conn: &Connection, id: Uuid) -> Result<Option<Stored>, StoreError> {
    let lead = merge::lead(conn, id)?;
    let members = merge::members(conn, lead)?;
    let shown = merge::stored_choice(conn, lead, &members)?;
    stored_as(conn, lead, &members, shown)
}

fn stored_as(
    conn: &Connection,
    lead: Uuid,
    members: &[Uuid],
    shown: Shown,
) -> Result<Option<Stored>, StoreError> {
    let id = shown.article;
    let Some(mut feed) = stored_version(conn, id, ContentSource::Feed)? else {
        return Ok(None);
    };
    let page = readable(stored_version(conn, id, ContentSource::Page))?.flatten();
    let is_apart = page
        .as_ref()
        .is_some_and(|page| page.entry.fingerprint != feed.entry.fingerprint);
    let (saved, done) = conn
        .prepare_cached("SELECT saved, done FROM article_card WHERE id = ?1")?
        .query_row([Id(lead)], |row| Ok((row.get(0)?, row.get(1)?)))?;
    // The texts of a saved article stay as they are, so only its item knows what the feed says now. Not when
    // somebody else may say that.
    let is_frozen = saved && merge::shown(conn, lead)? == id && !is_from_old_owner(conn, id)?;
    let newest = match is_frozen {
        true => newest_entry(conn, id)?,
        false => None,
    };
    let page_outdated = match (&newest, &page) {
        (Some(newest), Some(page)) => {
            page.entry.fingerprint != newest.fingerprint
                && may_be_newer(conn, id, shown.how, &page.entry)?
        }
        _ => is_apart,
    };
    let entry = newest.unwrap_or_else(|| feed.entry.clone());
    // The page of what may be another story counts as not loaded.
    let mut page =
        page.filter(|page| shown.how == Use::PageAlone || feed.entry.shows_page_of(&page.entry));
    // A damaged page has nothing to show. What its feed says is then no more than an excerpt.
    let shown = match (&page, shown.how) {
        (None, Use::PageAlone) => Shown {
            how: Use::Excerpt,
            ..shown
        },
        _ => shown,
    };
    if let (Some(page), Use::PageAlone) = (&mut page, shown.how)
        && page.origin.is_none()
    {
        page.origin = merge::page_origin(conn, id)?;
    }
    // A list reads the same words, and most articles have a title.
    let has_title = |version: &Version| version.metadata.title.is_some();
    let opening = match has_title(&feed) && page.as_ref().is_none_or(has_title) {
        true => None,
        false => opening(conn, &shown)?,
    };
    let mut tags = match shown.how.has_feed() {
        true => std::mem::take(&mut feed.tags),
        false => vec![],
    };
    if let Some(page) = page.as_ref().filter(|_| shown.how.has_page()) {
        tags.extend_from_slice(&page.tags);
    }
    let tags = without_site_wide(
        conn,
        feed_of(conn, id)?.as_slice(),
        tags,
        &mut HashMap::new(),
    )?;
    let items = members.iter().map(|member| newest_item(conn, *member));
    let items = items.collect::<rusqlite::Result<Vec<_>>>()?;
    let others = items.iter().map(|item| item.source.feed_id);
    let mut no_pages = false;
    for (member, item) in members.iter().zip(&items) {
        no_pages |= item.no_pages && merge::may_forbid_pages(conn, *member, members)?;
    }
    let place = members.iter().position(|member| *member == id);
    let newest = items[place.unwrap_or_default()].clone();
    let topics = topics_of_story(conn, newest.source.feed_id, others)?;
    // Unlike that of a group, the page of an entry with sound is only shown when it is of the same site. A
    // saved group that shows the sound keeps it.
    if !no_pages
        && let Some(link) = &newest.link
        && (members.len() < 2 || merge::keeps_sound(conn, id)?)
    {
        let shows_own_page = page.is_some() && shown.how == Use::Own;
        let is_sound = newest.audio.as_ref().is_some_and(|audio| audio.is_at(link));
        no_pages |= !shows_own_page && (is_sound || !merge::may_show_page(conn, id, link)?);
    }
    if saved && let Some(link) = &newest.link {
        no_pages |= is_of_new_owner(conn, id, link)?;
    }
    Ok(Some(Stored {
        lead,
        shown,
        feed,
        page,
        is_apart,
        page_outdated,
        entry,
        opening,
        tags,
        items,
        newest,
        icon: icon_beside(conn, id)?,
        topics,
        no_pages,
        saved,
        done,
    }))
}

/// What each feed from another site than the shown text says, for `first_comment`.
fn possible_comments(conn: &Connection, stored: &Stored) -> rusqlite::Result<Vec<Comment>> {
    let is_excerpt =
        stored.shown.how == Use::Own && stored.page.is_none() && stored.feed.is_excerpt;
    if is_excerpt || !stored.shown.how.has_page() {
        return Ok(vec![]);
    }
    let mut comments = vec![];
    for (article, site) in merge::commenters(conn, stored.lead, &stored.shown, stored.saved)? {
        // Damage to one costs no more than its box.
        comments.extend(readable(comment(conn, article, &site))?.flatten());
    }
    Ok(comments)
}

/// What the feed of an article says, whose text came from `site`.
fn comment(conn: &Connection, article: Uuid, site: &Url) -> rusqlite::Result<Option<Comment>> {
    let Some(feed) = feed_of(conn, article)? else {
        return Ok(None);
    };
    let Some(version) = stored_version(conn, article, ContentSource::Feed)? else {
        return Ok(None);
    };
    Ok(Some(Comment {
        feed: title_of(conn, feed)?,
        host: public_site(conn, feed, site)?,
        language: version.metadata.language.map(|language| language.value),
        blocks: version.content.blocks,
        icon: icon_beside(conn, article)?,
    }))
}

/// The first that says something which the shown text does not.
fn first_comment(article: &Article, comments: Vec<Comment>) -> Option<Comment> {
    if comments.is_empty() {
        return None;
    }
    let Metadata {
        title, description, ..
    } = &article.metadata;
    let about = [title, description].map(|text| value(text).map_or("", String::as_str));
    let shown = [about[0], about[1], &plain_text(&article.blocks)].join("\n");
    let page = Page::new(&shown);
    let mut comments = comments.into_iter();
    comments.find(|comment| page.is_commented_by(&comment.blocks))
}

/// The newest item has the ID that the feed uses now.
fn newest_item(conn: &Connection, article: Uuid) -> rusqlite::Result<Newest> {
    conn.prepare_cached(
        "SELECT feed_id, item_key, link, discussion, points, audio, audio_seconds, url, title, name,
             no_pages AND subscription.id IS NOT NULL AND deleted_at IS NULL AS no_pages,
             ifnull(full_page AND deleted_at IS NULL, 0) AS full_page
         FROM item
         JOIN feed ON feed.id = feed_id
         LEFT JOIN subscription USING (feed_id)
         WHERE article_id = ?1
         ORDER BY item.id DESC
         LIMIT 1",
    )?
    .query_row([Id(article)], |row| {
        let feed_title: String = row.get("title")?;
        let name: Option<String> = or_missing(row, "name")?;
        let source = ArticleSource {
            feed_id: row.get::<_, Id>("feed_id")?.0,
            title: match name {
                Some(name) => name,
                None => match or_missing(row, "url")? {
                    Some(Link(url)) => own_title(&feed_title, &url),
                    None => feed_title.clone(),
                },
            },
            discussion: or_missing(row, "discussion")?.map(|Link(link)| link),
            points: or_missing(row, "points")?,
        };
        let seconds = or_missing(row, "audio_seconds")?;
        let audio = or_missing(row, "audio")?.map(|Link(url)| Audio { url, seconds });
        Ok(Newest {
            source,
            audio,
            item_key: row.get("item_key")?,
            link: row.get::<_, Option<Link>>("link")?.map(|Link(link)| link),
            feed_title,
            no_pages: row.get("no_pages")?,
            full_page: row.get("full_page")?,
        })
    })
}

impl Stored {
    fn combine(self) -> Article {
        let Stored {
            lead,
            shown,
            feed,
            page,
            is_apart,
            page_outdated,
            entry,
            opening,
            tags,
            items,
            newest,
            icon,
            topics,
            no_pages,
            saved,
            done,
        } = self;
        let full_page = items.iter().any(|item| item.full_page);
        // A page is shown alone without the sound of a stranger, which would stand under its name.
        let audio = newest.audio.filter(|_| shown.how.has_feed());
        // What another site says about the story is never all of it.
        let is_own = matches!(shown.how, Use::Own | Use::FeedAlone);
        let feed_is_excerpt = feed.is_excerpt || !is_own;
        let feed_lacks_pictures = feed.lacks_pictures && is_own;
        let mut is_excerpt = feed_is_excerpt;
        let mut page_unused = false;
        let entry_link = newest.link;
        let mut link = entry_link.clone();
        let mut text_source = ContentSource::Feed;
        let (content_source, metadata, content) = match page {
            None => (ContentSource::Feed, feed.metadata, feed.content),
            Some(_) if !shown.how.has_page() => {
                let is_wanted = !feed_is_excerpt && (full_page || feed_lacks_pictures);
                // Beside an episode it is left out on purpose.
                page_unused = is_wanted && !page_outdated && audio.is_none();
                (ContentSource::Page, feed.metadata, feed.content)
            }
            Some(page) if shown.how == Use::PageAlone => {
                is_excerpt = false;
                text_source = ContentSource::Page;
                let metadata = page_alone(page.metadata, page.origin.as_ref());
                // The page may be elsewhere than the link of the feed.
                let is_there =
                    |address: &Url| link.as_ref().is_some_and(|link| same_page(link, address));
                if let Some(address) = page.origin.filter(|address| !is_there(address)) {
                    link = Some(address);
                }
                (ContentSource::Page, metadata, page.content)
            }
            Some(page) => {
                let mut metadata = combined(&page.entry, page.metadata, &feed.entry, feed.metadata);
                let page_text = page.content.text.clone();
                let (content, is_wanted) = match (feed_is_excerpt, feed_lacks_pictures) {
                    // The feed may have corrected what the page still says.
                    (false, _) if is_apart => (feed.content, false),
                    (false, _) if full_page => (
                        with_cut_end(page.content, feed.content, link.as_ref()),
                        true,
                    ),
                    (false, true) => (with_pictures(page.content, feed.content), true),
                    _ => (more_complete(page.content, feed.content), false),
                };
                page_unused = is_wanted && content.text != page_text;
                if content.text == page_text {
                    is_excerpt = false;
                    text_source = ContentSource::Page;
                }
                metadata.word_count = count_words(&content.text);
                (ContentSource::Page, metadata, content)
            }
        };
        let site = value(&metadata.site_name)
            .cloned()
            .unwrap_or(newest.feed_title);
        Article {
            id: lead,
            feed_id: newest.source.feed_id,
            item_key: newest.item_key,
            link,
            entry_link,
            content_source,
            page_outdated,
            feed_version: entry,
            tags,
            blocks: content.blocks,
            is_excerpt,
            feed_is_excerpt,
            feed_lacks_pictures,
            opening: opening.filter(|_| metadata.title.is_none()),
            site,
            saved,
            done,
            sources: items.into_iter().map(|item| item.source).collect(),
            topics,
            audio,
            page_unused,
            no_pages,
            full_page,
            metadata,
            comment: None,
            icon: icon.filter(|_| shown.how.has_feed()),
            text_source,
            history: History::default(),
        }
    }
}

/// The newest item of an article, with what its feed adds.
#[derive(Clone)]
struct Newest {
    source: ArticleSource,
    audio: Option<Audio>,
    item_key: String,
    link: Option<Url>,
    feed_title: String,
    no_pages: bool,
    full_page: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum List {
    Priority,
    Other,
}

/// Reads up to `most` articles from a query over `article_card`, and counts the damaged ones it
/// passes on the way. The query has no limit of its own, or damaged articles would shorten a list.
/// Only `Priority` gives a reason, from a column `reason` beside those of the view.
pub(super) fn cards(
    conn: &Connection,
    sql: &str,
    params: impl Params,
    most: u32,
    list: List,
) -> rusqlite::Result<(Vec<ArticleSummary>, usize)> {
    let has_pictures = settings::stored(conn)?.list_pictures;
    let mut statement = conn.prepare_cached(sql)?;
    let mut site_wide = HashMap::new();
    let mut rows = statement.query(params)?;
    let (mut found, mut skipped) = (Vec::new(), 0);
    while found.len() < most as usize {
        let Some(row) = rows.next()? else {
            break;
        };
        match readable(card(conn, row, list, has_pictures, &mut site_wide))? {
            Some(card) => found.push(card),
            None => skipped += 1,
        }
    }
    Ok((found, skipped))
}

fn card(
    conn: &Connection,
    row: &Row,
    list: List,
    has_pictures: bool,
    site_wide: &mut HashMap<Uuid, HashSet<String>>,
) -> rusqlite::Result<ArticleSummary> {
    let id = row.get::<_, Id>("id")?.0;
    let members = merge::members(conn, id)?;
    let shown = merge::stored_choice(conn, id, &members)?;
    let title: Option<String> = row.get("title")?;
    Ok(ArticleSummary {
        id,
        opening: match title {
            Some(_) => None,
            None => opening(conn, &shown)?,
        },
        title,
        site: row.get("site")?,
        author: row.get("author")?,
        sort_date: row.get::<_, Time>("sort_date")?.0,
        read: row.get("read")?,
        saved: row.get("saved")?,
        done: row.get("done")?,
        reason: match list {
            // A damaged one, or one of a newer version, is none.
            List::Priority => or_missing(row, "reason")?,
            List::Other => None,
        },
        tags: shown_tags(conn, &shown, site_wide)?,
        feeds: feeds_of(conn, id)?,
        // Not needed to show the article, so a damaged one counts as none.
        icon: or_missing(row, "icon")?,
        thumbnail: or_missing(row, "thumbnail")?.filter(|_| has_pictures),
    })
}

/// The first words of what is shown, for an article without a title. Those of the feed stay when its
/// page was loaded too, so that a post keeps its name.
fn opening(conn: &Connection, shown: &Shown) -> rusqlite::Result<Option<String>> {
    let id = shown.article;
    if shown.how == Use::PageAlone {
        return first_words(conn, id, ContentSource::Page);
    }
    match first_words(conn, id, ContentSource::Feed)? {
        None if shown.how.has_page() && shows_page(conn, id)? => {
            first_words(conn, id, ContentSource::Page)
        }
        words => Ok(words),
    }
}

/// The first words of one version, or else what its first picture shows.
fn first_words(
    conn: &Connection,
    article: Uuid,
    source: ContentSource,
) -> rusqlite::Result<Option<String>> {
    let text: Option<String> = conn
        .prepare_cached(
            "SELECT substr(text, 1, 10000) FROM article_content
             WHERE article_id = ?1 AND source = ?2",
        )?
        .query_row(params![Id(article), source], |row| row.get(0))
        .optional()?;
    if let Some(words) = text.and_then(|text| start_of_words(&text)) {
        return Ok(Some(words));
    }
    // A list reads many of these, so none may be long.
    let blocks = conn
        .prepare_cached(
            "SELECT blocks FROM article_content
             WHERE article_id = ?1 AND source = ?2 AND octet_length(blocks) <= 100000",
        )?
        .query_row(params![Id(article), source], |row| row.get(0))
        .optional();
    let blocks: Option<Json<Vec<Block>>> = readable(blocks)?.flatten();
    Ok(blocks.and_then(|Json(blocks)| start_of_descriptions(&blocks)))
}

/// What the first picture with a description shows, as in `start_of_words`.
pub(crate) fn start_of_descriptions(blocks: &[Block]) -> Option<String> {
    descriptions(blocks).into_iter().find_map(start_of_words)
}

/// At most `MAX_OPENING` characters, and no half of an emoji.
pub(crate) fn start_of_words(text: &str) -> Option<String> {
    let text = text.trim_start_matches(|c| !is_visible(c) || is_hidden(c));
    let mut words = plain(text, 2 * MAX_OPENING)?;
    let mut length = 0;
    let fitting = words.graphemes(true).take_while(|letter| {
        length += letter.chars().count();
        length <= MAX_OPENING
    });
    let end = fitting.map(str::len).sum();
    words.truncate(end);
    plain(&words, MAX_OPENING)
}

/// The tags in `Article`, without reading its texts. `site_wide` is as in `without_site_wide`.
pub(super) fn shown_tags(
    conn: &Connection,
    shown: &Shown,
    site_wide: &mut HashMap<Uuid, HashSet<String>>,
) -> rusqlite::Result<Vec<PublisherTag>> {
    let mut tags = match shown.how.has_feed() {
        true => tags(conn, shown.article, ContentSource::Feed)?,
        false => vec![],
    };
    let page = match shown.how.has_page() {
        // Those of a damaged page come back when it is loaded again.
        true => readable(self::tags(conn, shown.article, ContentSource::Page))?.unwrap_or_default(),
        false => vec![],
    };
    if !page.is_empty() && shown.shows_page(conn)? {
        tags.extend(page);
    }
    let feed = feed_of(conn, shown.article)?;
    without_site_wide(conn, feed.as_slice(), tags, site_wide)
}

/// The title as compared between items, or `None` when nothing is left of it.
pub(super) fn title_key(title: &str) -> Option<String> {
    let words: Vec<_> = title.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" ").to_lowercase())
}

/// Tells whether a feed changed an entry. A new block format counts as a change, so that old
/// blocks are replaced.
fn fingerprint(
    block_format: u32,
    item: &NewItem,
    normalized_link: Option<&str>,
) -> rusqlite::Result<i64> {
    let (metadata, is_excerpt) = (&item.metadata, item.is_excerpt);
    fingerprint_with(block_format, item, metadata, is_excerpt, normalized_link)
}

/// The fingerprint that an item has with these instead of its own.
fn fingerprint_with(
    block_format: u32,
    item: &NewItem,
    metadata: &Metadata,
    is_excerpt: bool,
    normalized_link: Option<&str>,
) -> rusqlite::Result<i64> {
    let entry = (
        block_format,
        normalized_link,
        metadata,
        &item.tags,
        &item.blocks,
        is_excerpt,
    );
    let mut json = serde_json::to_vec(&entry).map_err(to_sql_error)?;
    if item.lacks_pictures {
        // Only then, so that all other stored entries keep the fingerprint that they have.
        json.extend(b"lacks_pictures");
    }
    Ok(fnv1a(&json).cast_signed())
}

/// What is stored about an item that was saved before.
struct KnownItem {
    row: i64,
    article: Uuid,
    fingerprint: i64,
    story: Story,
}

/// Where an entry leads.
struct Leads<'a> {
    link: Option<Cow<'a, str>>,
    normalized_link: Option<Cow<'a, str>>,
    discussion: Option<Cow<'a, str>>,
    points: Option<u32>,
    audio: Option<Audio>,
}

impl Leads<'_> {
    /// Those of a stored item.
    fn of(conn: &Connection, item: i64) -> rusqlite::Result<Self> {
        conn.prepare_cached(
            "SELECT link, normalized_link, discussion, points, audio, audio_seconds
             FROM item WHERE id = ?1",
        )?
        .query_row([item], |row| {
            let text = |column| -> rusqlite::Result<_> {
                Ok(or_missing::<String>(row, column)?.map(Cow::Owned))
            };
            let seconds = or_missing(row, "audio_seconds")?;
            Ok(Self {
                link: text("link")?,
                normalized_link: text("normalized_link")?,
                discussion: text("discussion")?,
                points: or_missing(row, "points")?,
                audio: or_missing(row, "audio")?.map(|Link(url)| Audio { url, seconds }),
            })
        })
    }
}

/// How an entry relates to an item that has its ID.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kinship {
    /// Clearly the same story.
    Same,
    /// Probably an edit.
    Unclear,
    /// Another story, for which the feed used the ID again.
    Other,
}

impl KnownItem {
    /// The same title is the same story, whatever its link, because a link may hold a token that
    /// always changes. What may be another story is one for sure only at another page and without
    /// the same date, because an edit of a title often changes the link. But a saved article is
    /// never replaced by what may be another story.
    fn kinship(&self, conn: &Connection, new: &Story) -> rusqlite::Result<Kinship> {
        let old = &self.story;
        if is_known_same(&old.title_key, &new.title_key) {
            return Ok(Kinship::Same);
        }
        let place = old.place_of(new);
        let same_date = is_known_same(&old.published, &new.published);
        Ok(if place == Some(Place::SamePage) && same_date {
            Kinship::Same
        } else if !old.may_differ_from(new, place) {
            Kinship::Unclear
        } else if (place == Some(Place::OtherPage) && !same_date) || is_saved(conn, self.article)? {
            Kinship::Other
        } else {
            Kinship::Unclear
        })
    }
}

impl Story {
    fn of(item: &NewItem) -> Story {
        Story {
            link: item.link.as_ref().map(normalize_link),
            title_key: value(&item.metadata.title).and_then(|title| title_key(title)),
            published: value(&item.metadata.published).map(|date| date.at),
        }
    }

    /// `None` when one of the two has no link.
    fn place_of(&self, new: &Story) -> Option<Place> {
        let parse = |story: &Story| Url::parse(story.link.as_deref()?).ok();
        let (mut old, mut new) = parse(self).zip(parse(new))?;
        if same_page(&old, &new) {
            return Some(Place::SamePage);
        }
        old.set_query(None);
        new.set_query(None);
        Some(match same_page(&old, &new) {
            true => Place::OtherQuery,
            false => Place::OtherPage,
        })
    }

    /// Whether an entry may be another story than this one, by its title and date. At the same page
    /// both have to change: a post that is updated all day, or the newest of many stories at one
    /// address. Elsewhere one is enough.
    fn may_differ_from(&self, new: &Story, place: Option<Place>) -> bool {
        let title = have_changed(&self.title_key, &new.title_key);
        let date = have_changed(&self.published, &new.published);
        match place {
            None | Some(Place::SamePage) => title && date,
            Some(Place::OtherQuery | Place::OtherPage) => title || date,
        }
    }
}

/// Not when they are missing.
fn is_known_same<T: PartialEq>(old: &Option<T>, new: &Option<T>) -> bool {
    old.is_some() && old == new
}

/// Not when one of the two is missing.
fn have_changed<T: PartialEq>(old: &Option<T>, new: &Option<T>) -> bool {
    old.is_some() && new.is_some() && old != new
}

impl FeedVersion {
    /// The link that the entry had, without what only tracks.
    pub(super) fn link(&self) -> Option<Url> {
        Url::parse(self.story.as_ref()?.link.as_ref()?).ok()
    }

    /// Whether a page that was loaded for another version may be shown with this one. Never the
    /// page of what may be another story. The same title and date are the same story also at another
    /// address, which may not work.
    fn shows_page_of(&self, loaded_for: &FeedVersion) -> bool {
        if self.fingerprint == loaded_for.fingerprint {
            return true;
        }
        let stories = loaded_for.story.as_ref().zip(self.story.as_ref());
        stories.is_some_and(|(old, new)| {
            let is_same = is_known_same(&old.title_key, &new.title_key)
                && is_known_same(&old.published, &new.published);
            let place = old.place_of(new);
            is_same || (place != Some(Place::OtherPage) && !old.may_differ_from(new, place))
        })
    }

    /// The same for a page of another site, which is shown alone. Nothing of this version then stands
    /// beside it, so it only has to be the same story, wherever that leads.
    pub(super) fn keeps_page_of(&self, loaded_for: &FeedVersion) -> bool {
        self.fingerprint == loaded_for.fingerprint
            || (loaded_for.story.as_ref().zip(self.story.as_ref()))
                .is_some_and(|(old, new)| !old.may_differ_from(new, Some(Place::SamePage)))
    }

    /// Whether the link still leads to the page that was loaded for another version.
    fn leads_to_page_of(&self, loaded_for: &FeedVersion) -> bool {
        self.fingerprint == loaded_for.fingerprint
            || (self.link().zip(loaded_for.link())).is_some_and(|(new, old)| same_page(&new, &old))
    }
}

/// Combines what a page and a feed of the same site say: see `Use`. The title of a page that was
/// loaded for another title would hide the new one.
fn combined(
    loaded_for: &FeedVersion,
    mut page: Metadata,
    entry: &FeedVersion,
    feed: Metadata,
) -> Metadata {
    let title = |version: &FeedVersion| version.story.as_ref()?.title_key.clone();
    // The same version has the same title, also when one of the two is damaged.
    if loaded_for.fingerprint != entry.fingerprint && title(loaded_for) != title(entry) {
        page.title = None;
    }
    merge_metadata(page, feed)
}

/// Whether two versions came from the same people on one host. A hostile feed could otherwise redirect
/// to the true one first, and then put a false title and image on its words. Stricter than
/// `same_owner`: only the scheme may differ.
pub(super) fn is_same_host(new: Option<Url>, old: Option<Url>) -> bool {
    new.zip(old)
        .is_some_and(|(new, old)| new.host_str() == old.host_str() && same_owner(&new, &old))
}

fn without_query(link: &str) -> &str {
    link.split('?').next().unwrap_or(link)
}

fn find_item(
    conn: &Connection,
    sql: &str,
    params: impl Params,
) -> rusqlite::Result<Option<KnownItem>> {
    conn.prepare_cached(sql)?
        .query_row(params, |row| {
            Ok(KnownItem {
                row: row.get(0)?,
                article: row.get::<_, Id>(1)?.0,
                fingerprint: row.get(2)?,
                // They only help to match entries, so damage must not block the feed.
                story: Story {
                    link: or_missing(row, 3)?,
                    title_key: or_missing(row, 4)?,
                    published: or_missing(row, 5)?.map(|Time(time)| time),
                },
            })
        })
        .optional()
}

/// Finds the newest item with this link and title, whose date is the same or is missing on one side.
fn find_by_link(
    conn: &Connection,
    feed: &Id,
    story: &Story,
) -> rusqlite::Result<Option<KnownItem>> {
    let with_date = |date: Option<Timestamp>| {
        find_item(
            conn,
            "SELECT id, article_id, fingerprint, normalized_link, title_key, published
             FROM item
             WHERE feed_id = ?1 AND normalized_link = ?2 AND title_key = ?3 AND published IS ?4
             ORDER BY id DESC
             LIMIT 1",
            params![feed, story.link, story.title_key, date.map(Time)],
        )
    };
    let same_date = with_date(story.published)?;
    if same_date.is_some() {
        return Ok(same_date);
    }
    // In a query of its own, because with `OR` SQLite would read every episode of a podcast.
    match story.published {
        Some(_) => with_date(None),
        None => find_item(
            conn,
            "SELECT id, article_id, fingerprint, normalized_link, title_key, published
             FROM item
             WHERE feed_id = ?1 AND normalized_link = ?2 AND title_key = ?3
             ORDER BY id DESC
             LIMIT 1",
            params![feed, story.link, story.title_key],
        ),
    }
}

/// Finds the newest item with this title and date, and a link that differs at most in its query.
fn find_with_other_query(
    conn: &Connection,
    feed: &Id,
    story: &Story,
) -> rusqlite::Result<Option<KnownItem>> {
    let Some(link) = story.link.as_deref().map(without_query) else {
        return Ok(None);
    };
    // Between `?` and the character after it are all links with a query. The outer range is for the
    // index: with `OR` alone SQLite would read every item of the feed.
    find_item(
        conn,
        "SELECT id, article_id, fingerprint, normalized_link, title_key, published
         FROM item
         WHERE feed_id = ?1 AND title_key = ?3 AND published = ?4
             AND normalized_link >= ?2 AND normalized_link < ?2 || '@'
             AND (normalized_link = ?2 OR normalized_link >= ?2 || '?')
         ORDER BY id DESC
         LIMIT 1",
        params![feed, link, story.title_key, story.published.map(Time)],
    )
}

/// What a feed or a page says about an article, as it was given.
pub(super) struct Version {
    /// The feed's entry. For a page, the one it was loaded for.
    pub(super) entry: FeedVersion,
    pub(super) metadata: Metadata,
    pub(super) tags: Vec<PublisherTag>,
    pub(super) block_format: u32,
    pub(super) content: Extracted,
    /// Whether `content` is probably only part of the article. Never for a page.
    pub(super) is_excerpt: bool,
    /// Whether `content` is whole all the same. Older versions of the app called it an excerpt while a saved
    /// page stood before it.
    pub(super) is_covered: bool,
    /// Whether the feed left out pictures of `content`. Never for a page.
    pub(super) lacks_pictures: bool,
    /// The site that answered with the feed, or the address of the page. `None` when that was not
    /// stored: see `merge::origin_or_own`.
    pub(super) origin: Option<Url>,
    /// The version that `content` is from, when older versions of the app put it under the title of a much
    /// shorter text that came since. Such a mixture stays until another text takes its place.
    pub(super) text_of: Option<Uuid>,
}

impl Version {
    /// Removes the links that `goes` picks. Returns whether there were any.
    fn remove_links(&mut self, goes: &dyn Fn(&Url) -> bool) -> bool {
        let image = &mut self.metadata.image;
        let has_image = image.take_if(|image| goes(&image.value)).is_some();
        let has_link = remove_links(&mut self.content.blocks, goes);
        if has_link {
            // The words below a picture leave with it.
            self.content.text = plain_text(&self.content.blocks);
            self.metadata.word_count = count_words(&self.content.text);
        }
        has_image | has_link
    }

    /// See `blocks::remove_forced_direction`.
    pub(super) fn remove_forced_direction(&mut self) -> bool {
        let has_any = remove_forced_direction(&mut self.content.blocks);
        if has_any {
            self.content.text = plain_text(&self.content.blocks);
        }
        has_any
    }
}

/// Whether a page that a saved article does not show came from a host where the article cannot be, such as that of
/// a login. It is right on the site of the text, and on the one that the entry links to, as in a link blog. It is
/// also right where the feed answers from now, as after a blog moved, and with the title of the entry, as behind a
/// short link, but not beside a whole text of the story's own site.
fn is_misplaced(
    tx: &Transaction,
    shown: &Shown,
    address: &Url,
    loaded_for: &FeedVersion,
    page: &Metadata,
) -> Result<bool, StoreError> {
    let id = shown.article;
    let is_there = |site: Option<Url>| {
        site.is_some_and(|site| same_page(&site, address) || same_owner(&site, address))
    };
    let link = match loaded_for.link() {
        Some(link) => Some(link),
        None => merge::link(tx, id)?,
    };
    if is_there(link.clone()) || merge::is_from_site(tx, id, &page_key(address))? {
        return Ok(false);
    }
    let links_elsewhere = match &link {
        Some(link) => merge::is_from_elsewhere(tx, id, link)?,
        None => false,
    };
    // What another site says about the story is never all of it.
    let is_whole = shown.how != Use::Excerpt && !merge::is_excerpt(tx, id)?;
    if is_whole && !links_elsewhere {
        return Ok(true);
    }
    let key = |words: &Metadata| value(&words.title).and_then(|title| title_key(title));
    let entry = metadata(tx, id, ContentSource::Feed)?;
    if entry.is_some_and(|(_, entry)| {
        is_known_same(&key(&entry), &key(page)) || !is_whole && has_title_of(page, &entry)
    }) {
        return Ok(false);
    }
    let answers_from = match feed_of(tx, id)? {
        Some(feed) => fetch_state(tx, feed)?.moved_to,
        None => None,
    };
    Ok(!is_there(answers_from))
}

/// Whether a page has the title of an entry, alone or beside the name of its site. Only letters and digits count,
/// because sites write quotes and dashes in their own way. A login page says more, such as "Log in".
fn has_title_of(page: &Metadata, entry: &Metadata) -> bool {
    let key = |text: Option<&String>| text.map_or(String::new(), |text| letters(text));
    let (title, expected) = (key(value(&page.title)), key(value(&entry.title)));
    let site = key(value(&page.site_name));
    !expected.is_empty()
        && (title == expected
            || title == format!("{expected}{site}")
            || title == format!("{site}{expected}"))
}

/// Puts the page of a saved article away when it is not shown and misplaced. It could come to the front once the
/// story has other feeds.
pub(super) fn put_misplaced_page_away(tx: &Transaction, shown: &Shown) -> Result<(), StoreError> {
    let id = shown.article;
    if !matches!(shown.how, Use::FeedAlone | Use::Excerpt) {
        return Ok(());
    }
    let Some((loaded_for, page)) = metadata(tx, id, ContentSource::Page)? else {
        return Ok(());
    };
    let Some(address) = merge::page_origin(tx, id)? else {
        return Ok(());
    };
    if is_misplaced(tx, shown, &address, &loaded_for, &page)?
        && let Some(page) = readable(stored_version(tx, id, ContentSource::Page))?.flatten()
    {
        versions::put_page_away(tx, id, &page)?;
    }
    Ok(())
}

/// What becomes of a page that was just loaded, beside the one that is stored. That one gives way when the
/// reader does not show it.
fn place_of_page(
    tx: &Transaction,
    id: Uuid,
    new: &Version,
    is_frozen: bool,
    is_new_owners: bool,
) -> Result<Outcome, StoreError> {
    // Also for an article of a saved story that shows another one, unlike `is_frozen`.
    if is_new_owners && is_saved(tx, id)? {
        return Ok(Outcome::Waits);
    }
    let Some(old) = readable(stored_version(tx, id, ContentSource::Page))?.flatten() else {
        return Ok(Outcome::Takes);
    };
    // Only a much shorter one may wait beside a text that nobody saved.
    if !is_frozen && !is_much_shorter(new.content.length(), old.content.length()) {
        return Ok(Outcome::Takes);
    }
    let is_shown = Shown::alone(tx, id)?.shows_page(tx)?;
    // The page of another link is not shorter, but another one. A saved article keeps its page all the same.
    if !is_shown || !(is_frozen || leads_to_page(tx, id)?) {
        return Ok(Outcome::Takes);
    }
    let Some(article) = read_alone(tx, id)? else {
        return Ok(Outcome::Takes);
    };
    let is_read = article.text_source == ContentSource::Page;
    let is_apart = versions(tx, id)?
        .is_some_and(|(entry, loaded_for)| entry.fingerprint != loaded_for.fingerprint);
    let site = |version| versions::site_of_text(tx, id, ContentSource::Page, version);
    let is_kin = is_same_host(site(new)?, site(&old)?);
    // Beside a whole text of the feed, the page of the same entry was there and of no use. Another one is
    // not what the user waited for, and neither is that of another site.
    let gives_way = match is_frozen {
        true => is_kin && (article.is_excerpt || (is_apart && !is_read)),
        false => !is_read,
    };
    if gives_way {
        return Ok(Outcome::Takes);
    }
    let standing = Standing {
        is_saved: is_frozen,
        is_excerpt: false,
        is_kin,
    };
    Ok(versions::place(&old, new, standing))
}

/// Whether the text of the feed is from before its address got a new owner.
pub(super) fn is_from_old_owner(conn: &Connection, id: Uuid) -> rusqlite::Result<bool> {
    let Some(feed) = feed_of(conn, id)? else {
        return Ok(false);
    };
    stopped::has_new_owner(
        conn,
        feed,
        versions::seen_at(conn, id, ContentSource::Feed)?,
    )
}

/// Whether the page at this address may be of a new owner of the feed, who did not write the text that is
/// stored. One on another site than the feed is of whom it was before.
fn is_of_new_owner(conn: &Connection, id: Uuid, address: &Url) -> rusqlite::Result<bool> {
    Ok(is_from_old_owner(conn, id)? && !merge::is_from_elsewhere(conn, id, address)?)
}

/// Whether a saved story shows this article, so that its texts stay as they are.
fn is_frozen(tx: &Transaction, id: Uuid) -> Result<bool, StoreError> {
    // Most are not saved, and need no more than this.
    let may_be_saved = tx
        .prepare_cached(
            "SELECT 1 FROM article JOIN item_state
                 ON item_state.article_id IN (article.id, article.lead_id)
             WHERE article.id = ?1 AND saved_at IS NOT NULL AND item_state.deleted_at IS NULL",
        )?
        .exists([Id(id)])?;
    if !may_be_saved {
        return Ok(false);
    }
    merge::mend(tx, id)?;
    Ok(merge::is_saved_as_shown(tx, id)?)
}

/// Whether the page of a changed entry can be a newer text of the one that a saved article shows. What another
/// link leads to is another page, except on the site of the feed.
fn may_be_newer(
    conn: &Connection,
    id: Uuid,
    how: Use,
    loaded_for: &FeedVersion,
) -> rusqlite::Result<bool> {
    let Some(link) = merge::link(conn, id)? else {
        return Ok(false);
    };
    if loaded_for.link().is_some_and(|old| same_page(&old, &link)) {
        return Ok(true);
    }
    Ok(how != Use::PageAlone && merge::is_from_site(conn, id, &page_key(&link))?)
}

/// What the feed says now about an article, whatever text is shown.
fn newest_entry(conn: &Connection, id: Uuid) -> rusqlite::Result<Option<FeedVersion>> {
    let newest = find_item(
        conn,
        "SELECT id, article_id, fingerprint, normalized_link, title_key, published FROM item
         WHERE article_id = ?1 ORDER BY id DESC LIMIT 1",
        [Id(id)],
    )?;
    Ok(newest.map(|item| FeedVersion {
        fingerprint: item.fingerprint,
        story: Some(item.story),
        article: Some(id),
    }))
}

/// Whether the text of the feed belongs to an entry that is gone, because a newer one waited beside it.
pub(super) fn is_behind(conn: &Connection, id: Uuid) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT 1 FROM article_content
         WHERE article_id = ?1 AND source = ?2
             AND feed_version NOT IN (SELECT fingerprint FROM item WHERE article_id = ?1)",
    )?
    .exists(params![Id(id), ContentSource::Feed])
}

/// Counts the text of the feed as that of this entry, though the entry says something else. What waits tells
/// that.
fn note_entry(tx: &Transaction, id: Uuid, entry: &FeedVersion) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE article_content SET feed_version = ?3, entry = ?4
         WHERE article_id = ?1 AND source = ?2",
    )?
    .execute(params![
        Id(id),
        ContentSource::Feed,
        entry.fingerprint,
        entry.story.as_ref().map(Json)
    ])?;
    Ok(())
}

/// Completes texts that an older version of the app stored without their entry, before the item gets another
/// one. Nobody could tell afterwards where they are from.
fn note_former_entry(tx: &Transaction, id: Uuid) -> rusqlite::Result<()> {
    let Some(former) = newest_entry(tx, id)? else {
        return Ok(());
    };
    tx.prepare_cached(
        "UPDATE article_content SET entry = ?4
         WHERE article_id = ?1 AND source = ?2 AND feed_version = ?3 AND entry IS NULL",
    )?
    .execute(params![
        Id(id),
        ContentSource::Feed,
        former.fingerprint,
        former.story.as_ref().map(Json)
    ])?;
    keep_page_entry(tx, id)
}

/// The same for the newest entry, when the text belongs to none any more.
pub(super) fn note_newest_entry(tx: &Transaction, id: Uuid) -> rusqlite::Result<()> {
    let stored = metadata(tx, id, ContentSource::Feed)?;
    if let Some(newest) = newest_entry(tx, id)?
        && let Some((entry, _)) = stored
        && (entry.fingerprint == newest.fingerprint || is_behind(tx, id)?)
        && entry != newest
    {
        note_entry(tx, id, &newest)?;
    }
    Ok(())
}

/// Counts the page of an article as loaded for the version with this fingerprint, or for what the feed says.
/// The story that it was loaded for stays, because it tells where the page is from.
pub(super) fn keep_page(
    tx: &Transaction,
    id: Uuid,
    fingerprint: Option<i64>,
) -> rusqlite::Result<()> {
    keep_page_entry(tx, id)?;
    tx.prepare_cached(
        "UPDATE article_content SET feed_version = ifnull(?3, (
             SELECT feed_version FROM article_content WHERE article_id = ?1 AND source = ?4
         ))
         WHERE article_id = ?1 AND source = ?2",
    )?
    .execute(params![
        Id(id),
        ContentSource::Page,
        fingerprint,
        ContentSource::Feed
    ])?;
    Ok(())
}

/// Notes the link that a page was loaded for, when an older version of the app did not. As long as the item
/// has it: after an edit nobody could tell where the page is from.
fn keep_page_entry(tx: &Transaction, id: Uuid) -> rusqlite::Result<()> {
    let loaded_for = Story {
        link: merge::link(tx, id)?.as_ref().map(normalize_link),
        title_key: None,
        published: None,
    };
    tx.prepare_cached(
        "UPDATE article_content SET entry = ?3
         WHERE article_id = ?1 AND source = ?2 AND entry IS NULL",
    )?
    .execute(params![Id(id), ContentSource::Page, Json(&loaded_for)])?;
    Ok(())
}

/// Notes that the page of the newest entry was loaded, though a saved article goes on showing what it has. Both
/// of its texts still belong together afterwards, or do not, as before.
fn count_as_loaded(tx: &Transaction, id: Uuid, newest: i64) -> rusqlite::Result<()> {
    let Some((entry, page)) = versions(tx, id)? else {
        return Ok(());
    };
    let belong_together = entry.fingerprint == page.fingerprint;
    if belong_together || entry.fingerprint != newest {
        keep_page(tx, id, Some(newest))?;
    }
    if belong_together {
        count_feed_as(tx, id, newest)?;
    }
    Ok(())
}

/// Counts the text of the feed as that of another version of the entry.
fn count_feed_as(tx: &Transaction, id: Uuid, fingerprint: i64) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE article_content SET feed_version = ?3 WHERE article_id = ?1 AND source = ?2",
    )?
    .execute(params![Id(id), ContentSource::Feed, fingerprint])?;
    Ok(())
}

/// Whether a text of this length is probably no new version of the `stored` one, but an excerpt or a
/// login page. Both have to be measured in the same way.
pub(super) fn is_much_shorter(length: usize, stored: usize) -> bool {
    length * 2 < stored
}

/// In bytes, without reading the text. 0 without one.
pub(super) fn text_length(
    conn: &Connection,
    id: Uuid,
    source: ContentSource,
) -> rusqlite::Result<usize> {
    let length: Option<i64> = conn
        .prepare_cached(
            "SELECT octet_length(text) FROM article_content WHERE article_id = ?1 AND source = ?2",
        )?
        .query_row(params![Id(id), source], |row| row.get(0))
        .optional()?;
    Ok(length.map_or(0, |length| length.unsigned_abs() as usize))
}

/// Saves one version of an article over the one of the same source, which is kept when it said something
/// else: see `versions`. That one loses the links that `goes` picks. The signs that force a direction go
/// only here, and not where an entry is parsed: its text can be all that tells it from others.
fn save_version(
    tx: &Transaction,
    id: Uuid,
    source: ContentSource,
    version: &mut Version,
    goes: &dyn Fn(&Url) -> bool,
) -> Result<(), StoreError> {
    let mut old = readable(stored_version(tx, id, source))?.flatten();
    if let Some(old) = &mut old {
        // Older versions of the app left them in.
        old.remove_links(goes);
        old.remove_forced_direction();
    }
    save_over(tx, id, source, old.as_ref(), version)
}

/// The same over a version that was read before, without what `save_version` leaves out.
fn save_over(
    tx: &Transaction,
    id: Uuid,
    source: ContentSource,
    old: Option<&Version>,
    version: &mut Version,
) -> Result<(), StoreError> {
    version.remove_forced_direction();
    let seen_at = match old {
        Some(old) => versions::replace(tx, id, source, old, version)?,
        None => Timestamp::now(),
    };
    write_version(tx, id, source, version, seen_at)?;
    update_lists(tx, &BTreeSet::from([id]))
}

/// The same without a look at what was there, and without the lists.
pub(super) fn write_version(
    tx: &Transaction,
    id: Uuid,
    source: ContentSource,
    version: &Version,
    seen_at: Timestamp,
) -> Result<(), StoreError> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO article_content (
             article_id, source, feed_version, metadata, block_format, blocks, text, is_excerpt,
             entry, lacks_pictures, origin, seen_at, text_of, is_covered
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?
    .execute(params![
        Id(id),
        source,
        version.entry.fingerprint,
        Json(&version.metadata),
        version.block_format,
        Json(&version.content.blocks),
        version.content.text,
        version.is_excerpt,
        version.entry.story.as_ref().map(Json),
        version.lacks_pictures,
        version.origin.as_ref().map(Url::as_str),
        Time(seen_at),
        version.text_of.map(Id),
        version.is_covered
    ])
    .map_err(not_found)?;
    versions::thin(tx, id, source)?;

    tx.prepare_cached("DELETE FROM article_tag WHERE article_id = ?1 AND source = ?2")?
        .execute(params![Id(id), source])?;
    let mut add_tag = tx.prepare_cached(
        "INSERT INTO article_tag (article_id, source, position, display, key)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (n, tag) in (0_u32..).zip(&version.tags) {
        add_tag.execute(params![Id(id), source, n, tag.display, tag.key])?;
    }
    Ok(())
}

pub(super) fn is_saved(conn: &Connection, id: Uuid) -> rusqlite::Result<bool> {
    conn.prepare_cached("SELECT saved FROM article_card WHERE id = ?1")?
        .query_row([Id(merge::lead(conn, id)?)], |row| row.get(0))
}

/// What feeds added within `CONTENT_WINDOW`, in bytes.
#[derive(Clone, Copy)]
struct NewContent {
    /// What is shown.
    shown: u64,
    /// The versions that always stay, and those that may go: see `versions`.
    kept: u64,
    loose: u64,
}

impl NewContent {
    fn of(row: &Row) -> rusqlite::Result<NewContent> {
        let bytes = |column| Ok::<_, rusqlite::Error>(row.get::<_, i64>(column)?.unsigned_abs());
        Ok(NewContent {
            shown: bytes(0)?,
            kept: bytes(1)?,
            loose: bytes(2)?,
        })
    }

    fn all(self) -> u64 {
        self.shown + self.kept + self.loose
    }
}

/// How much one feed may add, when all have added so much.
fn most_content(all: u64) -> u64 {
    if all > MAX_ALL_CONTENT {
        MAX_LATE_CONTENT
    } else {
        MAX_NEW_CONTENT
    }
}

/// Whether a feed may still add what the article got. Old texts are given up before a new one is, and those
/// that always stay have as much room again, so that an article does not stop being updated because of them.
fn has_room(
    tx: &Transaction,
    feed: &Id,
    article: Uuid,
    others: NewContent,
) -> Result<bool, StoreError> {
    let start = Timestamp::now() - CONTENT_WINDOW;
    let own = count_new_content(tx, feed, article, start)?;
    if own.shown > most_content(others.shown + own.shown) {
        return Ok(false);
    }
    let most = most_content(others.all() + own.all());
    let room = most.saturating_sub(own.shown + own.kept);
    versions::give_up(tx, feed, start, own.loose, room)?;
    Ok(own.kept <= most)
}

/// Records what the feed says about an article as new content, and returns what the feed added since
/// `start`. An article counts once, however often it changes, beside the versions that were kept meanwhile.
fn count_new_content(
    tx: &Transaction,
    feed: &Id,
    article: Uuid,
    start: Timestamp,
) -> Result<NewContent, StoreError> {
    let now = Timestamp::now();
    tx.prepare_cached("DELETE FROM recent_content WHERE feed_id = ?1 AND saved_at < ?2")?
        .execute(params![feed, Time(start)])?;
    // A date in the future comes from a wrong clock, and would count for too long. By itself,
    // because an index finds only one range at a time.
    tx.prepare_cached("DELETE FROM recent_content WHERE feed_id = ?1 AND saved_at > ?2")?
        .execute(params![feed, Time(now)])?;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO recent_content (feed_id, article_id, saved_at, bytes)
         SELECT ?1, article_id, ?3,
             octet_length(metadata) + octet_length(blocks) + octet_length(text)
             + ifnull(octet_length(entry), 0)
             + (SELECT ifnull(sum(octet_length(display) + octet_length(key)), 0)
                FROM article_tag WHERE article_id = ?2 AND source = ?4)
             + (SELECT ifnull(sum(octet_length(name)), 0)
                FROM article_author WHERE article_id = ?2)
             -- Most of an item is also in an index.
             + (SELECT sum(
                    -- Also in the key of its article, and in the index of that.
                    3 * ifnull(octet_length(link), 0)
                    + ifnull(octet_length(discussion), 0)
                    + ifnull(octet_length(audio), 0)
                    + 2 * octet_length(item_key)
                    + 2 * ifnull(octet_length(normalized_link), 0)
                    + 2 * ifnull(octet_length(title_key), 0)
                )
                -- More than a feed adds in a day. An article may have many more.
                FROM (SELECT * FROM item WHERE article_id = ?2 ORDER BY id DESC LIMIT 100))
         FROM article_content WHERE article_id = ?2 AND source = ?4",
    )?
    .execute(params![feed, Id(article), Time(now), ContentSource::Feed])
    .map_err(not_found)?;
    versions::count(tx, feed, article, start)?;
    let own = tx
        .prepare_cached(
            "SELECT sum(bytes), sum(kept_bytes), sum(loose_bytes)
             FROM recent_content WHERE feed_id = ?1",
        )?
        .query_row([feed], NewContent::of)?;
    Ok(own)
}

/// What the other feeds added within `CONTENT_WINDOW`.
fn content_of_others(conn: &Connection, feed: &Id) -> rusqlite::Result<NewContent> {
    let now = Timestamp::now();
    conn.prepare_cached(
        // By feed, because those without news leave their old rows.
        "SELECT ifnull(sum(bytes), 0), ifnull(sum(kept_bytes), 0), ifnull(sum(loose_bytes), 0)
             FROM feed CROSS JOIN recent_content ON feed_id = feed.id
             WHERE feed.id <> ?1 AND saved_at BETWEEN ?2 AND ?3",
    )?
    .query_row(
        params![feed, Time(now - CONTENT_WINDOW), Time(now)],
        NewContent::of,
    )
}

/// Works out again what the lists show of these articles, and of their leads. What is damaged counts
/// as missing.
pub(super) fn update_lists(tx: &Transaction, articles: &BTreeSet<Uuid>) -> Result<(), StoreError> {
    let mut leads = BTreeSet::new();
    for article in articles {
        let lead = merge::lead(tx, *article)?;
        leads.insert(lead);
        if lead != *article {
            let alone = Shown::alone(tx, *article)?;
            let own = shown_metadata(tx, &alone)?;
            write_lists(tx, *article, &alone, &own, &own)?;
        }
    }
    // Last, because their date is the newest of the group.
    for lead in leads {
        let alone = Shown::alone(tx, lead)?;
        let own = shown_metadata(tx, &alone)?;
        let members = merge::members(tx, lead)?;
        if members.len() < 2 {
            merge::note_sound(tx, &alone)?;
            write_lists(tx, lead, &alone, &own, &own)?;
            versions::note_saved(tx, lead, &alone)?;
            continue;
        }
        let show = || -> Result<Shown, StoreError> {
            let shown = merge::choose(tx, lead, &members)?;
            merge::note_sound(tx, &shown)?;
            write_lists(tx, lead, &shown, &shown_metadata(tx, &shown)?, &own)?;
            Ok(shown)
        };
        let former = merge::shown(tx, lead)?;
        let mut shown = show()?;
        // What waited beside the text of a saved story waits no longer when another one is shown.
        if former != shown.article && members.contains(&former) && versions::catch_up(tx, former)? {
            shown = show()?;
        }
        versions::note_saved(tx, lead, &shown)?;
    }
    Ok(())
}

/// What an article says by itself, without the others of its group.
pub(super) fn own_metadata(conn: &Connection, id: Uuid) -> rusqlite::Result<Metadata> {
    shown_metadata(conn, &Shown::alone(conn, id)?)
}

/// The details in `Article`, without reading its texts.
fn shown_metadata(conn: &Connection, shown: &Shown) -> rusqlite::Result<Metadata> {
    let id = shown.article;
    let page = match shown.how.has_page() {
        true => metadata(conn, id, ContentSource::Page)?,
        false => None,
    };
    if shown.how == Use::PageAlone {
        let page = page.map(|(_, page)| page).unwrap_or_default();
        return Ok(page_alone(page, merge::page_origin(conn, id)?.as_ref()));
    }
    let (entry, feed) = metadata(conn, id, ContentSource::Feed)?.unwrap_or_default();
    Ok(match page {
        Some((loaded_for, page)) if entry.shows_page_of(&loaded_for) => {
            combined(&loaded_for, page, &entry, feed)
        }
        _ => feed,
    })
}

/// Whose pictures may stand beside title and site. The view `article_card` reads it too.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PicturesOf {
    /// Those of the feed, and then those of its page.
    Own,
    Feed,
    Page,
}

impl ToSql for PicturesOf {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            PicturesOf::Own => "own",
            PicturesOf::Feed => "feed",
            PicturesOf::Page => "page",
        };
        name.to_sql(to)
    }
}

impl FromSql for PicturesOf {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "own" => Ok(PicturesOf::Own),
            "feed" => Ok(PicturesOf::Feed),
            "page" => Ok(PicturesOf::Page),
            // Empty for nobody's.
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

/// Whose pictures may stand beside what is shown, for the column `pictures_of`. A page that is stored but not
/// shown, because it may be of another story, has none to give.
fn pictures_of(conn: &Connection, shown: &Shown) -> rusqlite::Result<PicturesOf> {
    Ok(match shown.how {
        Use::PageAlone => PicturesOf::Page,
        Use::FeedAlone | Use::Excerpt => PicturesOf::Feed,
        Use::Own => match versions(conn, shown.article)? {
            Some((entry, loaded_for)) if !entry.shows_page_of(&loaded_for) => PicturesOf::Feed,
            _ => PicturesOf::Own,
        },
    })
}

/// Writes the row of an article for the lists: the `metadata` of what is `shown`, which may be another article
/// of its group, and the newest date of its `own` and those of the group. Title, site and whose pictures may
/// stand beside them are written in one step, so that no icon ever stands beside another site. A page that is shown alone may
/// not say when it was published, but the article needs a place, so that is then the one of the feed.
fn write_lists(
    tx: &Transaction,
    id: Uuid,
    shown: &Shown,
    metadata: &Metadata,
    own: &Metadata,
) -> Result<(), StoreError> {
    let first_seen = tx
        .prepare_cached("SELECT first_seen FROM article WHERE id = ?1")?
        .query_row([Id(id)], |row| row.get(0));
    let first_seen = readable(first_seen)?.map_or_else(Timestamp::now, |Time(time)| time);
    let of_feed = match own.published {
        Some(_) => None,
        None => self::metadata(tx, id, ContentSource::Feed)?
            .map(|(_, feed)| feed)
            .filter(|feed| feed.published.is_some() || date_of(own).is_none()),
    };
    // SQLite would refuse to write a row whose lead does not exist.
    merge::mend(tx, id)?;
    tx.prepare_cached(
        "UPDATE article SET
             first_seen = ?2,
             sort_date = max(?3, ifnull(
                 (SELECT max(member.sort_date) FROM article AS member WHERE member.lead_id = ?1),
                 ?3
             )),
             title = ?4,
             site_name = ?5,
             shown_id = nullif(?6, ?1),
             pictures_of = ?7
         WHERE id = ?1",
    )?
    .execute(params![
        Id(id),
        Time(first_seen),
        Time(sort_date(of_feed.as_ref().unwrap_or(own), first_seen)),
        value(&metadata.title),
        value(&metadata.site_name),
        Id(shown.article),
        pictures_of(tx, shown)?
    ])?;

    tx.prepare_cached("DELETE FROM article_author WHERE article_id = ?1")?
        .execute([Id(id)])?;
    let mut add_author = tx.prepare_cached(
        "INSERT INTO article_author (article_id, position, name) VALUES (?1, ?2, ?3)",
    )?;
    for (n, name) in (0_u32..).zip(value(&metadata.authors).into_iter().flatten()) {
        add_author.execute(params![Id(id), n, name])?;
    }
    Ok(())
}

/// Whether everything that `update_lists` writes can be read back.
fn lists_are_readable(conn: &Connection, id: Uuid) -> rusqlite::Result<bool> {
    let read = conn
        .prepare_cached(
            "SELECT first_seen, sort_date, title, site_name,
                 (SELECT group_concat(name) FROM article_author WHERE article_id = article.id)
             FROM article WHERE id = ?1",
        )?
        .query_row([Id(id)], |row| {
            let _: (Time, Time) = (row.get(0)?, row.get(1)?);
            let _: [Option<String>; 3] = [row.get(2)?, row.get(3)?, row.get(4)?];
            Ok(())
        });
    Ok(readable(read)?.is_some())
}

pub(super) fn stored_version(
    conn: &Connection,
    id: Uuid,
    source: ContentSource,
) -> rusqlite::Result<Option<Version>> {
    let tags = tags(conn, id, source)?;
    conn.prepare_cached(
        "SELECT feed_version, entry, metadata, blocks, text, block_format, is_excerpt,
             lacks_pictures, origin, text_of, is_covered
         FROM article_content
         WHERE article_id = ?1 AND source = ?2",
    )?
    .query_row(params![Id(id), source], |row| {
        let (Json(metadata), Json(blocks)) = (row.get(2)?, row.get(3)?);
        Ok(Version {
            entry: feed_version(row, 0, id)?,
            metadata,
            tags,
            block_format: row.get(5)?,
            content: Extracted {
                blocks,
                text: row.get(4)?,
            },
            is_excerpt: row.get(6)?,
            lacks_pictures: row.get(7)?,
            origin: or_missing(row, 8)?.map(|Link(origin)| origin),
            text_of: or_missing(row, 9)?.map(|Id(version)| version),
            is_covered: row.get(10)?,
        })
    })
    .optional()
}

/// From the columns `feed_version` and `entry`, which start at `first`.
pub(super) fn feed_version(
    row: &Row,
    first: usize,
    article: Uuid,
) -> rusqlite::Result<FeedVersion> {
    Ok(FeedVersion {
        fingerprint: row.get(first)?,
        story: or_missing(row, first + 1)?.map(|Json(story)| story),
        article: Some(article),
    })
}

/// Whether the article is shown with what its page says. Not when either is missing or damaged.
pub(super) fn shows_page(conn: &Connection, id: Uuid) -> rusqlite::Result<bool> {
    let versions = versions(conn, id)?;
    Ok(versions.is_some_and(|(entry, loaded_for)| entry.shows_page_of(&loaded_for)))
}

/// Whether what the feed says now leads to the page of an article, or to a part of it.
pub(super) fn leads_to_page(conn: &Connection, id: Uuid) -> rusqlite::Result<bool> {
    let versions = versions(conn, id)?;
    Ok(versions.is_some_and(|(entry, loaded_for)| entry.leads_to_page_of(&loaded_for)))
}

/// What the feed says, and what it said when the page was loaded. The stories only when they differ.
pub(super) fn versions(
    conn: &Connection,
    id: Uuid,
) -> rusqlite::Result<Option<(FeedVersion, FeedVersion)>> {
    // `entry` comes after the whole text in the file, so it is read only when it matters.
    let versions = conn
        .prepare_cached(
            "SELECT feed.feed_version, iif(feed.feed_version <> page.feed_version, feed.entry, NULL),
                 page.feed_version, iif(feed.feed_version <> page.feed_version, page.entry, NULL)
             FROM article_content AS feed
             JOIN article_content AS page USING (article_id)
             WHERE article_id = ?1 AND feed.source = ?2 AND page.source = ?3",
        )?
        .query_row(
            params![Id(id), ContentSource::Feed, ContentSource::Page],
            |row| Ok((feed_version(row, 0, id)?, feed_version(row, 2, id)?)),
        )
        .optional();
    Ok(readable(versions)?.flatten())
}

/// With the entry that it belongs to. `None` when it is missing or damaged.
pub(super) fn metadata(
    conn: &Connection,
    id: Uuid,
    source: ContentSource,
) -> rusqlite::Result<Option<(FeedVersion, Metadata)>> {
    let found = conn
        .prepare_cached(
            "SELECT feed_version, entry, metadata FROM article_content
             WHERE article_id = ?1 AND source = ?2",
        )?
        .query_row(params![Id(id), source], |row| {
            let Json(metadata) = row.get(2)?;
            Ok((feed_version(row, 0, id)?, metadata))
        })
        .optional();
    Ok(readable(found)?.flatten())
}

fn tags(conn: &Connection, id: Uuid, source: ContentSource) -> rusqlite::Result<Vec<PublisherTag>> {
    conn.prepare_cached(
        "SELECT display, key FROM article_tag
         WHERE article_id = ?1 AND source = ?2
         ORDER BY position",
    )?
    .query_map(params![Id(id), source], |row| {
        Ok(PublisherTag {
            display: row.get(0)?,
            key: row.get(1)?,
        })
    })?
    .collect()
}

/// Leaves out the tags that are site-wide in any of `feeds`, and repeated ones. `known`
/// keeps the site-wide tags of each feed between calls.
fn without_site_wide(
    conn: &Connection,
    feeds: &[Uuid],
    mut tags: Vec<PublisherTag>,
    known: &mut HashMap<Uuid, HashSet<String>>,
) -> rusqlite::Result<Vec<PublisherTag>> {
    if tags.is_empty() {
        return Ok(tags);
    }
    for &feed in feeds {
        let site_wide = match known.entry(feed) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(site_wide_tags(conn, feed)?),
        };
        tags.retain(|tag| !site_wide.contains(&tag.key));
    }
    Ok(clean_tags(tags.into_iter().map(|tag| tag.display)))
}

/// The feed that an article belongs to, whichever stands for it.
pub(super) fn feed_of(conn: &Connection, article: Uuid) -> rusqlite::Result<Option<Uuid>> {
    let feed = conn
        .prepare_cached("SELECT feed_id FROM item WHERE article_id = ?1 LIMIT 1")?
        .query_row([Id(article)], |row| or_missing(row, 0))
        .optional()?;
    Ok(feed.flatten().map(|Id(feed)| feed))
}

/// The feeds that have the story of a lead, in the order in which they brought it.
pub(super) fn feeds_of(conn: &Connection, lead: Uuid) -> rusqlite::Result<Vec<Uuid>> {
    let feeds = merge::members(conn, lead)?
        .into_iter()
        .filter_map(|member| feed_of(conn, member).transpose());
    feeds.collect()
}

/// The keys of the feed's site-wide tags. Only what the feed says counts. Worked out when reading,
/// so the rule can change.
fn site_wide_tags(conn: &Connection, feed: Uuid) -> rusqlite::Result<HashSet<String>> {
    let mut statement = conn.prepare_cached(
        "WITH recent AS (
             SELECT DISTINCT article_id, sort_date FROM item JOIN article ON article.id = article_id
             WHERE feed_id = ?1
             ORDER BY sort_date DESC, article_id DESC
             LIMIT ?2
         )
         SELECT key FROM article_tag JOIN recent USING (article_id)
         WHERE source = ?4
         GROUP BY key
         HAVING (SELECT count(*) FROM recent) >= ?3
             AND count(DISTINCT article_id) * 2 > (SELECT count(*) FROM recent)",
    )?;
    let keys = statement.query_map(
        params![Id(feed), RECENT_ITEMS, MIN_ITEMS, ContentSource::Feed],
        |row| row.get(0),
    )?;
    // A damaged key must not hide the feed's other articles.
    Ok(collect_readable(keys)?.0.into_iter().collect())
}

impl ToSql for ContentSource {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            ContentSource::Feed => "feed",
            ContentSource::Page => "page",
        };
        name.to_sql(to)
    }
}

impl FromSql for ContentSource {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "feed" => Ok(ContentSource::Feed),
            "page" => Ok(ContentSource::Page),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_block_format_changes_every_fingerprint() {
        let item = NewItem {
            feed_id: Uuid::nil(),
            item_key: String::new(),
            link: None,
            metadata: Metadata::default(),
            tags: vec![],
            blocks: vec![],
            text: String::new(),
            is_excerpt: false,
            lacks_pictures: false,
            discussion: None,
            points: None,
            audio: None,
            origin: None,
        };
        let of = |format| fingerprint(format, &item, None).unwrap();
        assert_ne!(of(1), of(2));
    }
}
