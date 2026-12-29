//! Article content as blocks, the only form in which it leaves core.

use serde::{Deserialize, Serialize};
use url::Url;

/// Version of the stored form of [`Block`]. Raise it when old blocks can no longer be read.
pub const BLOCK_FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Block {
    /// Position within this article version, counting nested blocks in reading order.
    pub id: u32,
    pub kind: BlockKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum BlockKind {
    Paragraph {
        text: Vec<Inline>,
    },
    Heading {
        level: u8,
        text: Vec<Inline>,
    },
    List {
        ordered: bool,
        items: Vec<Vec<Block>>,
    },
    Quote {
        blocks: Vec<Block>,
    },
    Code {
        language: Option<String>,
        text: String,
    },
    Image {
        src: Url,
        alt: String,
        caption: Vec<Inline>,
    },
    Table {
        rows: Vec<Vec<Cell>>,
    },
    Divider,
    Collapsible {
        summary: Vec<Inline>,
        blocks: Vec<Block>,
    },
    Video {
        src: VideoRef,
    },
    /// The UI does not get its address, which can be that of an episode.
    #[cfg_attr(feature = "ts", ts(type = "Record<string, never>"))]
    Audio {
        src: Url,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Cell {
    pub header: bool,
    pub text: Vec<Inline>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum VideoRef {
    YouTube { id: String },
    File { src: Url },
    Link { url: Url },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Inline {
    Text(String),
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Code(String),
    Link { url: Url, text: Vec<Inline> },
    LineBreak,
    Sub(Vec<Inline>),
    Sup(Vec<Inline>),
}

/// Gives every block its ID.
pub(crate) fn number(blocks: &mut [Block]) {
    number_from(blocks, &mut 0);
}

fn number_from(blocks: &mut [Block], next: &mut u32) {
    for block in blocks {
        block.id = *next;
        *next += 1;
        match &mut block.kind {
            BlockKind::List { items, .. } => {
                items.iter_mut().for_each(|item| number_from(item, next));
            }
            BlockKind::Quote { blocks } | BlockKind::Collapsible { blocks, .. } => {
                number_from(blocks, next);
            }
            BlockKind::Paragraph { .. }
            | BlockKind::Heading { .. }
            | BlockKind::Code { .. }
            | BlockKind::Image { .. }
            | BlockKind::Table { .. }
            | BlockKind::Divider
            | BlockKind::Video { .. }
            | BlockKind::Audio { .. } => {}
        }
    }
}

/// Gives back the memory that lists and code no longer need after growing. Pieces of text have no
/// spare room, except in captions.
pub(crate) fn drop_spare_room(blocks: &mut Vec<Block>) {
    blocks.shrink_to_fit();
    for block in blocks {
        match &mut block.kind {
            BlockKind::List { items, .. } => {
                items.shrink_to_fit();
                items.iter_mut().for_each(drop_spare_room);
            }
            BlockKind::Quote { blocks } | BlockKind::Collapsible { blocks, .. } => {
                drop_spare_room(blocks);
            }
            BlockKind::Code { text, .. } => text.shrink_to_fit(),
            BlockKind::Image { caption, .. } => caption.shrink_to_fit(),
            BlockKind::Table { rows } => {
                rows.shrink_to_fit();
                rows.iter_mut().for_each(Vec::shrink_to_fit);
            }
            BlockKind::Paragraph { .. }
            | BlockKind::Heading { .. }
            | BlockKind::Divider
            | BlockKind::Video { .. }
            | BlockKind::Audio { .. } => {}
        }
    }
}

/// Shortens an article to the room that is left, in bytes of memory, and takes from it what the rest
/// needs. Images and other media leave first, unless they leave `for_text` free. Returns whether
/// anything left. Spare room counts too, and `convert` leaves none.
pub(crate) fn fit(blocks: &mut Vec<Block>, room: &mut usize, for_text: usize) -> bool {
    let is_full = blocks_size(blocks) + for_text > *room;
    let mut is_cut = is_full && remove_media(blocks, &|_| true);
    let fitting = blocks.iter().map_while(|block| {
        *room = room.checked_sub(size_of::<Block>() + kind_size(&block.kind))?;
        Some(())
    });
    let fitting = fitting.count();
    is_cut |= fitting < blocks.len();
    if is_cut {
        blocks.truncate(fitting);
        blocks.shrink_to_fit();
        number(blocks);
    }
    is_cut
}

/// Removes the images, videos and audio that `goes` picks, and what is empty without them. Returns
/// whether there were any.
fn remove_media(blocks: &mut Vec<Block>, goes: &dyn Fn(&BlockKind) -> bool) -> bool {
    let mut is_cut = false;
    // Whether something is left. What was empty before stays as it is.
    let mut keeps = |blocks: &mut Vec<Block>| {
        let was_cut = remove_media(blocks, goes);
        is_cut |= was_cut;
        !was_cut || !blocks.is_empty()
    };
    let mut is_media_cut = false;
    blocks.retain_mut(|block| match &mut block.kind {
        kind @ (BlockKind::Image { .. } | BlockKind::Video { .. } | BlockKind::Audio { .. }) => {
            let goes = goes(kind);
            is_media_cut |= goes;
            !goes
        }
        BlockKind::Quote { blocks } => keeps(blocks),
        BlockKind::Collapsible { blocks, .. } => {
            keeps(blocks);
            true
        }
        BlockKind::List { items, .. } => {
            let count = items.len();
            items.retain_mut(&mut keeps);
            items.len() == count || !items.is_empty()
        }
        BlockKind::Paragraph { .. }
        | BlockKind::Heading { .. }
        | BlockKind::Code { .. }
        | BlockKind::Table { .. }
        | BlockKind::Divider => true,
    });
    is_cut | is_media_cut
}

/// Removes the links that `goes` picks, and keeps their text. Media at such an address leave.
/// Returns whether there were any.
pub(crate) fn remove_links(blocks: &mut Vec<Block>, goes: &dyn Fn(&Url) -> bool) -> bool {
    let has_media = remove_media(blocks, &|kind| match kind {
        BlockKind::Image { src, .. } | BlockKind::Audio { src } => goes(src),
        BlockKind::Video { src } => match src {
            VideoRef::File { src: url } | VideoRef::Link { url } => goes(url),
            VideoRef::YouTube { .. } => false,
        },
        _ => false,
    });
    if has_media {
        number(blocks);
    }
    has_media | unlink_blocks(blocks, goes)
}

fn unlink_blocks(blocks: &mut [Block], goes: &dyn Fn(&Url) -> bool) -> bool {
    change_words(blocks, &mut |words| match words {
        Words::Inlines(text) => unlink(text, goes),
        Words::Plain(_) => false,
    })
}

/// Takes away the two signs that force a direction on all that follows, whatever its letters are: a text
/// can then read as something else, such as the name of a file. The other signs stay.
///
/// Arabic and Hebrew texts put U+202D around a phone number, whose parts would change places without
/// it. U+202A does the same there and forces nothing. U+202E has no such stand-in: after U+202B,
/// "123.exe" still reads "exe.123". Returns whether there were any.
pub(crate) fn remove_forced_direction(blocks: &mut [Block]) -> bool {
    fn clean(text: &mut String) -> bool {
        let is_forced = |c| matches!(c, '\u{202d}' | '\u{202e}');
        let has_any = text.contains(is_forced);
        if has_any {
            *text = text.replace('\u{202d}', "\u{202a}").replace('\u{202e}', "");
        }
        has_any
    }
    fn clean_inlines(text: &mut [Inline]) -> bool {
        text.iter_mut().fold(false, |changed, inline| {
            changed
                | match inline {
                    Inline::Text(text) | Inline::Code(text) => clean(text),
                    Inline::Strong(text)
                    | Inline::Emphasis(text)
                    | Inline::Sub(text)
                    | Inline::Sup(text)
                    | Inline::Link { text, .. } => clean_inlines(text),
                    Inline::LineBreak => false,
                }
        })
    }
    change_words(blocks, &mut |words| match words {
        Words::Inlines(text) => clean_inlines(text),
        Words::Plain(text) => clean(text),
    })
}

/// What a block says.
enum Words<'a> {
    Inlines(&'a mut Vec<Inline>),
    /// Code, or the description of an image.
    Plain(&'a mut String),
}

/// Passes all words of the blocks to `change`, which tells whether it changed them. Returns whether it
/// did so for any.
fn change_words(blocks: &mut [Block], change: &mut dyn FnMut(Words) -> bool) -> bool {
    let mut is_changed = false;
    for block in blocks {
        is_changed |= match &mut block.kind {
            BlockKind::Paragraph { text } | BlockKind::Heading { text, .. } => {
                change(Words::Inlines(text))
            }
            BlockKind::Image { alt, caption, .. } => {
                change(Words::Plain(alt)) | change(Words::Inlines(caption))
            }
            BlockKind::List { items, .. } => items
                .iter_mut()
                .fold(false, |changed, item| changed | change_words(item, change)),
            BlockKind::Quote { blocks } => change_words(blocks, change),
            BlockKind::Collapsible { summary, blocks } => {
                change(Words::Inlines(summary)) | change_words(blocks, change)
            }
            BlockKind::Table { rows } => rows.iter_mut().flatten().fold(false, |changed, cell| {
                changed | change(Words::Inlines(&mut cell.text))
            }),
            BlockKind::Code { text, .. } => change(Words::Plain(text)),
            BlockKind::Divider | BlockKind::Video { .. } | BlockKind::Audio { .. } => false,
        };
    }
    is_changed
}

fn unlink(text: &mut Vec<Inline>, goes: &dyn Fn(&Url) -> bool) -> bool {
    let mut is_changed = false;
    for inline in &mut *text {
        is_changed |= match inline {
            Inline::Strong(text)
            | Inline::Emphasis(text)
            | Inline::Sub(text)
            | Inline::Sup(text)
            | Inline::Link { text, .. } => unlink(text, goes),
            Inline::Text(_) | Inline::Code(_) | Inline::LineBreak => false,
        };
    }
    let is_gone = |inline: &Inline| matches!(inline, Inline::Link { url, .. } if goes(url));
    let Some(first) = text.iter().position(is_gone) else {
        return is_changed;
    };
    for inline in text.split_off(first) {
        match inline {
            Inline::Link { url, text: words } if goes(&url) => text.extend(words),
            inline => text.push(inline),
        }
    }
    true
}

/// The memory that blocks take. Many are tiny, so their text says little about it.
fn blocks_size(blocks: &Vec<Block>) -> usize {
    let inside = blocks.iter().map(|block| kind_size(&block.kind));
    blocks.capacity() * size_of::<Block>() + inside.sum::<usize>()
}

/// What a block takes besides itself.
fn kind_size(kind: &BlockKind) -> usize {
    match kind {
        BlockKind::Paragraph { text } | BlockKind::Heading { text, .. } => inlines_size(text),
        BlockKind::List { items, .. } => {
            let inside = items.iter().map(blocks_size);
            items.capacity() * size_of::<Vec<Block>>() + inside.sum::<usize>()
        }
        BlockKind::Quote { blocks } => blocks_size(blocks),
        BlockKind::Code { language, text } => {
            language.as_ref().map_or(0, String::capacity) + text.capacity()
        }
        BlockKind::Image { src, alt, caption } => {
            src.as_str().len() + alt.capacity() + inlines_size(caption)
        }
        BlockKind::Table { rows } => {
            let cells = rows.iter().map(|row| {
                let inside = row.iter().map(|cell| inlines_size(&cell.text));
                row.capacity() * size_of::<Cell>() + inside.sum::<usize>()
            });
            rows.capacity() * size_of::<Vec<Cell>>() + cells.sum::<usize>()
        }
        BlockKind::Divider => 0,
        BlockKind::Collapsible { summary, blocks } => inlines_size(summary) + blocks_size(blocks),
        BlockKind::Video { src } => match src {
            VideoRef::YouTube { id } => id.capacity(),
            VideoRef::File { src: url } | VideoRef::Link { url } => url.as_str().len(),
        },
        BlockKind::Audio { src } => src.as_str().len(),
    }
}

fn inlines_size(text: &Vec<Inline>) -> usize {
    let inside = text.iter().map(|inline| match inline {
        Inline::Text(text) | Inline::Code(text) => text.capacity(),
        Inline::LineBreak => 0,
        Inline::Strong(text) | Inline::Emphasis(text) | Inline::Sub(text) | Inline::Sup(text) => {
            inlines_size(text)
        }
        Inline::Link { url, text } => url.as_str().len() + inlines_size(text),
    });
    text.capacity() * size_of::<Inline>() + inside.sum::<usize>()
}

/// How many images there are, also inside other blocks.
pub(crate) fn count_images(blocks: &[Block]) -> usize {
    count(blocks, |kind| matches!(kind, BlockKind::Image { .. }))
}

/// Whether there is something to look at or listen to, also inside other blocks.
pub(crate) fn has_media(blocks: &[Block]) -> bool {
    let is_media = |kind: &BlockKind| {
        matches!(
            kind,
            BlockKind::Image { .. } | BlockKind::Video { .. } | BlockKind::Audio { .. }
        )
    };
    count(blocks, is_media) > 0
}

fn count(blocks: &[Block], is_wanted: fn(&BlockKind) -> bool) -> usize {
    let count = |block: &Block| match &block.kind {
        BlockKind::Quote { blocks } | BlockKind::Collapsible { blocks, .. } => {
            count(blocks, is_wanted)
        }
        BlockKind::List { items, .. } => items.iter().map(|item| count(item, is_wanted)).sum(),
        kind => usize::from(is_wanted(kind)),
    };
    blocks.iter().map(count).sum()
}

/// The readable text: one line per block, list item, table row or line break, and a tab between
/// cells. Captions are included; image descriptions and links are not.
pub fn plain_text(blocks: &[Block]) -> String {
    let mut out = String::new();
    push_blocks(blocks, &mut out);
    out.truncate(out.trim_end().len());
    out
}

/// The addresses of the first pictures, at most so many, also inside other blocks.
pub(crate) fn first_images(blocks: &[Block], most: usize) -> Vec<&Url> {
    let mut found = vec![];
    for block in blocks {
        if found.len() >= most {
            break;
        }
        let left = most - found.len();
        match &block.kind {
            BlockKind::Image { src, .. } => found.push(src),
            BlockKind::List { items, .. } => {
                found.extend(
                    items
                        .iter()
                        .flat_map(|item| first_images(item, left))
                        .take(left),
                );
            }
            BlockKind::Quote { blocks } | BlockKind::Collapsible { blocks, .. } => {
                found.extend(first_images(blocks, left));
            }
            _ => {}
        }
    }
    found
}

/// What the pictures show, in the words of whoever made the page.
pub(crate) fn descriptions(blocks: &[Block]) -> Vec<&str> {
    let mut found = vec![];
    for block in blocks {
        match &block.kind {
            BlockKind::Image { alt, .. } => found.push(alt.as_str()),
            BlockKind::List { items, .. } => {
                found.extend(items.iter().flat_map(|item| descriptions(item)));
            }
            BlockKind::Quote { blocks } | BlockKind::Collapsible { blocks, .. } => {
                found.extend(descriptions(blocks));
            }
            BlockKind::Paragraph { .. }
            | BlockKind::Heading { .. }
            | BlockKind::Code { .. }
            | BlockKind::Table { .. }
            | BlockKind::Divider
            | BlockKind::Video { .. }
            | BlockKind::Audio { .. } => {}
        }
    }
    found
}

fn push_blocks(blocks: &[Block], out: &mut String) {
    for block in blocks {
        match &block.kind {
            BlockKind::Paragraph { text }
            | BlockKind::Heading { text, .. }
            | BlockKind::Image { caption: text, .. } => push_line(text, out),
            BlockKind::List { items, .. } => items.iter().for_each(|item| push_blocks(item, out)),
            BlockKind::Quote { blocks } => push_blocks(blocks, out),
            BlockKind::Code { text, .. } => {
                out.push_str(text);
                out.push('\n');
            }
            BlockKind::Table { rows } => {
                for row in rows {
                    for (n, cell) in row.iter().enumerate() {
                        if n > 0 {
                            out.push('\t');
                        }
                        push_inlines(&cell.text, out);
                    }
                    out.push('\n');
                }
            }
            BlockKind::Collapsible { summary, blocks } => {
                push_line(summary, out);
                push_blocks(blocks, out);
            }
            BlockKind::Divider | BlockKind::Video { .. } | BlockKind::Audio { .. } => {}
        }
    }
}

fn push_line(text: &[Inline], out: &mut String) {
    if !text.is_empty() {
        push_inlines(text, out);
        out.push('\n');
    }
}

pub(crate) fn push_inlines<'a>(text: impl IntoIterator<Item = &'a Inline>, out: &mut String) {
    for inline in text {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::LineBreak => out.push('\n'),
            Inline::Strong(text)
            | Inline::Emphasis(text)
            | Inline::Sub(text)
            | Inline::Sup(text)
            | Inline::Link { text, .. } => push_inlines(text, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Block {
        let kind = BlockKind::Image {
            src: Url::parse("https://a.example/x.png").unwrap(),
            alt: String::new(),
            caption: vec![],
        };
        Block { id: 0, kind }
    }

    fn paragraph(text: &str) -> Block {
        let text = vec![Inline::Text(text.to_string())];
        let kind = BlockKind::Paragraph { text };
        Block { id: 0, kind }
    }

    /// An article with images inside other blocks.
    fn article() -> Vec<Block> {
        let quote = BlockKind::Quote {
            blocks: vec![image(), paragraph("two")],
        };
        let list = BlockKind::List {
            ordered: false,
            items: vec![vec![image()], vec![paragraph("three"), image()]],
        };
        let mut blocks = vec![image(), paragraph("one")];
        blocks.extend([quote, list].map(|kind| Block { id: 0, kind }));
        number(&mut blocks);
        blocks
    }

    #[test]
    fn media_leave_before_text() {
        let mut blocks = article();
        let mut room = 1_000_000;
        assert!(!fit(&mut blocks, &mut room, 0));
        assert_eq!(blocks, article());
        assert!(room < 1_000_000);

        // Only media have to leave room for the text of later articles.
        let mut room = 1_000_000;
        assert!(fit(&mut blocks, &mut room, 1_000_000));
        assert_eq!(plain_text(&blocks), "one\ntwo\nthree");
        assert_eq!(
            blocks.iter().map(|block| block.id).collect::<Vec<_>>(),
            [0, 1, 3]
        );
        let rest = blocks.clone();
        assert!(!fit(&mut blocks, &mut room, 1_000_000));
        assert_eq!(blocks, rest);
    }

    #[test]
    fn links_leave_from_every_kind_of_block_and_their_text_stays() {
        let own = Url::parse("https://a.example/feed").unwrap();
        let other = Url::parse("https://b.example/").unwrap();
        let link = |url: &Url, text| Inline::Link {
            url: url.clone(),
            text: vec![Inline::Text(text)],
        };
        let text = || {
            let inside = vec![link(&own, "a".into()), link(&other, "b".into())];
            vec![Inline::Strong(inside), link(&own, "c".into())]
        };
        let block = |kind| Block { id: 0, kind };
        let paragraph = || block(BlockKind::Paragraph { text: text() });
        let media = |src: &Url| {
            [
                BlockKind::Image {
                    src: src.clone(),
                    alt: String::new(),
                    caption: text(),
                },
                BlockKind::Audio { src: src.clone() },
                BlockKind::Video {
                    src: VideoRef::File { src: src.clone() },
                },
                BlockKind::Video {
                    src: VideoRef::Link { url: src.clone() },
                },
            ]
            .map(block)
        };
        let cell = Cell {
            header: false,
            text: text(),
        };
        let mut blocks = vec![
            paragraph(),
            block(BlockKind::Heading {
                level: 2,
                text: text(),
            }),
            block(BlockKind::List {
                ordered: false,
                items: vec![vec![paragraph()]],
            }),
            block(BlockKind::Quote {
                blocks: vec![paragraph()],
            }),
            block(BlockKind::Table {
                rows: vec![vec![cell]],
            }),
            block(BlockKind::Collapsible {
                summary: text(),
                blocks: vec![paragraph()],
            }),
        ];
        blocks.extend(media(&own));
        blocks.extend(media(&other));
        number(&mut blocks);
        assert!(remove_links(&mut blocks, &|url| *url == own));
        let left = serde_json::to_string(&blocks).unwrap();
        assert!(!left.contains(own.as_str()), "{left}");
        // Eight in text and four media.
        assert_eq!(left.matches(other.as_str()).count(), 12);
        assert_eq!(plain_text(&blocks), ["abc"; 8].join("\n"));
        assert_eq!(blocks.last().unwrap().id, 12);
        assert!(!remove_links(&mut blocks, &|url| *url == own));
    }

    #[test]
    fn text_is_cut_where_the_room_ends() {
        let mut blocks: Vec<_> = (0..10).map(|_| paragraph(&"a".repeat(1_000))).collect();
        let mut room = 5_000;
        assert!(fit(&mut blocks, &mut room, 0));
        assert!((2..5).contains(&blocks.len()) && room < 2_000);
        assert!(fit(&mut blocks, &mut 0, 0));
        assert!(blocks.is_empty());
    }

    #[test]
    fn short_list_items_count_with_their_memory() {
        let items = (0..1_000).map(|_| vec![paragraph("a")]).collect();
        let kind = BlockKind::List {
            ordered: false,
            items,
        };
        let mut room = 1_000_000;
        fit(&mut vec![Block { id: 0, kind }], &mut room, 0);
        assert!(room < 1_000_000 - 1_000 * size_of::<Block>());
    }
}
