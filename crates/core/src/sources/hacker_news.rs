//! The front page of Hacker News.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::value::RawValue;
use url::Url;

use super::{FeedSource, ParsedFeed, ParsedItem, Resolution, Source, SourceError};
use crate::blocks::plain_text;
use crate::fetch::{Request, Response};

const HOST: &str = "news.ycombinator.com";
const FEED: &str = "https://news.ycombinator.com/rss";
/// How many stories the points are looked up for. The feed has 30.
const MAX_STORIES: usize = 100;
/// The answer about 30 stories has 2 KB.
const MAX_ANSWER: usize = 100_000;

pub struct HackerNews;

impl Source for HackerNews {
    fn id(&self) -> &'static str {
        "hacker_news"
    }

    fn resolve(&self, link: &Url) -> Option<Resolution> {
        if self.reads(link) {
            return Some(Resolution::Feed(link.clone()));
        }
        if !is_here(link) || !matches!(link.path(), "/" | "/news") {
            return None;
        }
        Url::parse(FEED).ok().map(Resolution::Feed)
    }

    fn reads(&self, feed: &Url) -> bool {
        is_here(feed) && matches!(feed.path(), "/rss" | "/showrss")
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        let mut feed = FeedSource.parse(response)?;
        let mut seen = HashSet::new();
        feed.items.retain_mut(|item| {
            // For a question to the readers, the link is its own discussion.
            let talk = item.discussion.as_ref().or(item.link.as_ref());
            if let Some(id) = talk.and_then(story_id) {
                item.key = id.to_string();
                item.discussion = Url::parse(&format!("https://{HOST}/item?id={id}")).ok();
            }
            drop_comments_link(item);
            seen.insert(item.key.clone())
        });
        Ok(feed)
    }

    /// Asks the public search for the points of all stories at once.
    fn more(&self, feed: &ParsedFeed) -> Vec<Request> {
        let stories = asked_about(&feed.items).map(|(id, _)| format!("story_{id}"));
        let stories: Vec<_> = stories.collect();
        if stories.is_empty() {
            return vec![];
        }
        // Without `attributesToHighlight`, each answer repeats the title and the text of its story.
        let url = format!(
            "https://hn.algolia.com/api/v1/search?tags=story,({})&hitsPerPage={MAX_STORIES}\
             &attributesToRetrieve=points&attributesToHighlight=none",
            stories.join(",")
        );
        let request = |url| Request {
            url,
            max_bytes: MAX_ANSWER,
            etag: None,
            last_modified: None,
            read: None,
        };
        Url::parse(&url).ok().map(request).into_iter().collect()
    }

    fn parse_more(&self, feed: &mut ParsedFeed, answers: &[Response]) {
        let mut asked: HashMap<u64, usize> = asked_about(&feed.items).collect();
        let answers = answers.iter().filter(|answer| answer.status == 200);
        for answer in answers.filter_map(|answer| serde_json::from_str::<Answer>(&answer.body).ok())
        {
            for hit in answer.hits {
                // Removed, so that the first answer about a story counts.
                if let Ok(story) = serde_json::from_str::<Story>(hit.get())
                    && let Ok(id) = story.id.parse()
                    && let Some(n) = asked.remove(&id)
                {
                    feed.items[n].points = Some(story.points);
                }
            }
        }
    }
}

/// Each story is read by itself, so that a damaged one does not hide the others.
#[derive(Deserialize)]
struct Answer<'a> {
    #[serde(borrow)]
    hits: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
struct Story {
    #[serde(rename = "objectID")]
    id: String,
    points: u32,
}

fn is_here(url: &Url) -> bool {
    url.host_str() == Some(HOST) && url.port().is_none()
}

/// The number in the address of a discussion, `/item?id=1`.
fn story_id(link: &Url) -> Option<u64> {
    if !is_here(link) || link.path() != "/item" {
        return None;
    }
    let (_, id) = link.query_pairs().find(|(name, _)| name == "id")?;
    id.parse().ok()
}

/// The stories whose points are looked up: their numbers, and where they are in the list.
fn asked_about(items: &[ParsedItem]) -> impl Iterator<Item = (u64, usize)> {
    let ids = items.iter().enumerate().filter_map(|(n, item)| {
        let id = story_id(item.discussion.as_ref()?)?;
        Some((id, n))
    });
    ids.take(MAX_STORIES)
}

/// The text of each story is only a link with the word "Comments".
fn drop_comments_link(item: &mut ParsedItem) {
    if plain_text(&item.blocks) == "Comments" {
        item.blocks.clear();
        item.is_excerpt = true;
        item.metadata.description = None;
        item.metadata.word_count = 0;
    }
}
