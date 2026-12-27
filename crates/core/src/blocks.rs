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

fn push_inlines(text: &[Inline], out: &mut String) {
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
