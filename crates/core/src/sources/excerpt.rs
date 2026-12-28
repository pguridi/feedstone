//! Tells whether an item has its whole text, or only the start of what its page has.
//!
//! No feed says so. When nothing speaks for the whole text, an item counts as an excerpt, because
//! then the reader loads its page.

use url::Url;

use crate::blocks::{Block, BlockKind, Inline, push_inlines};
use crate::extract::metadata::count_words;

/// A text with as many words is whole, unless it says that it is cut.
const MIN_WORDS: u32 = 150;
/// Words beside the links of a paragraph that make it a sentence. The line that WordPress adds, "The
/// post A appeared first on B", has fewer.
const MIN_SENTENCE: u32 = 8;
/// Words that content may add to a description that it repeats, such as who took the photo.
const MAX_ADDED: u32 = 15;
/// Lines and paragraphs at the end that may say that the text is cut. Some feeds add a link to the
/// comments, or the name of the site.
const END: usize = 3;

/// Links or lines that lead to the rest of a text, when they say nothing else.
const MORE: [&str; 12] = [
    "read more",
    "more",
    "read on",
    "keep reading",
    "leer",
    "leer más",
    "ver más",
    "leia mais",
    "ler mais",
    "lire la suite",
    "weiterlesen",
    "leggi tutto",
];
/// The same, and in links also when the name of the site or of the article follows.
const MORE_OF: [&str; 9] = [
    "continue reading",
    "read full",
    "read the full",
    "read the rest",
    "seguir leyendo",
    "sigue leyendo",
    "continuar leyendo",
    "continue lendo",
    "continuar lendo",
];

/// What a comment may call a picture that the feed left out.
const PICTURES: [&str; 6] = ["image", "images", "picture", "photo", "figure", "gallery"];

/// What an item says about its own text.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Extent {
    Whole,
    /// It says so, stops in the middle of a sentence, or is empty.
    Cut,
    /// It may be a short post or the start of a long one. The other items may tell.
    Unknown,
}

/// The text of an item. `description` is what the feed gives beside its content, if it has both.
pub(super) struct ItemText<'a> {
    pub blocks: &'a [Block],
    pub text: &'a str,
    pub words: u32,
    pub has_title: bool,
    pub description: Option<&'a str>,
}

impl ItemText<'_> {
    pub(super) fn extent(&self) -> Extent {
        if ends_open(self.text) || leads_to_more(self.text, self.blocks) {
            return Extent::Cut;
        }
        if self.words >= MIN_WORDS {
            return Extent::Whole;
        }
        let beside_links = words_beside_links(self.blocks);
        let has_links = beside_links.is_some();
        let is_whole = self.has_own_content(has_links)
            || (self.words > 0 && !self.has_title)
            || beside_links >= Some(MIN_SENTENCE);
        let stops = self.text.trim_end().ends_with(char::is_alphanumeric);
        if is_whole {
            Extent::Whole
        } else if self.words == 0 || (stops && !has_links) {
            Extent::Cut
        } else {
            Extent::Unknown
        }
    }

    /// Some news sites repeat their teaser, which has no links, as the content.
    fn has_own_content(&self, has_links: bool) -> bool {
        self.description.is_some_and(|description| {
            let description = description.trim();
            has_links
                || description.is_empty()
                || self.words > count_words(description) + MAX_ADDED
                || !self.text.contains(description)
        })
    }
}

/// Decides for all items of a feed. Those that do not tell are whole if most others are that have
/// their text in the same place: in the content, or only in a description.
pub(super) fn are_excerpts(items: &[(Extent, bool)]) -> Vec<bool> {
    let most_are_whole = [false, true].map(|has_content| {
        let same = items.iter().filter(|item| item.1 == has_content);
        let whole = same.clone().filter(|item| item.0 == Extent::Whole);
        whole.count() * 2 > same.count()
    });
    let is_excerpt = |&(extent, has_content): &(Extent, bool)| match extent {
        Extent::Whole => false,
        Extent::Cut => true,
        Extent::Unknown => !most_are_whole[usize::from(has_content)],
    };
    items.iter().map(is_excerpt).collect()
}

/// Whether a comment in the HTML says that the feed left out a picture. Cloudflare's feed has
/// `<!-- unsupported block: image -->` in the place of each.
///
/// Nothing else is a sign: most long texts without pictures have none on their page either.
pub(super) fn leaves_out_pictures(html: &str) -> bool {
    let starts = html.split("<!--").skip(1);
    let mut comments = starts.filter_map(|rest| rest.split_once("-->"));
    comments.any(|(comment, _)| {
        let words = comment.split(|c: char| !c.is_alphanumeric());
        let mut words = words.filter(|word| !word.is_empty());
        let is = |word: &str, known: &[&str]| known.iter().any(|k| word.eq_ignore_ascii_case(k));
        words.next().is_some_and(|word| is(word, &["unsupported"]))
            && words
                .find(|word| !is(word, &["block", "type"]))
                .is_some_and(|word| is(word, &PICTURES))
    })
}

/// Whether the text ends with an ellipsis, or with one in brackets before the last lines.
fn ends_open(text: &str) -> bool {
    let mut lines = text.trim_end().rsplit('\n').take(END).map(str::trim_end);
    let last = lines.next().unwrap_or_default();
    // Some sites shorten the address that a link shows.
    let is_address = last
        .rsplit(' ')
        .next()
        .is_some_and(|word| word.contains('/'));
    let is_open = |line: &str| line.ends_with('…') || line.ends_with("...");
    (is_open(last.trim_end_matches(']')) && !is_address)
        || lines.any(|line| line.strip_suffix(']').is_some_and(is_open))
}

/// Whether one of the last lines or links is "read more" or the like.
fn leads_to_more(text: &str, blocks: &[Block]) -> bool {
    let mut lines = text.trim_end().rsplit('\n').take(END).map(phrase);
    let paragraphs = blocks.iter().rev().filter_map(|block| match &block.kind {
        BlockKind::Paragraph { text } => Some(text),
        _ => None,
    });
    let links = paragraphs.take(END).filter_map(|text| last_link(text));
    let mut links = links.map(|link| phrase(&inline_text(link)));
    let is_more = |text: &str| MORE.contains(&text) || MORE_OF.contains(&text);
    lines.any(|line| is_more(&line))
        || links.any(|link| is_more(&link) || MORE_OF.iter().any(|more| link.starts_with(more)))
}

/// The start of a text in lower case, without the signs around it. It is longer than any phrase.
fn phrase(text: &str) -> String {
    let text = text.trim_matches(|c: char| !c.is_alphanumeric());
    text.chars().take(40).collect::<String>().to_lowercase()
}

fn last_link(text: &[Inline]) -> Option<&[Inline]> {
    links(text).next_back().map(|(_, text)| text)
}

/// The links of a paragraph, each with its text. They are always outside other formatting.
pub(super) fn links(text: &[Inline]) -> impl DoubleEndedIterator<Item = (&Url, &[Inline])> {
    text.iter().filter_map(|inline| match inline {
        Inline::Link { url, text } => Some((url, text.as_slice())),
        _ => None,
    })
}

/// The most words that a paragraph has beside its links. `None` without links, as in most teasers.
fn words_beside_links(blocks: &[Block]) -> Option<u32> {
    let words = blocks.iter().filter_map(|block| match &block.kind {
        BlockKind::Paragraph { text } => {
            last_link(text)?;
            Some(count_words(&beside_links(text)))
        }
        BlockKind::Quote { blocks } => words_beside_links(blocks),
        BlockKind::List { items, .. } => items.iter().filter_map(|i| words_beside_links(i)).max(),
        _ => None,
    });
    words.max()
}

/// The text of a paragraph beside its links.
pub(super) fn beside_links(text: &[Inline]) -> String {
    inline_text(text.iter().filter(|i| !matches!(i, Inline::Link { .. })))
}

pub(super) fn inline_text<'a>(text: impl IntoIterator<Item = &'a Inline>) -> String {
    let mut out = String::new();
    push_inlines(text, &mut out);
    out
}
