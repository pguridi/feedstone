//! Profiles on Bluesky.

use url::Url;

use super::{FeedSource, ParsedFeed, Resolution, Source, SourceError};
use crate::fetch::Response;

pub struct Bluesky;

impl Source for Bluesky {
    fn id(&self) -> &'static str {
        "bluesky"
    }

    /// The feed of a person, from their profile or one of their posts. Lists and feeds that they
    /// made have none.
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        match parts(link)?[..] {
            ["profile", name] | ["profile", name, "post", _] => {
                let feed = format!("https://bsky.app/profile/{name}/rss");
                Url::parse(&feed).ok().map(Resolution::Feed)
            }
            _ => None,
        }
    }

    fn reads(&self, feed: &Url) -> bool {
        parts(feed).is_some_and(|parts| matches!(parts[..], ["profile", _, "rss"]))
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        FeedSource.parse(&Response {
            body: posts_as_html(&response.body),
            ..response.clone()
        })
    }
}

/// The parts of a path on Bluesky's site.
fn parts(link: &Url) -> Option<Vec<&str>> {
    let parts = link.path_segments()?.filter(|part| !part.is_empty());
    (link.host_str() == Some("bsky.app")).then(|| parts.collect())
}

/// Posts are plain text, but the description of an RSS item is read as HTML: a post about `<b>`
/// would lose it, and all lines would become one. This writes the text of each as HTML.
///
/// It knows only how Bluesky writes its feed. Anything else stays as it is, and is read as HTML.
fn posts_as_html(body: &str) -> String {
    const START: &str = "<description>";
    let mut parts = body.split(START);
    let mut html = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let end = part.find("</description>").unwrap_or(0);
        let (text, rest) = part.split_at(end);
        html.push_str(START);
        html.push_str(
            &text
                .replace("&amp;", "&amp;amp;")
                .replace("&lt;", "&amp;lt;")
                .replace("&#xA;&#xA;", "&lt;p&gt;")
                .replace("&#xA;", "&lt;br&gt;"),
        );
        html.push_str(rest);
    }
    html
}
