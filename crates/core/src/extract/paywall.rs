//! Knows a page that says it is only for subscribers and holds just the start of its article. Only
//! says so: what the page hides stays hidden.
//!
//! Many sites say that every article is for subscribers and still send some of them whole. So what
//! a page says is not enough: something also has to be missing. A miss is better than a false alarm.

use serde_json::Value;
use url::Url;

use super::choose::{hides, letters, matches};
use super::convert::convert;
use super::metadata::{LinkedData, Page, count_words, json_ld, values};
use super::{Document, NodeId};
use crate::blocks::plain_text;

/// An article with fewer letters may be only its first lines.
const SHORT: usize = 300;
/// Lines with fewer letters are menus and labels.
const MIN_LINE: usize = 40;
/// A page may count its words in another way, so it has to say that there are far more.
const TIMES_MORE: usize = 2;
const MORE_WORDS: usize = 100;
/// Of the parts of a page that are only for subscribers, and of the elements that each one names.
const MAX_PARTS: usize = 5;
const MAX_ELEMENTS: usize = 20;
/// Of a class. The rest is not read.
const MAX_CLASS: usize = 500;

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
    let is_short = letters(text).chars().count() < SHORT;
    let roots = json_ld(page);
    let data = LinkedData::new(&roots);
    let article = data.article(url, Page::new(page).canonical(url).as_ref());
    let locked = || {
        let parts = values(article, "hasPart").iter();
        parts.filter(|part| is_free(part) == Some(false))
    };
    let declared = match is_free(article) {
        Some(free) => !free,
        None => locked().next().is_some(),
    };
    if declared && is_short {
        // A short note can be complete.
        let said = word_count(article);
        return said.is_none_or(|said| said > count_words(text) as usize * TIMES_MORE);
    }
    let ends_open = text.trim_end().ends_with(['…']) || text.trim_end().ends_with("...");
    if !declared && !is_short && !ends_open {
        return false;
    }
    let is_hidden = |id: NodeId| page.tree.get(&id).is_some_and(|node| hides(&node));
    let shown = plain_text(&convert(page, url, &|id| !is_hidden(id)));
    if (is_short || ends_open) && shown.lines().any(is_notice) {
        return true;
    }
    if !declared {
        return false;
    }
    let lines = shown.lines();
    let shown: Vec<_> = lines
        .filter(|line| letters(line).len() >= MIN_LINE)
        .collect();
    let words = count_words(&shown.join("\n")) as usize;
    let mut names = locked()
        .filter_map(|part| part.get("cssSelector")?.as_str())
        .take(MAX_PARTS);
    said_words(article) > words * TIMES_MORE + MORE_WORDS
        || names.any(|name| hidden_letters(page, name) > letters(text).len().max(SHORT))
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

/// How many words the article has, says the page. Its own copy of the text is only counted.
fn said_words(article: &Value) -> usize {
    let body = article.get("articleBody").and_then(Value::as_str);
    let body = body.map_or(0, |body| count_words(body) as usize);
    word_count(article).unwrap_or(0).max(body)
}

fn word_count(article: &Value) -> Option<usize> {
    let count = article.get("wordCount")?;
    let text = || count.as_str()?.trim().parse().ok();
    let count = count.as_u64().or_else(text)?;
    // Zero stands for a number that nobody filled in.
    usize::try_from(count).ok().filter(|count| *count > 0)
}

fn is_notice(line: &str) -> bool {
    let line = letters(line);
    NOTICES.iter().any(|notice| matches(&line, notice))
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
        let value = value.get(..MAX_CLASS).unwrap_or(value);
        value.split_ascii_whitespace().any(|word| word == name)
    };
    root.descendants_it()
        .filter(|node| node.attr(attribute).is_some_and(|value| has_name(&value)))
        .take(MAX_ELEMENTS)
        .filter(|node| hides(node) || node.ancestors_it(None).any(|parent| hides(&parent)))
        .map(|node| letters(&node.text()).len())
        .max()
        .unwrap_or(0)
}
