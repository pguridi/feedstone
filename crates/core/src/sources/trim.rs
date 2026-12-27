//! Makes an XML feed safe for `feed-rs`, and repairs mistakes for which it drops a field or refuses
//! the feed.
//!
//! `feed-rs` has no limits of its own: it reads every item, copies an item's media text and previews
//! into each media group, keeps a whole address for each link, compares every file in an item with
//! all others, and reads nested categories with recursion.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::iter;

use super::SourceError;

pub(super) const MAX_ITEMS: usize = 500;
/// Authors read of one item, more than `metadata` keeps. `feed-rs` compares each in a JSON Feed with all
/// others, and a name may be HTML, which takes time to read.
pub(super) const MAX_AUTHORS_READ: usize = 30;
/// Podcasts use two levels. `feed-rs` overflows the stack somewhere below 5,000.
const MAX_CATEGORIES: usize = 16;
/// Written before a `guid` that is not an address, because `feed-rs` drops the attribute that says
/// so. Not a character that XML allows.
pub(super) const NOT_AN_ADDRESS: char = '\u{1}';

/// How many elements with one name are read in an item, or in the feed outside its items.
fn limit(name: &str) -> Option<usize> {
    match name {
        // These are copied, or cause copies.
        "group" | "thumbnail" | "text" | "credit" => Some(16),
        "enclosure" | "content" | "link" | "category" | "author" | "creator" | "contributor"
        | "managingEditor" | "webMaster" | "owner" | "person" | "transcript" => Some(100),
        _ => None,
    }
}

/// What an element does with its tags and content.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Kept,
    /// Only its content is kept.
    Unwrapped,
    LeftOut,
}

/// What some RSS feeds write inside an author, as Atom does. `feed-rs` would take all of it, tags
/// included, for the name.
fn author_part(name: &str) -> Part {
    match name {
        "email" | "uri" | "url" | "title" | "department" | "company" => Part::LeftOut,
        _ => Part::Unwrapped,
    }
}

pub(super) struct Trimmed {
    pub xml: String,
    pub has_items: bool,
}

/// The feed without parts above their limits, elements with an undeclared prefix, comments,
/// document type and processing instructions.
///
/// Leaving those out also means that `feed-rs` cannot read them differently from this function, and
/// that it sees no entities and no declared encoding. The text is UTF-8 whatever it declares.
pub(super) fn trim_xml(xml: &str) -> Result<Trimmed, SourceError> {
    let mut out = String::with_capacity(xml.len());
    // The name of each open element, and whether its tags are kept.
    let mut open: Vec<(&str, bool)> = Vec::new();
    let mut categories = 0;
    let mut items = 0;
    // How often each limited name was seen since the last item started.
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut prefixes: HashSet<&str> = HashSet::new();
    // How many elements are open where an item starts.
    let mut item_depth = 1;
    // How many elements were open when the part being left out started.
    let mut skipping: Option<usize> = None;
    let mut is_feed = false;
    let mut is_rss = false;

    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        let (text, markup) = rest.split_at(start);
        let is_copied = is_feed && skipping.is_none();
        if is_copied {
            push_escaped(&mut out, text, false);
        }
        let error = match is_feed {
            true => SourceError::Malformed,
            false => SourceError::NotAFeed,
        };
        let length = markup_length(markup).ok_or(error)?;
        let (markup, after) = markup.split_at(length);
        rest = after;

        let is_cdata = markup.starts_with("<![");
        if markup.starts_with("<?") || (markup.starts_with("<!") && !is_cdata) {
            continue;
        }
        if is_cdata {
            if is_copied {
                out.push_str(markup);
            }
            continue;
        }
        if markup.starts_with("</") {
            let (name, has_tags) = open.pop().ok_or(error)?;
            categories -= usize::from(name == "category");
            if is_copied && has_tags {
                out.push_str(markup);
            }
            if skipping == Some(open.len()) {
                skipping = None;
            }
            continue;
        }

        let (prefix, name) = tag_name(markup);
        if !is_feed {
            if !matches!(name, "rss" | "feed" | "RDF") {
                return Err(SourceError::NotAFeed);
            }
            is_feed = true;
            is_rss = name != "feed";
            item_depth = if name == "rss" { 2 } else { 1 };
        }
        if markup.contains("xmlns:") {
            let names = attributes(markup).map(|attribute| attribute.name);
            prefixes.extend(names.filter_map(|name| name.strip_prefix("xmlns:")));
        }
        let is_too_many = if matches!(name, "item" | "entry") && open.len() == item_depth {
            items += 1;
            if items <= MAX_ITEMS {
                seen.clear();
            }
            items > MAX_ITEMS
        } else if let Some(limit) = limit(name) {
            let count = seen.entry(name).or_default();
            *count += 1;
            *count > limit
        } else {
            false
        };
        // `feed-rs` would take `media:title` for `title`. Deeper elements belong to an article.
        let is_undeclared = prefix.is_some_and(|prefix| !prefixes.contains(prefix))
            && (1..=item_depth + 1).contains(&open.len());

        let part = match open.last() {
            _ if is_too_many || is_undeclared => Part::LeftOut,
            Some(("author", _)) if is_rss => author_part(name),
            _ => Part::Kept,
        };
        let is_empty = markup.ends_with("/>");
        if skipping.is_none() {
            match part {
                Part::Kept => push_tag(&mut out, markup, name),
                Part::LeftOut if !is_empty => skipping = Some(open.len()),
                _ => {}
            }
        }
        if !is_empty {
            open.push((name, part == Part::Kept));
            categories += usize::from(name == "category");
            if categories > MAX_CATEGORIES {
                return Err(SourceError::Malformed);
            }
        }
    }
    match is_feed {
        true => Ok(Trimmed {
            xml: out,
            has_items: items > 0,
        }),
        false => Err(SourceError::NotAFeed),
    }
}

/// Copies a start tag, repairing what `feed-rs` does not accept in it.
fn push_tag(out: &mut String, tag: &str, name: &str) {
    let has_type = matches!(
        name,
        "title" | "subtitle" | "summary" | "rights" | "description" | "content"
    );
    let kind = has_type
        .then(|| attributes(tag).find(|attribute| attribute.name == "type"))
        .flatten();
    match kind {
        Some(kind) => {
            push_escaped(out, &tag[..kind.start], true);
            if let Some(value) = text_type(kind.value, name) {
                out.push_str("type=\"");
                out.push_str(&value);
                out.push('"');
            }
            push_escaped(out, &tag[kind.end..], true);
        }
        None => push_escaped(out, tag, true),
    }
    let is_not_address = |attribute: Attribute| {
        attribute.name == "isPermaLink" && attribute.value.trim().eq_ignore_ascii_case("false")
    };
    if name == "guid" && !tag.ends_with("/>") && attributes(tag).any(is_not_address) {
        out.push(NOT_AN_ADDRESS);
    }
}

/// The `type` of a text as `feed-rs` knows it, or `None` for the usual one, which is plain text.
fn text_type(written: &str, name: &str) -> Option<String> {
    let kind = written.split(';').next()?.trim().to_ascii_lowercase();
    let is_token = |part: &str| {
        let allowed = |c: u8| c.is_ascii_alphanumeric() || b"+-._".contains(&c);
        !part.is_empty() && part.bytes().all(allowed)
    };
    match kind.as_str() {
        "html" | "text/html" => Some("html".into()),
        // Only Media RSS has a type here, and it knows no XHTML.
        "xhtml" | "application/xhtml+xml" if name == "description" => Some("html".into()),
        "xhtml" | "application/xhtml+xml" => Some("xhtml".into()),
        "text/plain" => None,
        // The content of an entry may be any kind of data.
        _ if name == "content" => {
            let (main, sub) = kind.split_once('/')?;
            (is_token(main) && is_token(sub)).then_some(kind)
        }
        _ => None,
    }
}

/// Copies text, escaping each `&` that starts no reference and repairing references to characters
/// that XML does not allow. An attribute may only refer to the five entities that XML defines.
fn push_escaped(out: &mut String, text: &str, is_attribute: bool) {
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        if let Some((c, length)) = surrogate_pair(rest) {
            out.push(c);
            rest = &rest[length..];
        } else if let Some((code, length)) = character(rest) {
            let is_allowed = |c| matches!(c, '\t' | '\n' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..);
            if char::from_u32(code).is_some_and(is_allowed) {
                out.push_str(&rest[..length]);
            }
            rest = &rest[length..];
        } else {
            let after = &rest[1..];
            let length = after.bytes().take_while(u8::is_ascii_alphanumeric).count();
            let name = &after[..length];
            let is_known = match is_attribute {
                true => matches!(name, "amp" | "lt" | "gt" | "quot" | "apos"),
                false => name.starts_with(|c: char| c.is_ascii_alphabetic()),
            };
            let is_reference = is_known && after[length..].starts_with(';');
            out.push_str(if is_reference { "&" } else { "&amp;" });
            rest = after;
        }
    }
    out.push_str(rest);
}

/// Replaces characters written as two references, as in `&#55357;&#56832;`, which is how some old
/// software writes emoji.
pub(super) fn join_surrogates(html: &str) -> Cow<'_, str> {
    if !html.contains("&#") {
        return html.into();
    }
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("&#") {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        match surrogate_pair(rest) {
            Some((c, length)) => {
                out.push(c);
                rest = &rest[length..];
            }
            None => {
                out.push_str("&#");
                rest = &rest[2..];
            }
        }
    }
    out.push_str(rest);
    out.into()
}

fn surrogate_pair(text: &str) -> Option<(char, usize)> {
    let (high, first) = character(text)?;
    let (low, second) = character(&text[first..])?;
    let units = [u16::try_from(high).ok()?, u16::try_from(low).ok()?];
    match char::decode_utf16(units).next()? {
        Ok(c) if u32::from(c) > 0xffff => Some((c, first + second)),
        _ => None,
    }
}

/// The number and length of the character reference at the start of a text.
fn character(text: &str) -> Option<(u32, usize)> {
    let number = text.strip_prefix("&#")?;
    let (digits, radix) = match number.strip_prefix('x') {
        Some(digits) => (digits, 16),
        None => (number, 10),
    };
    let length = digits
        .find(|c: char| !c.is_digit(radix))
        .filter(|length| *length > 0 && digits[*length..].starts_with(';'))?;
    // Too large a number is no character.
    let code = u32::from_str_radix(&digits[..length], radix).unwrap_or(u32::MAX);
    Some((code, text.len() - digits.len() + length + 1))
}

/// The length of the tag, comment or other markup at the start of a text, as `quick-xml` reads it.
fn markup_length(markup: &str) -> Option<usize> {
    if markup.starts_with("<!--") {
        length_until(markup, 4, "-->")
    } else if markup.starts_with("<![CDATA[") {
        length_until(markup, 9, "]]>")
    } else if markup.starts_with("<?") {
        length_until(markup, 2, "?>")
    } else if markup.starts_with("</") {
        length_until(markup, 2, ">")
    } else {
        // Only a document type has markup inside it.
        bracket_length(markup, markup.starts_with("<!"))
    }
}

fn length_until(markup: &str, from: usize, end: &str) -> Option<usize> {
    let found = markup.get(from..)?.find(end)?;
    Some(from + found + end.len())
}

/// The length up to the `>` that closes the first `<`, leaving out quoted text. With `nests`, also
/// leaves out comments and processing instructions, where a quote means nothing.
fn bracket_length(markup: &str, nests: bool) -> Option<usize> {
    let mut depth = 0;
    let mut quote = None;
    let mut resume = 0;
    for (n, c) in markup.bytes().enumerate() {
        if n < resume {
            continue;
        }
        match (quote, c) {
            (None, b'<') if nests => {
                let inner = &markup[n..];
                if inner.starts_with("<!--") || inner.starts_with("<?") {
                    resume = n + markup_length(inner)?;
                } else {
                    depth += 1;
                }
            }
            (None, b'<') if depth == 0 => depth += 1,
            (None, b'>') => depth -= 1,
            (None, b'"' | b'\'') => quote = Some(c),
            (Some(open), c) if open == c => quote = None,
            _ => {}
        }
        if depth == 0 {
            return Some(n + 1);
        }
    }
    None
}

/// The prefix and the rest of a start tag's name.
fn tag_name(tag: &str) -> (Option<&str>, &str) {
    let name = tag[1..]
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
        .next()
        .unwrap_or_default();
    match name.split_once(':') {
        // `feed-rs` uses what follows the last colon.
        Some((prefix, name)) => (Some(prefix), name.rsplit(':').next().unwrap_or_default()),
        None => (None, name),
    }
}

struct Attribute<'a> {
    name: &'a str,
    value: &'a str,
    /// Where it is in the tag.
    start: usize,
    end: usize,
}

/// The attributes of a start tag, up to the first without a quoted value.
fn attributes(tag: &str) -> impl Iterator<Item = Attribute<'_>> {
    let space = |c: char| c.is_ascii_whitespace();
    let mut position = tag.find(space).unwrap_or(tag.len());
    iter::from_fn(move || {
        let rest = tag[position..].trim_start_matches(space);
        let start = tag.len() - rest.len();
        let (name, rest) = rest.split_once('=')?;
        let rest = rest.trim_start_matches(space);
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let value = rest[1..].split(quote).next()?;
        position = tag.len() - rest.len() + value.len() + 2;
        Some(Attribute {
            name: name.trim_end_matches(space),
            value,
            start,
            end: position,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `feed-rs` copies some of these into every group, and keeps a whole address for each link:
    /// 10 MB of thumbnails became 2.2 GB.
    #[test]
    fn repeated_parts_are_limited() {
        let count = |xml: &str, part: &str| trim_xml(xml).unwrap().xml.matches(part).count();
        for (part, limit) in [
            ("<m:group/>", 16),
            ("<m:thumbnail url='a'/>", 16),
            ("<m:text>a</m:text>", 16),
            ("<m:credit>a</m:credit>", 16),
            ("<link>x</link>", 100),
            ("<enclosure url='a'/>", 100),
            ("<category>a</category>", 100),
            ("<author>a</author>", 100),
        ] {
            let many = part.repeat(200);
            let rss = |inside: &str| format!("<rss xmlns:m='x'><channel>{inside}</channel></rss>");
            let items = format!("<item>{many}</item>").repeat(2);
            assert_eq!(count(&rss(&items), part), 2 * limit, "{part}");
            assert_eq!(count(&rss(&many), part), limit, "{part}");
            // Items that are left out do not start a new count.
            let item = "<item/>".repeat(MAX_ITEMS);
            let after = format!("<item/>{many}").repeat(3);
            assert_eq!(count(&rss(&(item + &after)), part), limit, "{part}");
        }
        // The tags of an article do not use up the place of its text.
        let entry = "<category term='a'/>".repeat(200) + "<content>x</content>";
        let xml = format!("<feed><entry>{entry}</entry></feed>");
        assert_eq!(count(&xml, "<content>x</content>"), 1);
    }
}
