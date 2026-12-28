//! Knows a page that says it is only for subscribers and ends before its article does. Only
//! says so: what the page hides in its HTML stays hidden.
//!
//! Many sites say that every article is for subscribers and still send some of them whole. So what
//! a page says is not enough, and neither is a short text or a number of words: sites count those
//! in their own ways. A miss is better than a false alarm.

use std::collections::HashSet;
use std::sync::LazyLock;

use dom_smoothie::dom_query::NodeRef;
use serde_json::Value;
use url::Url;

use super::Document;
use super::around::MAX_CLASS;
use super::choose::{count, hides, is_shown, letters};
use super::convert::{convert, is_dropped, walk};
use super::metadata::{LinkedData, Page, json_ld, start_of, values};
use crate::blocks::plain_text;

/// A hidden part with fewer letters may be only the box that asks to subscribe.
const MIN_HIDDEN: usize = 300;
/// The same when the text ends in a whole sentence, so that it may be a complete note. Boxes of
/// offers are shorter. In Chinese, Japanese and Korean this many signs are an even longer text.
const MIN_HIDDEN_AFTER_SENTENCE: usize = 2_000;
/// A longer text that ends in "…" may be complete.
const MAX_TEASER: usize = 1_500;
/// How many lines after the end of the text a notice can stand.
const MAX_AFTER: usize = 3;
/// Of the parts of a page that are only for subscribers, and of the elements that each one names.
const MAX_PARTS: usize = 5;
const MAX_ELEMENTS: usize = 20;

/// Whole sentences that say why the text ends. Shorter ones, such as "Only for subscribers", also
/// stand next to buttons and links.
const NOTICES: [&str; 26] = [
    "this post is for paid subscribers",
    "this post is for paying subscribers only",
    "this post is for subscribers only",
    "this article is for subscribers only",
    "this content is for subscribers only",
    "this story is for subscribers only",
    "subscribe to continue reading",
    "subscribe to keep reading",
    "subscribe to read the full article",
    "to continue reading, subscribe *",
    "este artículo es solo para suscriptores",
    "este artículo es exclusivo para suscriptores",
    "este contenido es exclusivo para suscriptores",
    "este contenido es solo para suscriptores",
    "contenido exclusivo para suscriptores",
    "suscríbete para seguir leyendo",
    "suscríbete para continuar leyendo",
    "para seguir leyendo, suscríbete*",
    "para continuar leyendo, suscríbete*",
    "este conteúdo é exclusivo para assinantes",
    "este artigo é exclusivo para assinantes",
    "conteúdo exclusivo para assinantes",
    "assine para continuar lendo",
    "assine para continuar a ler",
    "para continuar lendo, assine*",
    "para continuar a ler, assine*",
];

/// Whether the page says that it is only for subscribers and does not show all of its article.
/// `text` is what was found.
pub(super) fn is_cut(page: &Document, url: &Url, text: &str) -> bool {
    ends_at_notice(page, url, text) || hides_locked_part(page, url, text)
}

/// Whether a line breaks off.
fn stops(line: &str) -> bool {
    let line = line.trim_end();
    line.ends_with('…') || line.ends_with("...")
}

/// Whether a short text breaks off, and right after that stands a known notice. A notice elsewhere,
/// or in the words of somebody else, is no sign.
fn ends_at_notice(page: &Document, url: &Url, text: &str) -> bool {
    // The notice may have been taken for the last lines.
    let mut lines = text.lines().rev().take(MAX_AFTER + 1);
    let Some(end) = lines.find(|line| stops(line)) else {
        return false;
    };
    if count(text) > MAX_TEASER {
        return false;
    }
    let is_quote = |id| {
        page.tree
            .get(&id)
            .is_some_and(|node| node.has_name("blockquote"))
    };
    let shown = convert(page, url, &|id| is_shown(page, id) && !is_quote(id));
    let shown = plain_text(&shown);
    let after = shown.lines().skip_while(|line| *line != end).skip(1);
    after.take(MAX_AFTER).any(is_notice)
}

/// Whether the page names a part that is not free, and hides more in it than it shows. It may be a
/// box of offers, so it has to be long if the text does not break off.
fn hides_locked_part(page: &Document, url: &Url, text: &str) -> bool {
    let end = text.lines().rev().find(|line| !is_notice(line));
    // With nothing to read, it is no complete note.
    let least = if end.is_none_or(stops) {
        MIN_HIDDEN
    } else {
        MIN_HIDDEN_AFTER_SENTENCE
    };
    let roots = json_ld(page);
    let data = LinkedData::new(&roots);
    let article = data.article(url, Page::new(page).canonical(url).as_ref());
    if is_free(article) == Some(true) {
        return false;
    }
    let parts = values(article, "hasPart").iter();
    let locked = parts.filter(|part| is_free(part) == Some(false));
    let names = locked.filter_map(|part| part.get("cssSelector")?.as_str());
    let names: HashSet<_> = names.take(MAX_PARTS).collect();
    let found = count(text).max(least);
    names.iter().any(|name| hidden_letters(page, name) > found)
}

/// What a page says about access. Some write the value as text or as an address.
fn is_free(node: &Value) -> Option<bool> {
    let value = node.get("isAccessibleForFree")?;
    value.as_bool().or_else(|| {
        let value = value.as_str()?.rsplit('/').next()?.trim();
        let is = |wanted: &str| value.eq_ignore_ascii_case(wanted);
        (is("true") || is("false")).then(|| is("true"))
    })
}

fn is_notice(line: &str) -> bool {
    // Read once, because a page can have millions of lines.
    static KNOWN: LazyLock<Vec<(String, Option<String>)>> = LazyLock::new(|| {
        let notices = NOTICES.iter().map(|notice| match notice.split_once('*') {
            Some((start, end)) => (letters(start), Some(letters(end))),
            None => (letters(notice), None),
        });
        notices.collect()
    });
    // In quotation marks it is no notice.
    if !line.trim_start().starts_with(char::is_alphabetic) {
        return false;
    }
    let line = letters(line);
    !line.is_empty()
        && KNOWN.iter().any(|(start, end)| match end {
            Some(end) => line
                .strip_prefix(start)
                .is_some_and(|rest| rest.ends_with(end)),
            None => line == *start,
        })
}

/// Letters that the page has in the elements with this class or ID, but hides. Only reads names as
/// simple as `.paywall`, because a page may write a selector that takes forever.
fn hidden_letters(page: &Document, selector: &str) -> usize {
    let (attribute, name) = match selector.trim().split_at_checked(1) {
        Some((".", name)) => ("class", name),
        Some(("#", name)) => ("id", name),
        _ => return 0,
    };
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if name.is_empty() || !name.chars().all(is_plain) {
        return 0;
    }
    let root = page.root();
    let has_name = |value: &str| {
        let value = start_of(value, MAX_CLASS);
        value.split_ascii_whitespace().any(|word| word == name)
    };
    let mut known = HashSet::new();
    let mut most = 0;
    let named = |node: &NodeRef| node.attr(attribute).is_some_and(|value| has_name(&value));
    for node in root.descendants_it().filter(named).take(MAX_ELEMENTS) {
        known.insert(node.id);
        // One inside another has no more letters than that.
        if node
            .ancestors_it(None)
            .any(|parent| known.contains(&parent.id))
        {
            continue;
        }
        if hides(&node) || node.ancestors_it(None).any(|parent| hides(&parent)) {
            most = most.max(article_letters(node));
        }
    }
    most
}

/// The letters in an element, counted like those of the text that is shown.
fn article_letters(node: NodeRef) -> usize {
    let mut letters = 0;
    let enter = |letters: &mut usize, node: NodeRef, _| {
        if node.is_text() {
            *letters += count(&node.text());
        }
        let skips = |name: &str| is_dropped(name) || name == "noscript";
        let inside = !node.node_name().is_some_and(|name| skips(&name));
        inside.then_some(())
    };
    walk(node, &mut letters, enter, |_, ()| ());
    letters
}
