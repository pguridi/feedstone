//! Chooses which parts of a page are the article.

use std::collections::HashSet;
use std::slice::from_ref;
use std::sync::LazyLock;

use dom_smoothie::Readability;
use url::Url;

use super::convert::{convert, convert_html};
use super::{ExtractError, parse_page};
use crate::blocks::{Block, BlockKind, Inline, number, plain_text};

/// Shorter articles may be a notice from a check for bots.
const SHORT_ARTICLE: usize = 300;
/// Introductions are longer than this. Shorter pieces are dates, names and buttons.
const MIN_INTRODUCTION: usize = 40;
/// Longer paragraphs are never junk, whatever they mention.
const MAX_JUNK: usize = 120;

const BOT_CHECKS: [&str; 6] = [
    "checking your browser",
    "checking if the site connection is secure",
    "complete the security check",
    "enable javascript and cookies to continue",
    "verify you are human",
    "verifying you are human",
];

/// An article as blocks, and the same as text.
#[derive(Clone, Debug, PartialEq)]
pub struct Extracted {
    pub blocks: Vec<Block>,
    pub text: String,
}

impl Extracted {
    /// How much it says. For comparing two versions of an article.
    pub(crate) fn length(&self) -> usize {
        letters(&self.text).len()
    }
}

/// How to choose the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// What `dom_smoothie` finds, unchanged. Only for comparing.
    SmoothieOnly,
    /// `dom_smoothie` and then our own rules, which put back the introduction and drop junk.
    Both,
}

/// Finds the article in a page.
pub fn extract(html: &str, url: &Url, mode: Mode) -> Result<Extracted, ExtractError> {
    let page = parse_page(html)?;
    let found = Readability::with_document(page.clone(), None, None)
        .and_then(|mut readability| readability.parse());
    let mut blocks = found.map_or(vec![], |article| convert_html(&article.content, url));
    let everything = || convert(&page, url, &|_| true);
    if mode == Mode::Both {
        let title = page.select("title").first().text();
        let mut all = introduction(everything(), &title, &plain_text(&blocks));
        all.append(&mut blocks);
        drop_junk(&mut all);
        number(&mut all);
        blocks = all;
    }
    let text = plain_text(&blocks);
    let length = letters(&text).len();
    if length < SHORT_ARTICLE && is_bot_check(&everything()) {
        return Err(ExtractError::BotCheck);
    }
    if length == 0 {
        return Err(ExtractError::NoArticle);
    }
    Ok(Extracted { blocks, text })
}

/// Compares a page with the feed's own text, and gives back the one that says more.
pub fn more_complete(page: Extracted, feed: Extracted) -> Extracted {
    if feed.length() > page.length() {
        feed
    } else {
        page
    }
}

fn is_bot_check(page: &[Block]) -> bool {
    let text = plain_text(page).to_lowercase();
    BOT_CHECKS.iter().any(|check| text.contains(check))
}

/// Letters and digits only, because spaces and marks change on the way.
fn letters(text: &str) -> String {
    let letters = text.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

// The introduction

/// The paragraphs and lists between the title and the start of `article`, which `dom_smoothie`
/// often loses. `page` is everything on the page, and `title` is its `<title>`.
fn introduction(page: Vec<Block>, title: &str, article: &str) -> Vec<Block> {
    let Some(first) = article.lines().map(letters).find(|line| is_long(line)) else {
        return vec![];
    };
    let starts = |block: &Block| text_of(block).lines().any(|line| letters(line) == first);
    let Some(start) = page.iter().position(starts) else {
        return vec![];
    };
    let title = letters(title);
    let Some(heading) = page[..start]
        .iter()
        .rposition(|block| is_title(block, &title))
    else {
        return vec![];
    };

    let mut known: HashSet<String> = article.lines().map(letters).collect();
    let mut between: Vec<Block> = page.into_iter().take(start).skip(heading + 1).collect();
    between.retain(|block| {
        if !matches!(
            block.kind,
            BlockKind::Paragraph { .. } | BlockKind::List { .. }
        ) {
            return false;
        }
        let text = text_of(block);
        let lines: Vec<String> = text.lines().map(letters).collect();
        let length = lines.concat();
        let new = !lines.iter().any(|line| known.contains(line));
        let keep = new && is_long(&length) && linked(block) * 2 < length.len();
        if keep {
            known.extend(lines);
        }
        keep
    });
    between
}

fn text_of(block: &Block) -> String {
    plain_text(from_ref(block))
}

fn is_long(letters: &str) -> bool {
    letters.chars().count() > MIN_INTRODUCTION
}

/// Any `h1`, or an `h2` that the title of the page repeats. The last one counts, because a site
/// can put its own name in the first.
fn is_title(block: &Block, title: &str) -> bool {
    match &block.kind {
        BlockKind::Heading { level: 1, .. } => true,
        BlockKind::Heading { level: 2, .. } => title.starts_with(&letters(&text_of(block))),
        _ => false,
    }
}

/// How many letters are in links. Links are always outside other formatting.
fn linked_letters(text: &[Inline]) -> usize {
    let links = text
        .iter()
        .filter(|inline| matches!(inline, Inline::Link { .. }));
    let text = links.cloned().collect();
    let kind = BlockKind::Paragraph { text };
    letters(&text_of(&Block { id: 0, kind })).len()
}

fn linked(block: &Block) -> usize {
    match &block.kind {
        BlockKind::Paragraph { text } | BlockKind::Heading { text, .. } => linked_letters(text),
        BlockKind::List { items, .. } => items.iter().flatten().map(linked).sum(),
        _ => 0,
    }
}

// Junk

#[derive(Default)]
struct Junk {
    whole: HashSet<String>,
    starts: Vec<String>,
}

static JUNK: LazyLock<Junk> = LazyLock::new(|| {
    let mut junk = Junk::default();
    let files = [
        include_str!("junk/en.txt"),
        include_str!("junk/es.txt"),
        include_str!("junk/pt.txt"),
    ];
    let lines = files.iter().flat_map(|file| file.lines());
    for line in lines.filter(|line| !line.starts_with('#') && !line.is_empty()) {
        if line.ends_with('*') {
            junk.starts.push(letters(line));
        } else {
            junk.whole.insert(letters(line));
        }
    }
    junk
});

/// Drops short paragraphs and headings that are notes from the site, at every level.
fn drop_junk(blocks: &mut Vec<Block>) {
    blocks.retain_mut(|block| match &mut block.kind {
        BlockKind::Paragraph { .. } | BlockKind::Heading { .. } => {
            !is_junk(&letters(&text_of(block)))
        }
        BlockKind::List { items, .. } => {
            items.iter_mut().for_each(drop_junk);
            items.retain(|item| !item.is_empty());
            !items.is_empty()
        }
        BlockKind::Quote { blocks } => {
            drop_junk(blocks);
            !blocks.is_empty()
        }
        BlockKind::Collapsible { blocks, .. } => {
            drop_junk(blocks);
            true
        }
        BlockKind::Code { .. }
        | BlockKind::Image { .. }
        | BlockKind::Table { .. }
        | BlockKind::Divider
        | BlockKind::Video { .. }
        | BlockKind::Audio { .. } => true,
    });
}

/// Text without a letter or digit, such as an arrow back to the top, is junk too.
fn is_junk(text: &str) -> bool {
    text.is_empty()
        || text.len() <= MAX_JUNK
            && (JUNK.whole.contains(text)
                || JUNK.starts.iter().any(|start| text.starts_with(start)))
}
