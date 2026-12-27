//! Chooses which parts of a page are the article.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use dom_smoothie::Readability;
use url::Url;

use super::convert::{convert, convert_html};
use super::{Document, ExtractError, NodeId, parse_page};
use crate::blocks::{Block, BlockKind, number, plain_text};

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
    if mode == Mode::Both {
        let mut all = introduction(&page, url, &blocks);
        all.append(&mut blocks);
        blocks = without_junk(all);
        number(&mut blocks);
    }
    let text = plain_text(&blocks);
    let length = letters(&text).len();
    if length < SHORT_ARTICLE && is_bot_check(&page, url) {
        return Err(ExtractError::BotCheck);
    }
    if length == 0 {
        return Err(ExtractError::NoArticle);
    }
    Ok(Extracted { blocks, text })
}

/// Compares a page with the feed's own text, and gives back the one that says more.
pub fn more_complete(page: Extracted, feed: Extracted) -> Extracted {
    if letters(&feed.text).len() > letters(&page.text).len() {
        feed
    } else {
        page
    }
}

fn is_bot_check(page: &Document, url: &Url) -> bool {
    let text = plain_text(&convert(page, url, &|_| true)).to_lowercase();
    BOT_CHECKS.iter().any(|check| text.contains(check))
}

/// Letters and digits only, because spaces and marks change on the way.
fn letters(text: &str) -> String {
    let letters = text.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

// The introduction

/// The paragraphs and lists between the title and the start of `article`, which `dom_smoothie`
/// often loses.
fn introduction(page: &Document, url: &Url, article: &[Block]) -> Vec<Block> {
    let text = plain_text(article);
    let mut known: HashSet<String> = text.lines().map(letters).collect();
    let first = text.lines().map(letters).find(|line| is_long(line));
    let pieces = pieces(page, url);
    let Some(start) = pieces
        .iter()
        .position(|piece| Some(&piece.text) == first.as_ref())
    else {
        return vec![];
    };
    let Some(title) = title_before(&pieces[..start], page) else {
        return vec![];
    };

    let mut dropped: HashSet<NodeId> = pieces
        .iter()
        .flat_map(|piece| &piece.nodes)
        .copied()
        .collect();
    // The items of a list count together.
    let between = &pieces[title + 1..start];
    for group in between.chunk_by(|a, b| a.list.is_some() && a.list == b.list) {
        let text: String = group.iter().map(|piece| piece.text.as_str()).collect();
        let linked: usize = group.iter().map(|piece| piece.linked).sum();
        let caption = group.iter().any(|piece| piece.figure);
        let repeated = group.iter().any(|piece| known.contains(&piece.text));
        if !caption && !repeated && is_long(&text) && linked * 2 < text.len() {
            for piece in group {
                known.insert(piece.text.clone());
                for node in &piece.nodes {
                    dropped.remove(node);
                }
            }
        }
    }
    convert(page, url, &|node| !dropped.contains(&node))
}

fn is_long(letters: &str) -> bool {
    letters.chars().count() > MIN_INTRODUCTION
}

/// The title of the article: the last `h1`, because a site can put its own name in the first one,
/// or an `h2` that the title of the page repeats.
fn title_before(pieces: &[Piece], page: &Document) -> Option<usize> {
    let whole = letters(&page.select("title").first().text());
    pieces.iter().rposition(|piece| match piece.heading {
        Some(1) => true,
        Some(_) => whole.starts_with(&piece.text),
        None => false,
    })
}

/// A paragraph, heading or similar in the page, or something that is not text.
#[derive(Default)]
struct Piece {
    nodes: Vec<NodeId>,
    /// Letters and digits only. Empty for what is not text.
    text: String,
    /// How much of `text` is in links.
    linked: usize,
    /// For `h1` and `h2`.
    heading: Option<u8>,
    /// The outermost list around it.
    list: Option<NodeId>,
    /// Whether it belongs to an image or similar.
    figure: bool,
}

/// Where in the page a node is.
#[derive(Clone, Copy, Default)]
struct Place {
    /// The closest element that is not part of a line of text.
    block: Option<NodeId>,
    heading: Option<u8>,
    list: Option<NodeId>,
    figure: bool,
    link: bool,
}

/// Lists the pieces in reading order. The nodes come from `convert`, so both see the same page.
fn pieces(page: &Document, url: &Url) -> Vec<Piece> {
    let nodes = RefCell::new(vec![]);
    convert(page, url, &|node| {
        nodes.borrow_mut().push(node);
        true
    });
    let mut places: HashMap<NodeId, Place> = HashMap::new();
    let mut pieces: Vec<Piece> = vec![];
    // The block whose text can still join the last piece.
    let mut open = None;
    for id in nodes.into_inner() {
        let Some(node) = page.tree.get(&id) else {
            continue;
        };
        let parent = node.parent().and_then(|parent| places.get(&parent.id));
        let mut place = parent.copied().unwrap_or_default();
        if node.is_text() {
            if open != Some(place.block) {
                open = Some(place.block);
                pieces.push(Piece {
                    heading: place.heading,
                    list: place.list,
                    figure: place.figure,
                    ..Piece::default()
                });
            }
            if let Some(piece) = pieces.last_mut() {
                let text = letters(&node.text());
                piece.nodes.push(id);
                piece.text.push_str(&text);
                piece.linked += if place.link { text.len() } else { 0 };
            }
            continue;
        }
        let name = node.node_name().unwrap_or_default();
        match &*name {
            "a" => place.link = true,
            "audio" | "hr" | "iframe" | "img" | "video" => {
                open = None;
                pieces.push(Piece {
                    nodes: vec![id],
                    ..Piece::default()
                });
            }
            name if is_inline(name) => {}
            name => {
                open = None;
                place.block = Some(id);
                match name {
                    "figure" => place.figure = true,
                    "h1" => place.heading = Some(1),
                    "h2" => place.heading = Some(2),
                    "ol" | "ul" => place.list = place.list.or(Some(id)),
                    _ => {}
                }
            }
        }
        places.insert(id, place);
    }
    pieces
}

/// Tags inside a line of text.
fn is_inline(name: &str) -> bool {
    matches!(
        name,
        "abbr"
            | "b"
            | "bdi"
            | "bdo"
            | "big"
            | "br"
            | "cite"
            | "code"
            | "data"
            | "del"
            | "dfn"
            | "em"
            | "font"
            | "i"
            | "ins"
            | "kbd"
            | "label"
            | "mark"
            | "math"
            | "q"
            | "s"
            | "samp"
            | "small"
            | "span"
            | "strike"
            | "strong"
            | "sub"
            | "sup"
            | "time"
            | "tt"
            | "u"
            | "var"
            | "wbr"
    )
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
fn without_junk(blocks: Vec<Block>) -> Vec<Block> {
    let clean = |mut block: Block| {
        match &mut block.kind {
            BlockKind::Paragraph { .. } | BlockKind::Heading { .. } => {
                let text = letters(&plain_text(std::slice::from_ref(&block)));
                return (!is_junk(&text)).then_some(block);
            }
            BlockKind::List { items, .. } => {
                *items = std::mem::take(items)
                    .into_iter()
                    .map(without_junk)
                    .filter(|item| !item.is_empty())
                    .collect();
                if items.is_empty() {
                    return None;
                }
            }
            BlockKind::Quote { blocks } => {
                *blocks = without_junk(std::mem::take(blocks));
                if blocks.is_empty() {
                    return None;
                }
            }
            BlockKind::Collapsible { blocks, .. } => {
                *blocks = without_junk(std::mem::take(blocks));
            }
            _ => {}
        }
        Some(block)
    };
    blocks.into_iter().filter_map(clean).collect()
}

/// Text without a letter or digit, such as an arrow back to the top, is junk too.
fn is_junk(text: &str) -> bool {
    text.is_empty()
        || text.len() <= MAX_JUNK
            && (JUNK.whole.contains(text)
                || JUNK.starts.iter().any(|start| text.starts_with(start)))
}
