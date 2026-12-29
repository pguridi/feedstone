//! The topics that the user chose, and those of each feed.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use jiff::{SignedDuration, Timestamp};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use uuid::Uuid;

use super::address::is_followed;
use super::feeds::change_subscription;
use super::{Id, Link, Store, StoreError, Time, collect_readable, or_missing};
use crate::catalogue;
use crate::rank::stands_for;

/// How many topics are suggested, and how many feeds one needs for that.
const MAX_SUGGESTED: usize = 6;
const MIN_FEEDS: u32 = 2;

/// What the user chose about the topic of a feed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FeedTopic {
    /// As the catalogue says.
    #[default]
    Automatic,
    /// None at all, whatever the catalogue says.
    None,
    Chosen(&'static str),
}

/// The topics for the screen that chooses them. All are IDs of `catalogue::topics`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Topics {
    /// In the order of the list.
    pub chosen: Vec<&'static str>,
    /// Those that at least two followed feeds have and that no chosen one includes, the most frequent first.
    pub suggested: Vec<&'static str>,
    /// How many followed feeds each topic has, with those of the topics below it. None is left out.
    pub feeds: HashMap<&'static str, u32>,
    /// The followed feeds without a topic, except those that the user wants to have none.
    pub without: Vec<Uuid>,
}

/// The topics of one feed, and where they come from.
pub(super) struct OfFeed {
    pub topics: Vec<&'static str>,
    /// Only what still counts.
    pub choice: FeedTopic,
    /// Whether it would have topics, had its address not possibly got another owner.
    pub is_lost: bool,
}

impl OfFeed {
    /// From the columns `url`, `topic`, `topic_at` and `new_owner_at`. What the user chose counts when it is
    /// from after the last new owner, and what the catalogue says when there was none. A feed is known
    /// only by an address that the catalogue has for it, the main one or another, because it writes its name and its
    /// site itself.
    pub fn from_row(row: &Row) -> rusqlite::Result<OfFeed> {
        let has_new_owner = row.get_ref("new_owner_at")? != ValueRef::Null;
        let choice = or_missing(row, "topic")?.unwrap_or_default();
        // Text of one length, so it sorts by time. In doubt it is from before.
        let counts = !has_new_owner || {
            let owner: Option<String> = or_missing(row, "new_owner_at")?;
            let chosen: Option<String> = or_missing(row, "topic_at")?;
            owner.is_some() && chosen > owner
        };
        let known = || {
            let url = or_missing(row, "url")?.map(|Link(url)| url);
            let known = url.and_then(|url| catalogue::known_at(&url));
            Ok::<_, rusqlite::Error>(known.map(|feed| feed.topics.iter().map(String::as_str)))
        };
        let (topics, choice, is_lost) = match choice {
            FeedTopic::Chosen(topic) if counts => (vec![topic], choice, false),
            FeedTopic::None if counts => (vec![], choice, false),
            _ if has_new_owner => {
                let is_lost = matches!(choice, FeedTopic::Chosen(_)) || known()?.is_some();
                (vec![], FeedTopic::Automatic, is_lost)
            }
            _ => {
                let topics = known()?.into_iter().flatten().collect();
                (topics, FeedTopic::Automatic, false)
            }
        };
        Ok(OfFeed {
            topics,
            choice,
            is_lost,
        })
    }
}

/// A followed feed, for all who need the topics of every one.
pub(super) struct Followed {
    pub id: Uuid,
    pub is_important: bool,
    pub topics: Vec<&'static str>,
    pub choice: FeedTopic,
}

pub(super) fn followed(conn: &Connection) -> rusqlite::Result<Vec<Followed>> {
    let mut statement = conn.prepare_cached(
        "SELECT feed.id, important, url, topic, topic_at, new_owner_at
         FROM feed JOIN subscription ON feed_id = feed.id
         WHERE deleted_at IS NULL
         ORDER BY feed.id",
    )?;
    let feeds = statement.query_map([], |row| {
        let OfFeed { topics, choice, .. } = OfFeed::from_row(row)?;
        Ok(Followed {
            id: row.get::<_, Id>("id")?.0,
            is_important: row.get("important")?,
            topics,
            choice,
        })
    })?;
    Ok(collect_readable(feeds)?.0)
}

impl Store {
    pub fn topics(&self) -> Result<Topics, StoreError> {
        let conn = self.conn();
        let chosen = chosen(&conn)?;
        let mut own = HashMap::new();
        let mut feeds = HashMap::new();
        let mut without = vec![];
        for feed in followed(&conn)? {
            let Followed {
                id, topics, choice, ..
            } = feed;
            if topics.is_empty() && choice != FeedTopic::None {
                without.push(id);
            }
            for topic in &topics {
                *own.entry(*topic).or_insert(0) += 1;
            }
            let above = topics.iter().filter_map(|topic| catalogue::above(topic));
            let all: HashSet<_> = topics.iter().copied().chain(above).collect();
            for topic in all {
                *feeds.entry(topic).or_insert(0) += 1;
            }
        }
        let all_chosen = chosen.iter().copied().collect();
        let ids = catalogue::topics().iter().map(|topic| topic.id.as_str());
        let mut suggested: Vec<_> = ids
            .filter(|topic| own.get(topic).is_some_and(|count| *count >= MIN_FEEDS))
            .filter(|topic| stands_for(&[topic], &all_chosen).is_none())
            .collect();
        // Equal ones stay in the order of the list.
        suggested.sort_by_key(|topic| Reverse(own[topic]));
        suggested.truncate(MAX_SUGGESTED);
        Ok(Topics {
            chosen,
            suggested,
            feeds,
            without,
        })
    }

    /// Chooses these topics and no others. `NotAllowed` when one is not of the list, or when there are more than
    /// the list has. A new one also gets the free places of a day that was closed, when the user sees Home again.
    pub fn set_topics(&self, ids: &[&'static str]) -> Result<(), StoreError> {
        let is_known = |id: &&str| catalogue::topic(id).is_some();
        if ids.len() > catalogue::topics().len() || !ids.iter().all(is_known) {
            return Err(StoreError::NotAllowed);
        }
        let now = Time(Timestamp::now());
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = chosen(&tx)?;
        for id in before.iter().filter(|id| !ids.contains(id)) {
            tx.prepare_cached(
                "UPDATE interest SET
                     deleted_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
                 WHERE kind = 'topic' AND value = ?1",
            )?
            .execute(params![id, now])?;
        }
        for id in ids.iter().filter(|id| !before.contains(id)) {
            tx.prepare_cached(
                "INSERT INTO interest (id, kind, value, updated_at, device_id)
                 VALUES (?1, 'topic', ?2, ?3, (SELECT id FROM device))
                 ON CONFLICT (kind, value) DO UPDATE SET
                     updated_at = excluded.updated_at,
                     device_id = excluded.device_id,
                     deleted_at = NULL",
            )?
            .execute(params![Id(Uuid::now_v7()), id, now])?;
        }
        self.choice().get_or_insert_default();
        tx.commit()?;
        Ok(())
    }

    /// `NotAllowed` for a topic that is not of the list.
    pub fn set_feed_topic(&self, feed: Uuid, topic: FeedTopic) -> Result<(), StoreError> {
        if let FeedTopic::Chosen(id) = topic
            && catalogue::topic(id).is_none()
        {
            return Err(StoreError::NotAllowed);
        }
        let conn = self.conn();
        if !is_followed(&conn, feed)? {
            return Err(StoreError::NotFound);
        }
        self.choice().get_or_insert_default();
        give_topic(&conn, feed, topic, &Time(Timestamp::now()))
    }
}

/// `Store::set_feed_topic` for code that has the connection already, and a topic that is known.
pub(super) fn give_topic(
    conn: &Connection,
    feed: Uuid,
    topic: FeedTopic,
    now: &Time,
) -> Result<(), StoreError> {
    let owner = conn
        .prepare_cached("SELECT new_owner_at FROM feed WHERE id = ?1")?
        .query_row([Id(feed)], |row| or_missing::<Time>(row, 0))?;
    // An owner from the future was noted by a clock that was ahead. This one is chosen after it.
    let after = owner.and_then(|Time(owner)| owner.checked_add(SignedDuration::from_nanos(1)).ok());
    let chosen_at = Time(after.map_or(now.0, |after| now.0.max(after)));
    change_subscription(
        conn,
        "UPDATE subscription SET
             topic = ?2, topic_at = ?4, updated_at = ?3, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1",
        params![Id(feed), topic, now, chosen_at],
    )
}

/// The address has a new owner now. What was chosen while the clock was ahead ends too.
pub(super) fn end_topic(conn: &Connection, feed: Uuid, now: &Time) -> rusqlite::Result<()> {
    conn.prepare_cached(
        "UPDATE subscription SET
             topic_at = ?2, updated_at = ?2, device_id = (SELECT id FROM device)
         WHERE feed_id = ?1 AND topic_at > ?2",
    )?
    .execute(params![Id(feed), now])?;
    Ok(())
}

/// The topics that the user chose, in the order of the list. One that this version does not know is left out.
pub(super) fn chosen(conn: &Connection) -> rusqlite::Result<Vec<&'static str>> {
    let mut chosen = conn
        .prepare_cached("SELECT value FROM interest WHERE kind = 'topic' AND deleted_at IS NULL")?;
    let chosen = chosen.query_map([], |row| row.get::<_, String>(0))?;
    let chosen: HashSet<_> = collect_readable(chosen)?.0.into_iter().collect();
    if chosen.is_empty() {
        return Ok(vec![]);
    }
    let ids = catalogue::topics().iter().map(|topic| topic.id.as_str());
    Ok(ids.filter(|id| chosen.contains(*id)).collect())
}

fn of_feed(conn: &Connection, feed: Uuid) -> rusqlite::Result<Option<OfFeed>> {
    conn.prepare_cached(
        "SELECT url, topic, topic_at, new_owner_at
         FROM feed JOIN subscription ON feed_id = feed.id
         WHERE feed.id = ?1",
    )?
    .query_row([Id(feed)], OfFeed::from_row)
    .optional()
}

/// The main one first. Also those of a removed feed.
pub(super) fn topics_of(conn: &Connection, feed: Uuid) -> rusqlite::Result<Vec<&'static str>> {
    Ok(of_feed(conn, feed)?.map_or(vec![], |feed| feed.topics))
}

/// What the user chose for a feed, if that still counts.
pub(super) fn topic_by_hand(conn: &Connection, feed: Uuid) -> rusqlite::Result<Option<FeedTopic>> {
    let choice = of_feed(conn, feed)?.map(|feed| feed.choice);
    Ok(choice.filter(|choice| *choice != FeedTopic::Automatic))
}

/// Those of the feed that is shown, or else of the first of the others that is followed and has any.
pub(super) fn topics_of_story(
    conn: &Connection,
    shown: Uuid,
    others: impl Iterator<Item = Uuid>,
) -> rusqlite::Result<Vec<&'static str>> {
    let own = topics_of(conn, shown)?;
    if !own.is_empty() {
        return Ok(own);
    }
    for feed in others.filter(|feed| *feed != shown) {
        let topics = topics_of(conn, feed)?;
        if !topics.is_empty() && is_followed(conn, feed)? {
            return Ok(topics);
        }
    }
    Ok(vec![])
}

impl ToSql for FeedTopic {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let stored = match self {
            FeedTopic::Automatic => None,
            FeedTopic::None => Some("none"),
            FeedTopic::Chosen(topic) => Some(*topic),
        };
        stored.to_sql(to)
    }
}

impl FromSql for FeedTopic {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "none" => Ok(FeedTopic::None),
            id => {
                let topic = catalogue::topic(id).ok_or(FromSqlError::InvalidType)?;
                Ok(FeedTopic::Chosen(&topic.id))
            }
        }
    }
}
