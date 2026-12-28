//! New papers on arXiv.

use std::collections::HashSet;
use std::time::Duration;

use unicode_normalization::char::compose;
use url::Url;

use super::trim::{MAX_AUTHORS_READ, MAX_ITEMS};
use super::{FeedSource, ParsedFeed, ParsedItem, Resolution, Source, SourceError};
use crate::blocks::{BlockKind, Inline, plain_text};
use crate::extract::metadata::is_on_site;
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
            if let Some(authors) = &mut item.metadata.authors {
                for name in &mut authors.value {
                    *name = with_accents(name);
                }
            }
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
const HOSTS: [&str; 4] = [
    "arxiv.org",
    "www.arxiv.org",
    "rss.arxiv.org",
    "export.arxiv.org",
];

fn is_arxiv(url: &Url) -> bool {
    url.host_str().is_some_and(|host| HOSTS.contains(&host))
}

/// Whether the page with this `page_key` is on one of them.
pub(super) fn has_page(page_key: &str) -> bool {
    HOSTS.iter().any(|host| {
        let site = Url::parse(&format!("https://{host}"));
        site.is_ok_and(|site| is_on_site(page_key, &site))
    })
}

/// Abstracts are plain text, but the description of an RSS item is read as HTML: `$a<b$` would lose
/// its end. This writes each as HTML, leaves out replaced papers before they count for the limit of
/// `FeedSource`, and gives each author an element, because arXiv writes all of
/// them as one name.
///
/// It knows only how arXiv writes its feed. Anything else stays as it is.
fn papers_as_html(body: &str) -> String {
    // The text is decoded twice, as XML and as HTML, so each reference needs one more level. A `&`
    // without one needs none, and writing it longer would let a hostile feed grow five times.
    let html = change_each(
        &without_replaced(body),
        "<description>",
        "</description>",
        |text| {
            text.replace("&amp;", "&amp;amp;")
                .replace("&lt;", "&amp;lt;")
                .replace("&#", "&amp;#")
        },
    );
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

/// A feed without its replaced papers. It knows only RSS, the form that a link leads to: in Atom they
/// count for the limit, and `parse` leaves them out later.
fn without_replaced(body: &str) -> String {
    let is_replaced = |item: &str| {
        let text = item.split_once("<description>");
        text.is_some_and(|(_, text)| matches!(split_heading(text), Some((true, _))))
    };
    let parts = body.split_inclusive("</item>");
    let kept = parts.map(|part| match part.rsplit_once("<item>") {
        Some((before, item)) if is_replaced(item) => before,
        _ => part,
    });
    kept.collect()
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

/// The accents of TeX, each with the mark that Unicode puts behind a letter.
const ACCENTS: [(&str, char); 14] = [
    ("`", '\u{300}'),
    ("'", '\u{301}'),
    ("^", '\u{302}'),
    ("~", '\u{303}'),
    ("=", '\u{304}'),
    ("u", '\u{306}'),
    (".", '\u{307}'),
    ("\"", '\u{308}'),
    ("r", '\u{30a}'),
    ("H", '\u{30b}'),
    ("v", '\u{30c}'),
    ("d", '\u{323}'),
    ("c", '\u{327}'),
    ("k", '\u{328}'),
];
/// Letters that have a name in TeX.
const LETTERS: [(&str, char); 12] = [
    ("aa", 'å'),
    ("AA", 'Å'),
    ("ae", 'æ'),
    ("AE", 'Æ'),
    ("i", 'ı'),
    ("l", 'ł'),
    ("L", 'Ł'),
    ("o", 'ø'),
    ("O", 'Ø'),
    ("oe", 'œ'),
    ("OE", 'Œ'),
    ("ss", 'ß'),
];

/// A name with letters for the accents of TeX, as in `Andr\'e` and `M{\"u}ller`. Whatever is not
/// known stays as it is.
fn with_accents(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let command = &rest[at + 1..];
        let Some((letter, after)) = accented(command) else {
            out.push('\\');
            rest = command;
            continue;
        };
        rest = after;
        if out.ends_with('{')
            && let Some(after) = after.strip_prefix('}')
        {
            out.pop();
            rest = after;
        }
        out.push(letter);
    }
    out + rest
}

/// The letter that a command gives, without its `\`, and what follows.
fn accented(command: &str) -> Option<(char, &str)> {
    let (name, after) = command_name(command)?;
    let find = |table: &[(&str, char)]| Some(table.iter().find(|(known, _)| *known == name)?.1);
    if let Some(letter) = find(&LETTERS) {
        return Some((letter, after.strip_prefix("{}").unwrap_or(after)));
    }
    let mark = find(&ACCENTS)?;
    let (base, after) = match after.strip_prefix('{') {
        Some(inside) => {
            let (base, after) = base(inside)?;
            (base, after.strip_prefix('}')?)
        }
        None => base(after)?,
    };
    Some((compose(base, mark)?, after))
}

/// The name of a command: letters, with one space that ends them, or one sign.
fn command_name(command: &str) -> Option<(&str, &str)> {
    let letters = command.bytes().take_while(u8::is_ascii_alphabetic).count();
    if letters == 0 {
        return command.split_at_checked(command.chars().next()?.len_utf8());
    }
    let (name, after) = command.split_at(letters);
    Some((name, after.strip_prefix(' ').unwrap_or(after)))
}

/// The letter under an accent. An `i` may be written without its dot.
fn base(text: &str) -> Option<(char, &str)> {
    if let Some(command) = text.strip_prefix('\\') {
        let (name, after) = command_name(command)?;
        return (name == "i").then_some(('i', after));
    }
    let letter = text.chars().next()?;
    Some((letter, &text[letter.len_utf8()..]))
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
    let (is_replaced, rest) = split_heading(start)?;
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

/// Whether the first line of a text says that the paper replaces an older version, and what follows
/// the line.
fn split_heading(text: &str) -> Option<(bool, &str)> {
    let (id, rest) = text
        .strip_prefix("arXiv:")?
        .split_once(" Announce Type: ")?;
    let (kind, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let is_id = !id.is_empty() && !id.contains(char::is_whitespace);
    is_id.then(|| (kind.starts_with("replace"), rest.trim_start()))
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
