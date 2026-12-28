//! New papers on arXiv.

use std::collections::HashSet;
use std::time::Duration;

use url::Url;

use super::{FeedSource, ParsedFeed, ParsedItem, Resolution, Source, SourceError};
use crate::blocks::{BlockKind, Inline, plain_text};
use crate::extract::words::count_words;
use crate::fetch::Response;

/// arXiv asks for no more than one request in this time, and one connection.
const GAP: Duration = Duration::from_secs(3);

pub struct Arxiv;

impl Source for Arxiv {
    fn id(&self) -> &'static str {
        "arxiv"
    }

    /// The list of a category, such as `/list/cs.CL/recent`.
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        if !is_arxiv(link) {
            return None;
        }
        let mut path = link.path_segments()?;
        if path.next()? != "list" {
            return None;
        }
        let category = path.next()?;
        let is_name = category.starts_with(|c: char| c.is_ascii_alphabetic())
            && category
                .chars()
                .all(|c| c.is_ascii_alphabetic() || matches!(c, '.' | '-'));
        if !is_name {
            return None;
        }
        let feed = Url::parse(&format!("https://rss.arxiv.org/rss/{category}")).ok()?;
        Some(Resolution::Feed(feed))
    }

    /// Every feed there, also at the older addresses: the gap is for the whole site.
    fn reads(&self, feed: &Url) -> bool {
        is_arxiv(feed)
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        let mut feed = FeedSource.parse(response)?;
        let mut seen = HashSet::new();
        feed.items.retain_mut(|item| {
            // The feed also has new versions of older papers, which are no news.
            let is_replaced = take_heading(item) == Some(true);
            if let Some(paper) = paper(&item.key) {
                item.key = format!("arxiv:{paper}");
            }
            !is_replaced && seen.insert(item.key.clone())
        });
        Ok(feed)
    }

    fn gap(&self) -> Duration {
        GAP
    }
}

fn is_arxiv(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    host == "arxiv.org" || host.ends_with(".arxiv.org")
}

/// The number of a paper without its version, from `oai:arXiv.org:2203.01250v1`.
fn paper(key: &str) -> Option<&str> {
    // An entry that comes twice has more behind its ID.
    let id = key.strip_prefix("oai:arXiv.org:")?.split(' ').next()?;
    let paper = match id.rsplit_once('v') {
        Some((paper, version)) if version.bytes().all(|c| c.is_ascii_digit()) => paper,
        _ => id,
    };
    (!paper.is_empty()).then_some(paper)
}

/// Takes the line `arXiv:2203.01250v1 Announce Type: new` from the start of an item, and tells
/// whether the paper only replaces an older version.
fn take_heading(item: &mut ParsedItem) -> Option<bool> {
    let first = item.blocks.first_mut()?;
    let BlockKind::Paragraph { text } = &mut first.kind else {
        return None;
    };
    let Some(Inline::Text(start)) = text.first_mut() else {
        return None;
    };
    let (kind, rest) = split_heading(start)?;
    let is_replaced = kind.starts_with("replace");
    *start = rest.to_string();
    if start.is_empty() {
        text.remove(0);
        let breaks = text.iter().take_while(|part| **part == Inline::LineBreak);
        text.drain(..breaks.count());
    }
    if text.is_empty() {
        item.blocks.remove(0);
    }

    let metadata = &mut item.metadata;
    metadata.word_count = count_words(&plain_text(&item.blocks));
    metadata.description = metadata.description.take().and_then(|mut description| {
        if let Some((_, rest)) = split_heading(&description.value) {
            description.value = rest.to_string();
        }
        (!description.value.is_empty()).then_some(description)
    });
    Some(is_replaced)
}

/// The type in the first line of a text, and what follows the line.
fn split_heading(text: &str) -> Option<(&str, &str)> {
    let (id, rest) = text
        .strip_prefix("arXiv:")?
        .split_once(" Announce Type: ")?;
    let (kind, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let is_id = !id.is_empty() && !id.contains(char::is_whitespace);
    is_id.then(|| (kind, rest.trim_start()))
}
