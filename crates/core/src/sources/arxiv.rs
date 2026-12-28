//! New papers on arXiv.

use std::collections::HashSet;
use std::time::Duration;

use url::Url;

use super::trim::{MAX_AUTHORS_READ, MAX_ITEMS};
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

    /// Every feed there, also at the older addresses: the gap is for all of them.
    fn reads(&self, feed: &Url) -> bool {
        is_arxiv(feed)
    }

    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        // Not `..response.clone()`, which would copy the old body too.
        let mut feed = FeedSource.parse(&Response {
            final_url: response.final_url.clone(),
            status: response.status,
            content_type: response.content_type.clone(),
            body: papers_as_html(&response.body),
            etag: response.etag.clone(),
            last_modified: response.last_modified.clone(),
            retry_after: response.retry_after,
        })?;
        // The abstract is the text, whatever its length. The user can still open the page.
        feed.no_pages = true;
        let mut seen = HashSet::new();
        feed.items.retain_mut(|item| {
            // The feed also has new versions of older papers, which are no news.
            let is_replaced = take_heading(item) == Some(true);
            if let Some(paper) = paper(&item.key) {
                item.key = format!("arxiv:{paper}");
            }
            item.is_excerpt = item.blocks.is_empty();
            item.metadata.description = None;
            !is_replaced && seen.insert(item.key.clone())
        });
        Ok(feed)
    }

    fn gap(&self) -> Duration {
        GAP
    }
}

/// The hosts with papers. Others, such as the blog, are ordinary sites. A feed on a host that is
/// missing here has no gap.
fn is_arxiv(url: &Url) -> bool {
    matches!(
        url.host_str(),
        Some("arxiv.org" | "www.arxiv.org" | "rss.arxiv.org" | "export.arxiv.org")
    )
}

/// Abstracts are plain text, but the description of an RSS item is read as HTML: `$a<b$` would lose
/// its end. This writes each as HTML, and gives each author an element, because arXiv writes all of
/// them as one name.
///
/// It knows only how arXiv writes its feed. Anything else stays as it is.
fn papers_as_html(body: &str) -> String {
    let html = change_each(body, "<description>", "</description>", |text| {
        text.replace("&amp;", "&amp;amp;")
            .replace("&lt;", "&amp;lt;")
    });
    // The separator is long. This limits how much it adds; `FeedSource` reads no more names.
    let mut creators = 0;
    change_each(&html, "<dc:creator>", "</dc:creator>", |names| {
        creators += 1;
        match creators > MAX_ITEMS || names.contains('<') {
            true => names.to_string(),
            false => split_names(names).join("</dc:creator><dc:creator>"),
        }
    })
}

/// Changes what stands between each `start` and the `end` after it.
fn change_each(
    text: &str,
    start: &str,
    end: &str,
    mut change: impl FnMut(&str) -> String,
) -> String {
    let mut changed = String::with_capacity(text.len());
    let mut parts = text.split(start);
    changed.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let (inside, rest) = part.split_at(part.find(end).unwrap_or(0));
        changed.push_str(start);
        changed.push_str(&change(inside));
        changed.push_str(rest);
    }
    changed
}

/// The names in `Ada L (LORIA, UL), Alan T`. Commas in brackets belong to an affiliation.
fn split_names(names: &str) -> Vec<&str> {
    let mut depth = 0;
    let names = names.split(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        c == ',' && depth <= 0
    });
    names
        .map(str::trim)
        .filter(|name| name.contains(char::is_alphanumeric))
        .take(MAX_AUTHORS_READ)
        .collect()
}

/// What stands before the number of a paper in the IDs of its feeds. Those of the API and of authors
/// have its address.
const BEFORE_NUMBER: [&str; 3] = [
    "oai:arXiv.org:",
    "http://arxiv.org/abs/",
    "https://arxiv.org/abs/",
];

/// The number of a paper without its version, from `oai:arXiv.org:2203.01250v1`.
fn paper(key: &str) -> Option<&str> {
    // An entry that comes twice has more behind its ID.
    let mut starts = BEFORE_NUMBER.iter();
    let id = starts.find_map(|start| key.strip_prefix(start))?;
    let id = id.split(' ').next()?;
    let paper = match id.rsplit_once('v') {
        Some((paper, version)) if version.bytes().all(|c| c.is_ascii_digit()) => paper,
        _ => id,
    };
    (!paper.is_empty()).then_some(paper)
}

/// Takes the line `arXiv:2203.01250v1 Announce Type: new` and the word "Abstract:" from the start of an
/// item, and tells whether the paper only replaces an older version.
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
    drop_blank_start(text);
    if let Some(Inline::Text(start)) = text.first_mut()
        && let Some(rest) = start.strip_prefix("Abstract:")
    {
        *start = rest.trim_start().to_string();
        drop_blank_start(text);
    }
    if text.is_empty() {
        item.blocks.remove(0);
    }

    item.metadata.word_count = count_words(&plain_text(&item.blocks));
    Some(is_replaced)
}

fn drop_blank_start(text: &mut Vec<Inline>) {
    let is_blank = |part: &&Inline| match part {
        Inline::Text(text) => text.is_empty(),
        part => **part == Inline::LineBreak,
    };
    let blank = text.iter().take_while(is_blank).count();
    text.drain(..blank);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_authors_add_little_to_a_hostile_feed() {
        let creator = |names| format!("<dc:creator>{}</dc:creator>", "a, ".repeat(names));
        for body in [creator(1_000_000), creator(30).repeat(50_000)] {
            assert!(papers_as_html(&body).len() < body.len() + 500_000);
        }
    }
}
