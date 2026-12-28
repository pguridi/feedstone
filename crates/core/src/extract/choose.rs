//! Chooses which parts of a page are the article.

use std::collections::{HashMap, HashSet};
use std::mem::{discriminant, take};
use std::slice::from_ref;
use std::sync::LazyLock;

use dom_smoothie::Readability;
use dom_smoothie::dom_query::NodeRef;
use url::Url;

use super::around::{Found, around, heading};
use super::convert::{convert, convert_html, is_separate};
use super::edges::drop_heading_lines;
use super::metadata::{page_metadata, same_page, value};
use super::paywall::is_cut;
use super::words::{MIN_SENTENCE, count_words};
use super::{Document, ExtractError, NodeId, parse_page};
use crate::blocks::{Block, BlockKind, Inline, count_images, has_media, number, plain_text};

/// Shorter articles may be a notice from a check for bots.
const SHORT_ARTICLE: usize = 300;
/// Introductions are longer than this. Shorter pieces are dates, names and buttons.
const MIN_INTRODUCTION: usize = 40;
/// Stands on what may not be part of the article, while `dom_smoothie` chooses it. Its value is the
/// place in what `around` found.
const MARK: &str = "data-feedstone-around";
/// All boxes together are at most one part in this many of the chosen text.
const MAX_LOSS: usize = 4;
/// How many authors are looked for in the text.
const MAX_AUTHORS: usize = 5;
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
    let about = page_metadata(&page, url, "");
    let mut authors = value(&about.authors).cloned().unwrap_or_default();
    authors.truncate(MAX_AUTHORS);
    let copy = page.clone();
    let mut found_around = Vec::new();
    if mode == Mode::Both {
        found_around = around(&page, url, &authors);
        mark(&copy, &found_around);
        separate_breaks(&copy);
    }
    let found = Readability::with_document(copy, None, None)
        .and_then(|mut readability| readability.parse());
    let content = found.map_or(String::new(), |article| article.content.to_string());
    let content = parse_page(&content).map_err(|_| content);
    let mut blocks = match &content {
        Ok(content) => convert(content, url, &|_| true),
        Err(content) => convert_html(content, url),
    };
    if mode == Mode::Both {
        let mut boxes = HashSet::new();
        if let Ok(content) = content {
            let real = confirmed(&content, &found_around);
            let cleaned = without_marked(&content, url, &real);
            if loses_little(&blocks, &cleaned) {
                blocks = cleaned;
                boxes = real
                    .iter()
                    .flat_map(|place| &found_around[*place].nodes)
                    .copied()
                    .collect();
            }
        }
        let title = page.select("title").first().text();
        boxes.extend(formulas_with_hidden_parts(&page));
        let shown = convert(&page, url, &|id| {
            !boxes.contains(&id) && is_shown(&page, id)
        });
        let description = value(&about.description).map_or("", String::as_str);
        add_introduction(&mut blocks, shown, &title, description);
        drop_junk(&mut blocks);
        let title = value(&about.title).map_or("", String::as_str);
        let dates = [value(&about.published), value(&about.updated)];
        let dates: Vec<_> = dates.into_iter().flatten().map(|date| date.at).collect();
        drop_heading_lines(&mut blocks, title, &dates, &authors);
        number(&mut blocks);
    }
    let text = plain_text(&blocks);
    let length = letters(&text).len();
    if length < SHORT_ARTICLE && is_bot_check(&convert(&page, url, &|_| true), url) {
        return Err(ExtractError::BotCheck);
    }
    if mode == Mode::Both && is_cut(&page, url, &text) {
        return Err(ExtractError::Paywalled);
    }
    if length == 0 {
        return Err(ExtractError::NoArticle);
    }
    Ok(Extracted { blocks, text })
}

/// Marks elements and the blocks inside, because `dom_smoothie` may replace the outer one. It chooses
/// the same text with marks as without. A name or a link in a line has no mark: when the line has
/// lost its own, they would be cut out of a sentence.
fn mark(page: &Document, found: &[Found]) {
    // A page has no say in this.
    page.select(&format!("[{MARK}]")).remove_attr(MARK);
    for (place, found) in found.iter().enumerate() {
        let place = place.to_string();
        for node in found.nodes.iter().filter_map(|id| page.tree.get(id)) {
            node.set_attr(MARK, &place);
            for inside in node.descendants() {
                if inside.node_name().is_some_and(|name| is_separate(&name)) {
                    inside.set_attr(MARK, &place);
                }
            }
        }
    }
}

/// The places of what does not belong to the chosen text. The page may have headings that the library
/// left out, and then they stand only in the table of contents.
fn confirmed(content: &Document, found: &[Found]) -> HashSet<usize> {
    let mut headings = HashSet::new();
    if found.iter().any(|found| !found.titles.is_empty()) {
        let all = content.select("h1, h2, h3, h4, h5, h6");
        let all = all.nodes().iter().filter(|node| !node.has_attr(MARK));
        headings.extend(all.map(|node| heading(&node.text())));
    }
    let is_said = |title: &String| !title.is_empty() && headings.contains(title);
    let found = found.iter().enumerate();
    let confirmed = found.filter(|(_, found)| found.titles.iter().all(is_said));
    confirmed.map(|(place, _)| place).collect()
}

/// Whether an element itself does not hide.
pub(super) fn is_shown(page: &Document, id: NodeId) -> bool {
    !page.tree.get(&id).is_some_and(|node| hides(&node))
}

/// The chosen text without what stands at these places.
fn without_marked(content: &Document, url: &Url, places: &HashSet<usize>) -> Vec<Block> {
    let is_left_out = |node: NodeRef| {
        let place = node.attr(MARK).and_then(|place| place.parse().ok());
        place.is_some_and(|place| places.contains(&place))
    };
    convert(content, url, &|id| {
        !content.tree.get(&id).is_some_and(is_left_out)
    })
}

/// Whether most of the text is still there. If not, the page is a list or an index, and the boxes
/// are what it is about.
fn loses_little(whole: &[Block], cleaned: &[Block]) -> bool {
    let whole = count(&plain_text(whole));
    whole.saturating_sub(count(&plain_text(cleaned))) * MAX_LOSS <= whole
}

/// Puts a `<wbr>`, which shows nothing, after each `<br>` in code, addresses and paragraphs outside
/// table cells, so that no two stand together. `dom_smoothie` makes new paragraphs of `<br><br>`,
/// and may split or lose the text around. In a `div` or a table cell it has to: old pages have the
/// whole article there, also in one `<p>` in a cell, and a single paragraph may score below the
/// comments.
fn separate_breaks(page: &Document) {
    // Parents come first, so one pass is enough. Looking up from each `<br>` is slow on a deep page.
    let (mut inside, mut in_cell) = (HashSet::new(), HashSet::new());
    for node in page.root().descendants() {
        let Some(element) = node.element_ref() else {
            continue;
        };
        let name: &str = &element.name.local;
        let parent = node.parent().map(|parent| parent.id);
        let has = |set: &HashSet<NodeId>| parent.is_some_and(|parent| set.contains(&parent));
        let is_in_cell = matches!(name, "td" | "th") || has(&in_cell);
        let is_inside = match name {
            "pre" | "address" => true,
            "p" => !is_in_cell,
            // Without a doctype, a table can stand inside a `<p>`.
            "td" | "th" => false,
            _ => has(&inside),
        };
        let is_break = name == "br";
        // The tree cannot change while an element is borrowed.
        drop(element);
        if is_in_cell {
            in_cell.insert(node.id);
        }
        if is_inside && is_break {
            node.insert_after(&page.tree.new_element("wbr"));
        } else if is_inside {
            inside.insert(node.id);
        }
    }
}

/// Compares a page with the feed's own text, and gives back the one that says more.
pub fn more_complete(page: Extracted, feed: Extracted) -> Extracted {
    if feed.length() > page.length() {
        feed
    } else {
        page
    }
}

/// Longer texts of a page and a feed together, in bytes, are not compared: it would take long each time
/// the article is opened. That is about 80,000 words.
const MAX_COMPARED: usize = 500_000;
/// How many lines of a page one line of a feed can be. Without a limit, a page of many equal lines
/// would take long.
const MAX_JOINED: usize = 50;
/// How many marks and spaces may stand in a line where another one ends, for the same reason.
const MAX_BREAK: usize = 16;
/// How many words a page has to add to a text that may be whole, when it lacks the pictures, videos and
/// audio of the feed. Login walls and cookie notices are shorter.
const MIN_ADDED: u32 = 100;
/// How many links and texts between them a paragraph can have that only links to the article.
const MAX_LINKS: usize = 16;

/// Like `more_complete`, for a feed that has the whole text without some pictures. The page has to
/// have pictures, at least as many as the feed, and every line of the feed.
pub(crate) fn with_pictures(page: Extracted, feed: Extracted) -> Extracted {
    let pictures = count_images(&page.blocks);
    if pictures > 0 && pictures >= count_images(&feed.blocks) && has_lines(&page.text, &feed.text) {
        page
    } else {
        feed
    }
}

/// Like `more_complete`, for a feed whose full pages the user wants, because it may cut its text
/// without a sign. The page has to have every line of the feed, in the same order. The last one may be
/// cut off, and each may be several of the page, because some feeds write a text as one line. A short
/// link to the article itself at the end, which is at `own`, is nothing that the page lacks. A page that
/// lacks what there is to see or hear has to add more than a few words.
pub(crate) fn with_cut_end(page: Extracted, feed: Extracted, own: Option<&Url>) -> Extracted {
    if page.text.len() + feed.text.len() > MAX_COMPARED {
        return feed;
    }
    let text = plain_text(without_own_links(&feed.blocks, own));
    let normal = |text: &str| -> Vec<String> {
        let lines = text.lines().map(letters_and_numbers);
        lines.filter(|line| !line.is_empty()).collect()
    };
    let mut whole = normal(text.trim_end_matches(['.', '…', '[', ']', ' ', '\n']));
    let Some(last) = whole.pop() else {
        // Any page would have all of nothing, also one that only asks about cookies.
        return match has_media(&feed.blocks) {
            true => feed,
            false => more_complete(page, feed),
        };
    };
    let lines = normal(&page.text);
    let rest = whole
        .iter()
        .try_fold(lines.as_slice(), |rest, line| find_line(rest, line, false));
    // Many pages have a line that begins with the same few words, when there is nothing else to compare.
    let may_be_cut = !whole.is_empty() || count_words(&text) >= MIN_SENTENCE;
    let has_all = rest.is_some_and(|rest| find_line(rest, &last, may_be_cut).is_some());
    // A page that ends a line that the feed cut is the article. Otherwise it may be a login wall that
    // begins with all that the feed has.
    let is_whole = || rest.is_some_and(|rest| find_line(rest, &last, false).is_some());
    let adds_little = || count_words(&page.text) < count_words(&text) + MIN_ADDED;
    let loses_media = || has_media(&feed.blocks) && !has_media(&page.blocks);
    if has_all && !(loses_media() && adds_little() && is_whole()) {
        page
    } else {
        feed
    }
}

/// The blocks without the last ones that only link to the article itself, as long as those are short
/// together: a sentence in a link is part of the text.
fn without_own_links<'a>(blocks: &'a [Block], own: Option<&Url>) -> &'a [Block] {
    let mut words = 0;
    let links = blocks.iter().rev().take_while(|block| {
        // At least one for each, so that few are looked at.
        words += count_words(&plain_text(from_ref(*block))).max(1);
        words < MIN_SENTENCE && own.is_some_and(|own| only_links_to(block, own))
    });
    &blocks[..blocks.len() - links.count()]
}

/// Whether a block is a paragraph with nothing but links to this page.
fn only_links_to(block: &Block, page: &Url) -> bool {
    let BlockKind::Paragraph { text } = &block.kind else {
        return false;
    };
    text.len() <= MAX_LINKS
        && text.iter().all(|inline| match inline {
            Inline::Link { url, .. } => same_page(url, page),
            Inline::Text(text) => text.trim().is_empty(),
            _ => false,
        })
}

/// What follows on `page` after the first place that has `line`: see `after_line`.
fn find_line<'a>(page: &'a [String], line: &str, may_be_cut: bool) -> Option<&'a [String]> {
    (0..page.len()).find_map(|n| after_line(&page[n..], line, may_be_cut))
}

/// What follows on `page` after `line`, which has to be its first lines joined. If it may be cut, it
/// can end inside one.
fn after_line<'a>(page: &'a [String], line: &str, may_be_cut: bool) -> Option<&'a [String]> {
    let mut rest = line;
    for (n, part) in page.iter().enumerate().take(MAX_JOINED) {
        if rest == part || (may_be_cut && starts_cut(part, rest)) {
            return Some(&page[n + 1..]);
        }
        rest = after_break(part, rest.strip_prefix(part.as_str())?)?;
    }
    None
}

/// What follows in a line after `part`, without what may stand between two lines. `None` when a line
/// cannot end there, such as inside a number.
fn after_break<'a>(part: &str, rest: &'a str) -> Option<&'a str> {
    let mut start = rest.char_indices().take(MAX_BREAK);
    let (end, _) = start.find(|(_, c)| c.is_alphanumeric())?;
    match rest[..end].rfind(char::is_whitespace) {
        // What stands right before a number belongs to it, such as `-`.
        Some(space) => rest[..space]
            .chars()
            .all(is_mark)
            .then(|| rest[space..].trim_start()),
        // `letters_and_numbers` leaves out the spaces between words.
        None => (end == 0 && part.ends_with(char::is_alphabetic)).then_some(rest),
    }
}

/// Whether this can follow a number without belonging to it.
fn is_mark(c: char) -> bool {
    c.is_whitespace() || ".,;:!?)]\"'”’»…–—".contains(c)
}

/// Whether `cut` is the beginning of `line`, and not cut inside a number or before its unit.
fn starts_cut(line: &str, cut: &str) -> bool {
    let Some(rest) = line.strip_prefix(cut) else {
        return false;
    };
    if !cut.ends_with(char::is_numeric) || rest.is_empty() {
        return true;
    }
    // `letters_and_numbers` keeps what stands between a number and the next word.
    let end = rest.find(char::is_alphanumeric).unwrap_or(rest.len());
    let (between, next) = rest.split_at(end);
    !between.is_empty() && between.chars().all(is_mark) && !next.starts_with(char::is_numeric)
}

/// Whether `page` has every line of `feed`, whole and in the same order. The page may be an old copy,
/// so one other word or number counts.
fn has_lines(page: &str, feed: &str) -> bool {
    let mut page = page.lines().map(letters_and_numbers);
    let feed = feed.lines().map(letters_and_numbers);
    feed.filter(|line| !line.is_empty())
        .all(|line| page.any(|other| other == line))
}

/// Whether a page has a notice and almost nothing else.
fn is_bot_check(page: &[Block], url: &Url) -> bool {
    let text = plain_text(page);
    if letters(&text).len() >= SHORT_ARTICLE {
        return false;
    }
    // Each piece is reduced to letters once: a page can have millions of pieces without any.
    let is = |text: &str, notices: &[&str]| notices.iter().any(|notice| matches(text, notice));
    let host = letters(url.host_str().unwrap_or_default());
    let rest: Vec<String> = text
        .lines()
        .map(letters)
        .filter(|line| *line != host)
        .collect();
    let only_short = !rest.is_empty() && rest.iter().all(|line| is(line, &SHORT_NOTICES));
    let sentences = text.lines().flat_map(|line| line.split(". "));
    let mut sentences = sentences.map(letters).filter(|text| !text.is_empty());
    only_short || sentences.any(|sentence| is(&sentence, &NOTICES))
}

/// Compares `text`, which is only letters and digits. One `*` in `pattern` stands for anything.
fn matches(text: &str, pattern: &str) -> bool {
    let Some((start, end)) = pattern.split_once('*') else {
        return text == letters(pattern);
    };
    let rest = text.strip_prefix(&letters(start));
    rest.is_some_and(|rest| rest.ends_with(&letters(end)))
}

/// How many letters and digits.
pub(super) fn count(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Letters and digits only, because spaces and marks change on the way.
pub(crate) fn letters(text: &str) -> String {
    let letters = text.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// Like `letters`, with the signs and spaces beside digits: `1.5` is not `15`, and `-3%` not `3`.
fn letters_and_numbers(line: &str) -> String {
    let words: Vec<_> = line.split_whitespace().collect();
    let (mut out, mut between) = (String::new(), String::new());
    let mut after_digit = false;
    for c in words.join(" ").chars() {
        if c.is_alphanumeric() {
            if after_digit || c.is_numeric() {
                out.push_str(&between);
            }
            between.clear();
            out.extend(c.to_lowercase());
            after_digit = c.is_numeric();
        } else {
            between.push(c);
        }
    }
    if after_digit {
        out.push_str(&between);
    }
    out
}

// The introduction

/// Adds the paragraphs and lists between the title and the start of `article`, which
/// `dom_smoothie` often loses. `page` is what the page shows, and `title` is its `<title>`. A
/// heading there is an introduction too. The `description` of the page may also stand above the title.
fn add_introduction(article: &mut Vec<Block>, page: Vec<Block>, title: &str, description: &str) {
    let starts = |block: &Block, first: &str| text_of(block).lines().any(|l| letters(l) == first);
    let text = plain_text(article);
    let Some(first) = text.lines().map(letters).find(|line| is_long(line)) else {
        return;
    };
    let Some(end) = page.iter().position(|block| starts(block, &first)) else {
        return;
    };
    let title = Title::new(title);
    let heading = page[..end].iter().rposition(|block| title.is(block));
    let description = letters(description);
    let describes = |block: &Block| is_long(&description) && letters_of(block) == description;

    let start = article.iter().position(|block| starts(block, &first));
    let before = &article[..start.unwrap_or_default()];
    let mut places = places(before, &page[..end]).into_iter().peekable();
    let mut known: HashSet<String> = text.lines().map(letters).collect();
    let mut after_image = false;
    let mut all = vec![];
    let mut rest = take(article).into_iter();
    for (place, block) in page.into_iter().enumerate().take(end) {
        if heading.is_none_or(|heading| place <= heading) && !describes(&block) {
            continue;
        }
        let is_credit = after_image && is_credit(&block);
        after_image = is_credit || matches!(block.kind, BlockKind::Image { .. });
        if is_credit || !is_introduction(&block, &mut known) {
            continue;
        }
        while places.next_if(|before| *before < place).is_some() {
            all.extend(rest.next());
        }
        all.push(match block.kind {
            BlockKind::Heading { text, .. } => Block {
                kind: BlockKind::Paragraph { text },
                ..block
            },
            _ => block,
        });
    }
    all.extend(rest);
    *article = all;
}

/// Where each of `blocks` is in `page`. One that is not there gets the place of the next.
fn places(blocks: &[Block], page: &[Block]) -> Vec<usize> {
    let key = |block: &Block| {
        let text = match &block.kind {
            BlockKind::Image { src, .. } => src.to_string(),
            _ => letters_of(block),
        };
        (discriminant(&block.kind), text)
    };
    let mut found: HashMap<_, Vec<usize>> = HashMap::new();
    for (place, block) in page.iter().enumerate() {
        found.entry(key(block)).or_default().push(place);
    }
    // From the end, because the same text may also stand above the title.
    let mut next = page.len();
    let mut places = vec![next; blocks.len()];
    for (place, block) in places.iter_mut().zip(blocks).rev() {
        if let Some(same) = found.get(&key(block)) {
            let before = same.partition_point(|place| *place < next);
            next = same[..before].last().copied().unwrap_or(next);
        }
        *place = next;
    }
    places
}

/// Whether a block says something new and is not mostly links. Adds its lines to `known`.
fn is_introduction(block: &Block, known: &mut HashSet<String>) -> bool {
    if !matches!(
        block.kind,
        BlockKind::Paragraph { .. } | BlockKind::List { .. } | BlockKind::Heading { .. }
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

/// The outermost formulas with a hidden part. `convert` reads a formula at once, without asking
/// about its parts, so the whole formula is left out.
fn formulas_with_hidden_parts(page: &Document) -> HashSet<NodeId> {
    let mut hidden = HashSet::new();
    let mut inner = HashSet::new();
    for formula in page.select("math").nodes() {
        // Its parts were looked at already.
        if inner.contains(&formula.id) {
            continue;
        }
        for part in formula.descendants_it() {
            if part.has_name("math") {
                inner.insert(part.id);
            }
            if hides(&part) {
                hidden.insert(formula.id);
            }
        }
    }
    hidden
}

/// Whether an element is hidden with everything inside. Style sheets are not read.
pub(super) fn hides(node: &NodeRef) -> bool {
    node.has_attr("hidden")
        || attribute_is(node, "aria-hidden", "true")
        || node.has_name("dialog") && !node.has_attr("open")
        || node.attr("style").is_some_and(|style| style_hides(&style))
}

pub(super) fn attribute_is(node: &NodeRef, name: &str, wanted: &str) -> bool {
    let value = node.attr(name);
    value.is_some_and(|value| value.trim().eq_ignore_ascii_case(wanted))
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
        rule.split_once(':').is_some_and(|(name, value)| {
            let value = value.split_once('!').map_or(value, |(value, _)| value);
            matches!(
                (name.trim(), value.trim()),
                ("display", "none") | ("visibility", "hidden" | "collapse")
            )
        })
    })
}

pub(super) fn text_of(block: &Block) -> String {
    plain_text(from_ref(block))
}

pub(super) fn letters_of(block: &Block) -> String {
    letters(&text_of(block))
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
                let text = letters_of(block);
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
            !JUNK.contains(&letters_of(block))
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
