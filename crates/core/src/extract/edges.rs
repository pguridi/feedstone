//! Cleans the first and last blocks of an article, which often are not part of it.

use std::slice::from_ref;

use url::Url;

use super::around::is_by;
use super::choose::letters;
use super::metadata::same_site;
use crate::blocks::{Block, BlockKind, Inline, plain_text};

/// Paragraphs with at least this many letters are real text.
const MIN_TEXT: usize = 80;
/// Notes about the author are shorter.
const MAX_NOTE: usize = 600;
/// Shorter titles can be the start of a real line.
const MIN_TITLE: usize = 10;
/// Shorter lines can only announce something, or ask for a letter.
const MAX_LINE: usize = 100;
const MAX_LABEL: usize = 30;

pub(super) fn clean_edges(blocks: &mut Vec<Block>, url: &Url, title: &str, authors: &[String]) {
    let mut texts = (0..blocks.len()).filter(|place| is_text(&blocks[*place]));
    // The first one may be the introduction, with dates and names below it.
    let Some(start) = texts.next().map(|first| texts.next().unwrap_or(first)) else {
        return;
    };
    let title = letters(title);
    let mut place = 0;
    blocks.retain(|block| {
        place += 1;
        place > start || !is_heading_line(block, &title, authors)
    });
    drop_leftovers(blocks, url, authors);
    // Once is enough, and looking through the whole article again and again would take long.
    if is_repeated(blocks) {
        blocks.pop();
        drop_leftovers(blocks, url, authors);
    }
}

/// Drops the last blocks that are not part of the text, but never all of it.
fn drop_leftovers(blocks: &mut Vec<Block>, url: &Url, authors: &[String]) {
    let mut texts = blocks.iter().filter(|block| is_text(block)).count();
    while let Some(last) = blocks.last()
        && texts > 1
        && is_leftover(last, url, authors)
    {
        texts -= usize::from(is_text(last));
        blocks.pop();
    }
}

/// Whether only the last paragraph was already there, as on pages with a summary for visitors who
/// cannot read on.
fn is_repeated(blocks: &[Block]) -> bool {
    let known = |place: usize| {
        let text = text_of(&blocks[place]);
        count(&text) >= MIN_TEXT && blocks[..place].iter().any(|block| text_of(block) == text)
    };
    let last = blocks.len().saturating_sub(1);
    last > 0 && known(last) && !known(last - 1)
}

/// Whether a block above the text repeats the title, or says who wrote it and when. The reader
/// shows those itself.
fn is_heading_line(block: &Block, title: &str, authors: &[String]) -> bool {
    let text = text_of(block);
    let all = letters(&text);
    match block.kind {
        BlockKind::Heading { .. } => all.len() >= MIN_TITLE && all == title,
        BlockKind::Paragraph { .. } => {
            let by = |author: &String| {
                let rest = all.len().saturating_sub(letters(author).len());
                let is_short = rest <= 10 || all.len() <= MAX_LINE && has_year(&text);
                is_short && is_by(&text, author)
            };
            all.len() >= MIN_TITLE && all == title || is_date_line(&text) || authors.iter().any(by)
        }
        _ => false,
    }
}

fn has_year(text: &str) -> bool {
    let mut numbers = text.split(|c: char| !c.is_ascii_digit());
    numbers
        .any(|number| number.len() == 4 && (number.starts_with("19") || number.starts_with("20")))
}

/// Whether a line is mostly a date or a number, such as "Updated: 27.12.2026 | 20:03".
fn is_date_line(text: &str) -> bool {
    let digits = text.chars().filter(char::is_ascii_digit).count();
    let all = count(text);
    digits > 4 && (digits == all || has_year(text) && digits * 10 >= all * 3)
}

/// Whether the last block says nothing by itself, only leads to other pages of the site, or is about
/// the author.
fn is_leftover(block: &Block, url: &Url, authors: &[String]) -> bool {
    match &block.kind {
        BlockKind::Heading { .. } | BlockKind::Divider => true,
        BlockKind::Paragraph { text } => {
            let all = text_of(block);
            only_links(text, url)
                || count(&all) <= MAX_LABEL && all.trim_end().ends_with(':')
                || count(&all) <= MAX_LINE && asks_for_mail(text)
                || count(&all) <= MAX_NOTE && authors.iter().any(|author| is_by(&all, author))
        }
        BlockKind::List { items, .. } => items.iter().flatten().all(
            |block| matches!(&block.kind, BlockKind::Paragraph { text } if only_links(text, url)),
        ),
        _ => false,
    }
}

/// Whether a line has a link to write to somebody.
fn asks_for_mail(text: &[Inline]) -> bool {
    text.iter().any(|inline| match inline {
        Inline::Link { url, .. } => url.scheme() == "mailto",
        Inline::Strong(text) | Inline::Emphasis(text) => asks_for_mail(text),
        _ => false,
    })
}

/// Whether all letters are in links to other pages of the site.
fn only_links(text: &[Inline], url: &Url) -> bool {
    let mut linked = false;
    let rest = text.iter().all(|inline| match inline {
        Inline::Link { url: to, .. } => {
            linked = true;
            same_site(to, url)
        }
        Inline::Text(text) => !text.contains(char::is_alphanumeric),
        Inline::LineBreak => true,
        _ => false,
    });
    linked && rest
}

fn is_text(block: &Block) -> bool {
    count(&text_of(block)) >= MIN_TEXT
}

fn text_of(block: &Block) -> String {
    plain_text(from_ref(block))
}

fn count(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}
