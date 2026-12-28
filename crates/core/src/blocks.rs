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
    let mut is_cut = is_full && remove_media(blocks);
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

/// Removes images, videos and audio, and what is empty without them. Returns whether there were any.
fn remove_media(blocks: &mut Vec<Block>) -> bool {
    let mut is_cut = false;
    blocks.retain_mut(|block| match &mut block.kind {
        BlockKind::Image { .. } | BlockKind::Video { .. } | BlockKind::Audio { .. } => {
            is_cut = true;
            false
        }
        BlockKind::Quote { blocks } => {
            is_cut |= remove_media(blocks);
            !blocks.is_empty()
        }
        BlockKind::Collapsible { blocks, .. } => {
            is_cut |= remove_media(blocks);
            true
        }
        BlockKind::List { items, .. } => {
            items.retain_mut(|item| {
                is_cut |= remove_media(item);
                !item.is_empty()
            });
            !items.is_empty()
        }
        BlockKind::Paragraph { .. }
        | BlockKind::Heading { .. }
        | BlockKind::Code { .. }
        | BlockKind::Table { .. }
        | BlockKind::Divider => true,
    });
    is_cut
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
    let count = |block: &Block| match &block.kind {
        BlockKind::Image { .. } => 1,
        BlockKind::Quote { blocks } | BlockKind::Collapsible { blocks, .. } => count_images(blocks),
        BlockKind::List { items, .. } => items.iter().map(|item| count_images(item)).sum(),
        _ => 0,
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
