//! Makes an XML feed safe for `feed-rs`, and repairs mistakes for which it drops a field or refuses
//! the feed.
//!
//! `feed-rs` has no limits of its own: it reads every item, copies an item's media description and
//! previews into each media group, keeps a whole address for each link, compares every file in an
//! item with all others, and reads nested categories with recursion.

use std::borrow::Cow;
use std::collections::HashMap;
use std::iter;

use super::SourceError;

pub(super) const MAX_ITEMS: usize = 500;
/// Authors read of one item, more than `metadata` keeps. `feed-rs` compares each in a JSON Feed with
/// all others, and a name may be HTML, which takes time to read.
pub(super) const MAX_AUTHORS_READ: usize = 30;
/// Podcasts use two levels. `feed-rs` overflows the stack somewhere below 5,000.
const MAX_CATEGORIES: usize = 16;
/// Bytes that the addresses of a whole feed may take, each with the base it is resolved against.
const MAX_ADDRESSES: usize = 20_000_000;
/// What an address takes besides its text, in bytes.
const ADDRESS_SIZE: usize = 200;
/// Links and texts kept in each item when there is no room for more addresses.
const MIN_NEEDED: usize = 5;
/// Attributes read in a long tag. `quick-xml` compares a repeated one with all before it.
const MAX_ATTRIBUTES: usize = 100;
/// A tag up to this length, in bytes, cannot have enough attributes to matter.
const SHORT_TAG: usize = 2_000;
/// `feed-rs` ignores a longer `xml:base`, in bytes.
const MAX_XML_BASE: usize = 1_024;
/// How far the end of a duration may be, in characters, and how many digits each of its numbers has.
const MAX_DURATION: usize = 100;
const MAX_DIGITS: usize = 9;
const ITUNES: &str = "http://www.itunes.com/dtds/podcast-1.0.dtd";
/// Written before the duration that iTunes gives of an item. `feed-rs` drops all of iTunes, also the
/// cover, without a title or a summary beside it. Nobody reads this title, and it says itself that it is
/// not that of the item.
const KEEPS_DURATION: &str =
    "<i:title xmlns:i=\"http://www.itunes.com/dtds/podcast-1.0.dtd\">-</i:title>";
/// How many `&` are escaped in a whole feed. Each becomes five times as long.
const MAX_REPAIRS: usize = 250_000;
/// Written before a `guid` that is not an address, because `feed-rs` drops the attribute that says
/// so. Not a character that XML allows.
pub(super) const NOT_AN_ADDRESS: char = '\u{1}';

/// How many elements with one name are read in an item, or in the feed outside its items.
fn limit(name: &str) -> Option<usize> {
    match name {
        "group" | "thumbnail" | "text" | "credit" | "duration" => Some(16),
        "category" | "author" | "creator" | "contributor" | "managingEditor" | "webMaster"
        | "owner" => Some(100),
        _ if has_address(name) => Some(100),
        _ => None,
    }
}

/// Whether `feed-rs` keeps an address for each of these.
fn has_address(name: &str) -> bool {
    matches!(
        name,
        "comments"
            | "commentRss"
            | "commentRSS"
            | "enclosure"
            | "content"
            | "link"
            | "person"
            | "transcript"
    )
}

/// An open element.
struct Open<'a> {
    prefix: Option<&'a str>,
    name: &'a str,
    has_tags: bool,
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
///
/// `base` is the length of the feed's address.
pub(super) fn trim_xml(xml: &str, base: usize) -> Result<Trimmed, SourceError> {
    let mut out = Writer {
        // Also for one duration in each item.
        xml: String::with_capacity(xml.len() + MAX_ITEMS * KEEPS_DURATION.len()),
        repairs: 0,
    };
    let mut open: Vec<Open> = Vec::new();
    let mut addresses = 0;
    let mut longest_base = base;
    let mut categories = 0;
    let mut items = 0;
    // How often each limited name was seen since the last item started.
    let mut seen: HashMap<&str, usize> = HashMap::new();
    // Each with its last namespace.
    let mut prefixes: HashMap<&str, &str> = HashMap::new();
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
            out.push_escaped(text, false);
        }
        let error = match is_feed {
            true => SourceError::Malformed,
            false => SourceError::NotAFeed,
        };
        let length = markup_length(markup).ok_or(error)?;
        let (markup, after) = markup.split_at(length);
        rest = after;

        if markup.starts_with("<![") {
            if is_copied {
                out.xml.push_str(markup);
            }
            continue;
        }
        if markup.starts_with("<?") || markup.starts_with("<!") {
            continue;
        }
        if markup.starts_with("</") {
            let closed = open.pop().ok_or(error)?;
            categories -= usize::from(closed.name == "category");
            if is_copied && closed.has_tags {
                out.xml.push_str(markup);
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
        if markup.contains("xml") {
            for attribute in attributes(markup) {
                if let Some(prefix) = attribute.name.strip_prefix("xmlns:") {
                    prefixes.insert(prefix, attribute.value);
                } else if attribute.name == "xml:base" {
                    longest_base = longest_base.max(attribute.value.len().min(MAX_XML_BASE));
                }
            }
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
            let is_full = has_address(name) && addresses > MAX_ADDRESSES;
            // Without a prefix, `content` is the text of an entry.
            let is_needed = name == "link" || (name == "content" && prefix.is_none());
            let is_needed = is_needed && *count <= MIN_NEEDED;
            *count > limit || (is_full && !is_needed)
        } else {
            false
        };
        // `feed-rs` would take `media:title` for `title`. Deeper elements belong to an article.
        let is_undeclared = prefix.is_some_and(|prefix| !prefixes.contains_key(prefix))
            && (1..=item_depth + 1).contains(&open.len());

        let parent = open.last();
        let group = parent.filter(|parent| parent.name == "group" && parent.prefix.is_some());
        // Not inside an article, where `svg:text` is text.
        let field = open.get(item_depth + 1);
        let is_media = prefix.is_some() && field.is_none_or(|field| field.prefix == prefix);
        let part = match name {
            _ if is_too_many || is_undeclared => Part::LeftOut,
            // `feed-rs` would take these for elements of the item, because the group has no tags.
            _ if group.is_some_and(|group| group.prefix != prefix) => Part::LeftOut,
            _ if is_rss && parent.is_some_and(|parent| parent.name == "author") => {
                author_part(name)
            }
            // `feed-rs` copies what the item has into each group.
            "group" if is_media => Part::Unwrapped,
            "group" => Part::LeftOut,
            // Nobody reads these.
            "text" | "credit" if is_media => Part::LeftOut,
            // A web page, whose address `feed-rs` would take for that of the file around it.
            "player" if is_media => Part::LeftOut,
            "duration" if is_media && !is_duration(rest) => Part::LeftOut,
            _ => Part::Kept,
        };
        let is_empty = markup.ends_with("/>");
        if skipping.is_none() {
            match part {
                Part::Kept => {
                    if has_address(name) {
                        addresses += longest_base + ADDRESS_SIZE;
                    }
                    let is_of_item = is_rss && open.len() == item_depth + 1;
                    let is_itunes =
                        prefix.is_some_and(|prefix| prefixes.get(prefix) == Some(&ITUNES));
                    if name == "duration" && is_of_item && is_itunes {
                        out.xml.push_str(KEEPS_DURATION);
                    }
                    out.push_tag(markup, name);
                }
                Part::LeftOut if !is_empty => skipping = Some(open.len()),
                _ => {}
            }
        }
        if !is_empty {
            open.push(Open {
                prefix,
                name,
                has_tags: part == Part::Kept,
            });
            categories += usize::from(name == "category");
            if categories > MAX_CATEGORIES {
                return Err(SourceError::Malformed);
            }
        }
    }
    match is_feed {
        true => Ok(Trimmed {
            xml: out.xml,
            has_items: items > 0,
        }),
        false => Err(SourceError::NotAFeed),
    }
}

/// Whether an element holds the length of an episode as Apple allows it: seconds, `MM:SS` or
/// `HH:MM:SS`. `rest` is what follows its start tag. `feed-rs` would take the first number in any text,
/// also that of "-5", and 59 for more minutes or seconds.
fn is_duration(rest: &str) -> bool {
    // An element that never ends must not be searched to the end of the feed.
    let end = rest.char_indices().nth(MAX_DURATION);
    let Some((text, _)) = rest[..end.map_or(rest.len(), |(end, _)| end)].split_once("</") else {
        return false;
    };
    let text = text.trim();
    let inner = text.strip_prefix("<![CDATA[");
    let inner = inner.and_then(|text| text.strip_suffix("]]>"));
    let text = inner.unwrap_or(text).trim();
    let is_number = |part: &str| {
        (1..=MAX_DIGITS).contains(&part.len()) && part.bytes().all(|c| c.is_ascii_digit())
    };
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let parts: Vec<_> = whole.split(':').collect();
    let is_known = match parts.len() {
        1 | 3 => true,
        // `feed-rs` knows no fraction after `MM:SS`.
        2 => !text.contains('.'),
        _ => false,
    };
    is_known
        && is_number(fraction)
        && parts.iter().all(|part| is_number(part))
        && parts[1..]
            .iter()
            .all(|part| part.len() == 2 && *part < "60")
}

/// The trimmed feed as it is written.
struct Writer {
    xml: String,
    /// How many `&` were escaped.
    repairs: usize,
}

impl Writer {
    /// Copies a start tag, repairing what `feed-rs` does not accept in it.
    fn push_tag(&mut self, tag: &str, name: &str) {
        let tag = &*without_excess(tag);
        let has_type = matches!(
            name,
            "title" | "subtitle" | "summary" | "rights" | "description" | "content"
        );
        let kind = has_type
            .then(|| attributes(tag).find(|attribute| attribute.name == "type"))
            .flatten();
        match kind {
            Some(kind) => {
                self.push_escaped(&tag[..kind.start], true);
                if let Some(value) = text_type(kind.value, name) {
                    self.xml.push_str("type=\"");
                    self.xml.push_str(&value);
                    self.xml.push('"');
                }
                self.push_escaped(&tag[kind.end..], true);
            }
            None => self.push_escaped(tag, true),
        }
        let is_not_address = |attribute: Attribute| {
            attribute.name == "isPermaLink" && attribute.value.trim().eq_ignore_ascii_case("false")
        };
        if name == "guid" && !tag.ends_with("/>") && attributes(tag).any(is_not_address) {
            self.xml.push(NOT_AN_ADDRESS);
        }
    }

    /// Copies text, escaping each `&` that starts no reference and repairing references to
    /// characters that XML does not allow. An attribute may only refer to the five entities that XML
    /// defines. After `MAX_REPAIRS`, an `&` is left out instead.
    fn push_escaped(&mut self, text: &str, is_attribute: bool) {
        let mut rest = text;
        while let Some(start) = rest.find('&') {
            self.xml.push_str(&rest[..start]);
            rest = &rest[start..];
            if let Some((c, length)) = surrogate_pair(rest) {
                self.xml.push(c);
                rest = &rest[length..];
            } else if let Some((code, length)) = character(rest) {
                let is_allowed =
                    |c| matches!(c, '\t' | '\n' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..);
                if char::from_u32(code).is_some_and(is_allowed) {
                    self.xml.push_str(&rest[..length]);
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
                if is_reference {
                    self.xml.push('&');
                } else if self.repairs < MAX_REPAIRS {
                    self.repairs += 1;
                    self.xml.push_str("&amp;");
                }
                rest = after;
            }
        }
        self.xml.push_str(rest);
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

/// A long tag with only its first attributes.
fn without_excess(tag: &str) -> Cow<'_, str> {
    if tag.len() <= SHORT_TAG {
        return tag.into();
    }
    let name_end = tag.find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'));
    let last = attributes(tag).take(MAX_ATTRIBUTES).last();
    let end = last.map_or(name_end.unwrap_or(1), |attribute| attribute.end);
    let close = if tag.ends_with("/>") { "/>" } else { ">" };
    format!("{}{close}", &tag[..end]).into()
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
        let count = |xml: &str, part: &str| trim_xml(xml, 0).unwrap().xml.matches(part).count();
        for (part, limit) in [
            // Never read, or cause copies.
            ("<m:group/>", 0),
            ("<m:text>a</m:text>", 0),
            ("<m:credit>a</m:credit>", 0),
            ("<m:thumbnail url='a'/>", 16),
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
        // Media elements may have no prefix. A group of them would cause copies.
        let xml = "<rss><channel><item><group xmlns='m'><text>a</text></group>\
            <content xmlns='m'><group/>x</content></item></channel></rss>";
        assert_eq!(count(xml, "<group"), 0);
        let many = "<text>a</text>".repeat(200);
        let xml = format!(
            "<rss><channel><item><content xmlns='m'>{many}</content></item></channel></rss>"
        );
        assert_eq!(count(&xml, "<text>"), 16);
        // The same in a group.
        let many = "<m:thumbnail url='a'/>".repeat(10);
        let groups = format!("<m:group>{many}</m:group>").repeat(5);
        let xml = format!("<rss xmlns:m='x'><channel><item>{groups}</item></channel></rss>");
        assert_eq!(count(&xml, "<m:thumbnail url='a'/>"), 16);
        // The tags of an article do not use up the place of its text.
        let entry = "<category term='a'/>".repeat(200) + "<content>x</content>";
        let xml = format!("<feed><entry>{entry}</entry></feed>");
        assert_eq!(count(&xml, "<content>x</content>"), 1);
    }

    /// `feed-rs` resolves each address against a base of up to 1 KB, and keeps the result.
    #[test]
    fn addresses_have_a_limit_for_the_whole_feed() {
        let parts = "<m:content url='a'/>".repeat(90) + &"<link>x</link>".repeat(90);
        let items = format!("<item><title>T</title>{parts}</item>").repeat(MAX_ITEMS);
        let feed = |base: &str| {
            let xml =
                format!("<rss xmlns:m='x' xml:base='{base}'><channel>{items}</channel></rss>");
            trim_xml(&xml, 0).unwrap().xml
        };
        let xml = feed(&"b".repeat(1_000));
        assert_eq!(xml.matches("<title>T</title>").count(), MAX_ITEMS);
        let last = &xml[xml.rfind("<item>").unwrap()..];
        assert!(last.contains("<link>x</link>") && !last.contains("m:content"));
        let addresses = xml.matches("m:content").count() + xml.matches("<link>").count();
        assert!(addresses < 25_000, "{addresses}");
        let own = "<content xmlns='m' url='a'/>".repeat(90);
        let items = format!("<item>{own}</item>").repeat(MAX_ITEMS);
        let long = "b".repeat(1_000);
        let xml = format!("<rss xml:base='{long}'><channel>{items}</channel></rss>");
        let xml = trim_xml(&xml, 0).unwrap().xml;
        assert!(xml.matches("<content").count() < 20_000);
        // With short addresses there is room for all.
        assert_eq!(feed("b").matches("m:content").count(), 90 * MAX_ITEMS);
    }

    #[test]
    fn heavy_repairs_do_not_multiply_the_text() {
        for part in ["&", "&#5", "&a"] {
            let text = part.repeat(3_000_000 / part.len());
            let xml = format!("<rss><channel><title>{text}</title></channel></rss>");
            let trimmed = trim_xml(&xml, 0).unwrap().xml;
            assert!(trimmed.len() < xml.len() + 1_100_000, "{part}");
            assert!(trimmed.contains("&amp;") && trimmed.ends_with("</rss>"));
        }
    }
}
