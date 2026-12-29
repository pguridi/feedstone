//! Profiles on Bluesky.

use url::Url;

use super::{FeedSource, ParsedFeed, Resolution, Source, SourceError, parts};
use crate::fetch::Response;

pub struct Bluesky;

impl Source for Bluesky {
    fn id(&self) -> &'static str {
        "bluesky"
    }

    /// The feed of a person, from their profile or one of their posts. Lists and feeds that they
    /// made have none.
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        match site_parts(link)?[..] {
            ["profile", name] | ["profile", name, "post", _] => {
                let feed = format!("https://bsky.app/profile/{name}/rss");
                Url::parse(&feed).ok().map(Resolution::Feed)
            }
            _ => None,
        }
    }

    fn reads(&self, feed: &Url) -> bool {
        site_parts(feed).is_some_and(|parts| matches!(parts[..], ["profile", _, "rss"]))
    }

    fn is_shared(&self) -> bool {
        true
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        // Not `..response.clone()`, which would copy the old body too.
        let mut feed = FeedSource.parse(&Response {
            final_url: response.final_url.clone(),
            status: response.status,
            content_type: response.content_type.clone(),
            body: posts_as_html(&response.body),
            etag: response.etag.clone(),
            last_modified: response.last_modified.clone(),
            retry_after: response.retry_after,
        })?;
        // A post is whole, also when it ends in "…". The user can still open its page.
        feed.no_pages = true;
        for item in &mut feed.items {
            item.is_excerpt = false;
            item.metadata.description = None;
        }
        Ok(feed)
    }
}

/// The parts of a path on Bluesky's site.
fn site_parts(link: &Url) -> Option<Vec<&str>> {
    (link.host_str() == Some("bsky.app")).then(|| parts(link))
}

/// What stands for a sign of a post, and what it becomes so that HTML shows the same. The first
/// that fits is used.
const ESCAPES: [(&str, &str); 4] = [
    ("&#xA;&#xA;", "&lt;p&gt;"),
    ("&#xA;", "&lt;br&gt;"),
    ("&amp;", "&amp;amp;"),
    ("&lt;", "&amp;lt;"),
];

/// Posts are plain text, but the description of an RSS item is read as HTML: a post about `<b>`
/// would lose it, and all lines would become one. This writes the text of each as HTML.
///
/// It knows only how Bluesky writes its feed. Anything else stays as it is, and is read as HTML.
fn posts_as_html(body: &str) -> String {
    const START: &str = "<description>";
    let mut html = String::with_capacity(body.len());
    let mut parts = body.split(START);
    html.push_str(parts.next().unwrap_or_default());
    for part in parts {
        html.push_str(START);
        let end = part.find("</description>").unwrap_or(0);
        let (mut text, rest) = part.split_at(end);
        while let Some(at) = text.find('&') {
            html.push_str(&text[..at]);
            text = &text[at..];
            let known = ESCAPES.iter().find(|(sign, _)| text.starts_with(sign));
            let (sign, escaped) = known.unwrap_or(&("&", "&"));
            html.push_str(escaped);
            text = &text[sign.len()..];
        }
        html.push_str(text);
        html.push_str(rest);
    }
    html
}
