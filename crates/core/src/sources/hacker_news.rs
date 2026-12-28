//! The front page of Hacker News.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use url::Url;

use super::{FeedSource, MAX_MORE, ParsedFeed, ParsedItem, Resolution, Source, SourceError};
use crate::blocks::plain_text;
use crate::fetch::{Request, Response};

const HOST: &str = "news.ycombinator.com";
const FEED: &str = "https://news.ycombinator.com/rss";
/// The answer about a story also has the numbers of its comments.
const MAX_STORY: usize = 100_000;

pub struct HackerNews;

impl Source for HackerNews {
    fn id(&self) -> &'static str {
        "hacker_news"
    }

    fn resolve(&self, link: &Url) -> Option<Resolution> {
        if self.reads(link) {
            return Some(Resolution::Feed(link.clone()));
        }
        let is_front = is_here(link) && matches!(link.path(), "/" | "/news");
        let feed = is_front.then(|| Url::parse(FEED).ok())?;
        feed.map(Resolution::Feed)
    }

    fn reads(&self, feed: &Url) -> bool {
        is_here(feed) && feed.path() == "/rss"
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

    fn more(&self, feed: &ParsedFeed) -> Vec<Request> {
        let story = |(id, _)| {
            let url = format!("https://hacker-news.firebaseio.com/v0/item/{id}.json");
            Some(Request {
                url: Url::parse(&url).ok()?,
                max_bytes: MAX_STORY,
                etag: None,
                last_modified: None,
            })
        };
        asked_about(&feed.items).filter_map(story).collect()
    }

    fn parse_more(&self, feed: &mut ParsedFeed, answers: &[Response]) {
        let known: HashMap<u64, usize> = asked_about(&feed.items).collect();
        for answer in answers.iter().filter(|answer| answer.status == 200) {
            if let Ok(story) = serde_json::from_str::<Story>(&answer.body)
                && let Some(&n) = known.get(&story.id)
            {
                feed.items[n].points = Some(story.score);
            }
        }
    }
}

#[derive(Deserialize)]
struct Story {
    id: u64,
    score: u32,
}

fn is_here(url: &Url) -> bool {
    url.host_str() == Some(HOST) && url.port().is_none()
}

/// The number in the address of a discussion, `/item?id=1`.
fn story_id(link: &Url) -> Option<u64> {
    let mut values = link
        .query_pairs()
        .filter(|_| is_here(link) && link.path() == "/item");
    let (_, id) = values.find(|(name, _)| name == "id")?;
    id.parse().ok()
}

/// The stories whose points are looked up: their numbers, and where they are in the list.
fn asked_about(items: &[ParsedItem]) -> impl Iterator<Item = (u64, usize)> {
    let ids = items.iter().enumerate().filter_map(|(n, item)| {
        let id = story_id(item.discussion.as_ref()?)?;
        Some((id, n))
    });
    ids.take(MAX_MORE)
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
