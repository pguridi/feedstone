//! Chooses which parts of a page are the article.

use std::collections::{HashMap, HashSet};
use std::mem::{discriminant, take};
use std::slice::from_ref;
use std::sync::LazyLock;

use dom_smoothie::Readability;
use dom_smoothie::dom_query::NodeRef;
use url::Url;

use super::convert::{convert, convert_html};
use super::{Document, ExtractError, NodeId, parse_page};
use crate::blocks::{Block, BlockKind, Inline, number, plain_text};

/// Shorter articles may be a notice from a check for bots.
const SHORT_ARTICLE: usize = 300;
/// Introductions are longer than this. Shorter pieces are dates, names and buttons.
const MIN_INTRODUCTION: usize = 40;
/// Credits of photos are shorter than this.
const MAX_CREDIT: usize = 300;

/// Sentences on pages that check for bots, block the reader or send them elsewhere. `*` stands
/// for anything.
const NOTICES: [&str; 32] = [
    "checking your browser",
    "checking your browser before*",
    "checking if the site connection is secure",
    "please complete the security check to access*",
    "enable javascript and cookies to continue",
    "please enable js and disable any ad blocker",
    "verify you are human",
    "verify you are human by completing the action below",
    "please verify you are human",
    "verifying you are human",
    "you have been blocked",
    "sorry, you have been blocked",
    "you don't have permission to access*on this server",
    "you are being redirected",
    "redirecting to http*",
    "the document has moved here",
    "verifique que usted es un ser humano",
    "verifica que eres humano",
    "verifica que eres un ser humano",
    "comprobando su navegador antes de acceder*",
    "comprobando tu navegador antes de acceder*",
    "habilite javascript y las cookies para continuar",
    "lo sentimos, ha sido bloqueado",
    "redirigiendo a http*",
    "verificando se você é humano",
    "verifique se você é humano",
    "confirme que você é humano",
    "verificando seu navegador antes de acessar*",
    "ative o javascript e os cookies para continuar",
    "desculpe, você foi bloqueado",
    "você está sendo redirecionado",
    "redirecionando para http*",
];
/// The same, but also normal words in a short post, so nothing else may be on the page.
const SHORT_NOTICES: [&str; 8] = [
    "just a moment",
    "access denied",
    "acceso denegado",
    "acesso negado",
    "você foi bloqueado",
    "redirecting",
    "redirigiendo",
    "redirecionando",
];
/// How the credit of a photo is written. Capitals matter: "the photo: a boat" is a sentence.
const CREDITS: [&str; 7] = [
    "©",
    "Copyright 20",
    "Foto: ",
    "Photo: ",
    "Photograph: ",
    "/Getty Images",
    "/Shutterstock",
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
        let title = page.select("title").first().text();
        let shown = convert(&page, url, &|id| !is_hidden(&page, id));
        add_introduction(&mut blocks, shown, &title);
        drop_junk(&mut blocks);
        number(&mut blocks);
    }
    let text = plain_text(&blocks);
    let length = letters(&text).len();
    if length < SHORT_ARTICLE && is_bot_check(&convert(&page, url, &|_| true), url) {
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

/// Whether a page has a notice and almost nothing else.
fn is_bot_check(page: &[Block], url: &Url) -> bool {
    let text = plain_text(page);
    if letters(&text).len() >= SHORT_ARTICLE {
        return false;
    }
    let is = |text: &str, notices: &[&str]| notices.iter().any(|notice| matches(text, notice));
    let host = letters(url.host_str().unwrap_or_default());
    let mut rest = text.lines().filter(|line| letters(line) != host).peekable();
    let only_short = rest.peek().is_some() && rest.all(|line| is(line, &SHORT_NOTICES));
    only_short
        || text
            .lines()
            .flat_map(|line| line.split(". "))
            .any(|sentence| is(sentence, &NOTICES))
}

/// Compares by letters and digits. One `*` in `pattern` stands for anything.
fn matches(text: &str, pattern: &str) -> bool {
    let text = letters(text);
    let Some((start, end)) = pattern.split_once('*') else {
        return text == letters(pattern);
    };
    let rest = text.strip_prefix(&letters(start));
    rest.is_some_and(|rest| rest.ends_with(&letters(end)))
}

/// Letters and digits only, because spaces and marks change on the way.
fn letters(text: &str) -> String {
    let letters = text.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

// The introduction

/// Adds the paragraphs and lists between the title and the start of `article`, which
/// `dom_smoothie` often loses. `page` is what the page shows, and `title` is its `<title>`.
fn add_introduction(article: &mut Vec<Block>, page: Vec<Block>, title: &str) {
    let starts = |block: &Block, first: &str| text_of(block).lines().any(|l| letters(l) == first);
    let text = plain_text(article);
    let Some(first) = text.lines().map(letters).find(|line| is_long(line)) else {
        return;
    };
    let Some(end) = page.iter().position(|block| starts(block, &first)) else {
        return;
    };
    let title = Title::new(title);
    let Some(heading) = page[..end].iter().rposition(|block| title.is(block)) else {
        return;
    };

    let before = article.iter().take_while(|block| !starts(block, &first));
    let mut places = places(before, &page[..end]).into_iter().peekable();
    let mut known: HashSet<String> = text.lines().map(letters).collect();
    let mut after_image = false;
    let mut all = vec![];
    let mut rest = take(article).into_iter();
    for (place, block) in page.into_iter().enumerate().take(end).skip(heading + 1) {
        let is_credit = after_image && is_credit(&block);
        after_image = is_credit || matches!(block.kind, BlockKind::Image { .. });
        if is_credit || !is_introduction(&block, &mut known) {
            continue;
        }
        while places.next_if(|before| *before < place).is_some() {
            all.extend(rest.next());
        }
        all.push(block);
    }
    all.extend(rest);
    *article = all;
}

/// Where each of `blocks` is in `page`. One that is not there gets the place of the next.
fn places<'a>(blocks: impl Iterator<Item = &'a Block>, page: &[Block]) -> Vec<usize> {
    let key = |block: &Block| {
        let text = match &block.kind {
            BlockKind::Image { src, .. } => src.to_string(),
            _ => letters(&text_of(block)),
        };
        (discriminant(&block.kind), text)
    };
    let mut found: HashMap<_, Vec<usize>> = HashMap::new();
    for (place, block) in page.iter().enumerate() {
        found.entry(key(block)).or_default().push(place);
    }
    // From the end, because the same text may also stand above the title.
    let mut next = page.len();
    let mut places: Vec<usize> = blocks
        .map(key)
        .collect::<Vec<_>>()
        .iter()
        .rev()
        .map(|key| {
            let same = found.get_mut(key);
            let last = same.and_then(|same| {
                while same.pop_if(|place| *place >= next).is_some() {}
                same.pop()
            });
            next = last.unwrap_or(next);
            next
        })
        .collect();
    places.reverse();
    places
}

/// Whether a block says something new and is not mostly links. Adds its lines to `known`.
fn is_introduction(block: &Block, known: &mut HashSet<String>) -> bool {
    if !matches!(
        block.kind,
        BlockKind::Paragraph { .. } | BlockKind::List { .. }
    ) {
        return false;
    }
    let lines: Vec<String> = text_of(block).lines().map(letters).collect();
    let text = lines.concat();
    let new = !lines.iter().any(|line| known.contains(line));
    let found = new && is_long(&text) && linked(block) * 2 < text.len();
    if found {
        known.extend(lines);
    }
    found
}

/// Whether a block after an image says who took it. Other captions look like any paragraph.
fn is_credit(block: &Block) -> bool {
    let text = text_of(block);
    text.len() < MAX_CREDIT && CREDITS.iter().any(|credit| text.contains(credit))
}

/// Whether the page hides an element with everything inside. Style sheets are not read.
fn is_hidden(page: &Document, id: NodeId) -> bool {
    let Some(node) = page.tree.get(&id) else {
        return false;
    };
    // A formula is read at once, so `convert` does not ask about its parts.
    hides(&node) || node.has_name("math") && node.descendants_it().any(|part| hides(&part))
}

fn hides(node: &NodeRef) -> bool {
    let is = |name: &str, wanted: &str| {
        node.attr(name)
            .is_some_and(|value| value.trim().eq_ignore_ascii_case(wanted))
    };
    node.is_element()
        && (node.has_attr("hidden")
            || is("aria-hidden", "true")
            || node.has_name("dialog") && !node.has_attr("open")
            || node.attr("style").is_some_and(|style| style_hides(&style)))
}

fn style_hides(style: &str) -> bool {
    let mut plain = String::new();
    let mut rest = style;
    while let Some((before, comment)) = rest.split_once("/*") {
        plain.push_str(before);
        rest = comment.split_once("*/").map_or("", |(_, after)| after);
    }
    plain.push_str(rest);
    plain.to_ascii_lowercase().split(';').any(|rule| {
        let Some((name, value)) = rule.split_once(':') else {
            return false;
        };
        let value = value.split('!').next().unwrap_or_default().trim();
        matches!(
            (name.trim(), value),
            ("display", "none") | ("visibility", "hidden" | "collapse")
        )
    })
}

fn text_of(block: &Block) -> String {
    plain_text(from_ref(block))
}

fn is_long(letters: &str) -> bool {
    letters.chars().count() > MIN_INTRODUCTION
}

/// The `<title>` of a page, which often has the name of the site at one end.
struct Title {
    letters: String,
    /// Where a mark between two parts stands.
    cuts: HashSet<usize>,
}

impl Title {
    fn new(title: &str) -> Self {
        let mut found = Self {
            letters: String::new(),
            cuts: HashSet::new(),
        };
        for word in title.split_whitespace() {
            if ["|", "-", "–", "—", "·", "•", "«", "»"].contains(&word) {
                found.cuts.insert(found.letters.len());
            }
            found.letters.push_str(&letters(word));
        }
        found
    }

    /// Any `h1`, or an `h2` that repeats this title, with or without the name of the site. The
    /// last one on a page counts, because a site can put its own name in the first.
    fn is(&self, block: &Block) -> bool {
        match &block.kind {
            BlockKind::Heading { level: 1, .. } => true,
            BlockKind::Heading { level: 2, .. } => {
                let text = letters(&text_of(block));
                let (all, cuts) = (&self.letters, &self.cuts);
                !text.is_empty()
                    && (text == *all
                        || all.starts_with(&text) && cuts.contains(&text.len())
                        || all.ends_with(&text) && cuts.contains(&(all.len() - text.len())))
            }
            _ => false,
        }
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

static JUNK: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let files = [
        include_str!("junk/en.txt"),
        include_str!("junk/es.txt"),
        include_str!("junk/pt.txt"),
    ];
    let lines = files.iter().flat_map(|file| file.lines());
    let phrases = lines.filter(|line| !line.starts_with('#') && !line.is_empty());
    phrases.map(letters).collect()
});

/// Drops paragraphs and headings that are only a note from the site, at every level.
fn drop_junk(blocks: &mut Vec<Block>) {
    blocks.retain_mut(|block| match &mut block.kind {
        BlockKind::Paragraph { .. } | BlockKind::Heading { .. } => {
            !JUNK.contains(&letters(&text_of(block)))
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
