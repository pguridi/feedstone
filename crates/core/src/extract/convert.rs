//! Converts HTML to blocks through an allowlist.

use std::mem::take;

use dom_smoothie::dom_query::{Element, NodeRef};
use url::Url;

use super::scan::{Scanner, Token, is_text_only};
use super::{Document, NodeId, parse_page};
use crate::blocks::{Block, BlockKind, Cell, Inline, VideoRef, number};

/// Elements deeper than this only give their text.
const MAX_DEPTH: usize = 100;
/// Lists, quotes and similar inside each other. Keeps stored JSON within what `serde_json` reads.
const MAX_CONTAINERS: usize = 16;
/// Total length of all links, because one link can be repeated in many paragraphs.
const MAX_LINK_BYTES: usize = 16_000_000;

/// Converts a parsed page. `keep` is asked about every element and piece of text; when it says
/// no, that part is left out with everything inside.
pub fn convert(doc: &Document, base: &Url, keep: &dyn Fn(NodeId) -> bool) -> Vec<Block> {
    let mut converter = Converter {
        base,
        keep,
        frames: vec![Frame::new(FrameKind::Plain)],
        runs: vec![],
        links: vec![],
        link_bytes: 0,
        picture: None,
        style: Style::default(),
    };
    walk(
        doc.root(),
        &mut converter,
        Converter::enter,
        Converter::leave,
    );
    converter.flush();
    let mut blocks = converter.frames.pop().map_or(vec![], |frame| frame.blocks);
    number(&mut blocks);
    blocks
}

/// Converts HTML that is all content, such as a feed item.
pub fn convert_html(html: &str, base: &Url) -> Vec<Block> {
    let doc = parse_page(html).or_else(|_| parse_page(&strip_tags(html)));
    doc.map_or(vec![], |doc| convert(&doc, base, &|_| true))
}

/// The page as text with nothing but paragraph breaks, for pages that are not safe to parse.
/// Character references stay as they are.
fn strip_tags(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut scanner = Scanner::new(html, &lower);
    let mut out = String::new();
    while let Some(token) = scanner.next(false) {
        match token {
            // Pieces of text joined together must not become a tag.
            Token::Text(text) => out.push_str(&text.replace('<', "&lt;")),
            Token::Start(tag) if is_text_only(tag.name) => {
                scanner.skip_text_only(tag.name);
            }
            Token::Start(tag) | Token::End(tag) => {
                if is_separate(tag.name) && !out.ends_with("<p>") {
                    out.push_str("<p>");
                }
            }
        }
    }
    out
}

/// Dropped with everything inside.
fn is_dropped(name: &str) -> bool {
    matches!(
        name,
        "applet"
            | "button"
            | "canvas"
            | "datalist"
            | "embed"
            | "form"
            | "head"
            | "input"
            | "noembed"
            | "noframes"
            | "object"
            | "script"
            | "select"
            | "style"
            | "svg"
            | "template"
            | "textarea"
            | "title"
    )
}

/// Tags whose text stands apart from the text around them.
fn is_separate(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "caption"
            | "center"
            | "dd"
            | "details"
            | "dialog"
            | "dir"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hgroup"
            | "hr"
            | "legend"
            | "li"
            | "main"
            | "menu"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "search"
            | "section"
            | "summary"
            | "table"
            | "td"
            | "th"
            | "tr"
            | "ul"
    )
}

/// Formatting in effect. Repeated tags add nothing, so the output stays shallow.
#[derive(Clone, Copy, Default, PartialEq)]
struct Style {
    /// Index into `Converter::links`.
    link: Option<usize>,
    strong: bool,
    emphasis: bool,
    sub: bool,
    sup: bool,
    code: bool,
}

struct Run {
    style: Style,
    /// `None` is a line break.
    text: Option<String>,
}

enum FrameKind {
    /// The page itself.
    Plain,
    Item,
    Quote,
    List {
        ordered: bool,
        items: Vec<Vec<Block>>,
    },
    Collapsible {
        summary: Vec<Inline>,
    },
    Figure {
        caption: Vec<Inline>,
    },
    /// `blocks` holds what a cell cannot: images and the table's caption.
    Table {
        rows: Vec<Vec<Cell>>,
    },
    /// These collect text only.
    Heading {
        level: u8,
    },
    Summary,
    Caption,
    Cell {
        header: bool,
    },
}

struct Frame {
    kind: FrameKind,
    blocks: Vec<Block>,
}

impl Frame {
    fn new(kind: FrameKind) -> Self {
        Self {
            kind,
            blocks: vec![],
        }
    }

    fn only_text(&self) -> bool {
        matches!(
            self.kind,
            FrameKind::Heading { .. }
                | FrameKind::Summary
                | FrameKind::Caption
                | FrameKind::Cell { .. }
        )
    }
}

/// What to undo when leaving an element.
struct Leave {
    style: Style,
    separate: bool,
    frame: bool,
}

struct Converter<'a> {
    base: &'a Url,
    keep: &'a dyn Fn(NodeId) -> bool,
    /// Never empty.
    frames: Vec<Frame>,
    /// Text of the paragraph being read.
    runs: Vec<Run>,
    links: Vec<Url>,
    link_bytes: usize,
    /// The last `<picture>` whose sources were needed, and the image found there. Kept because
    /// one can hold many images.
    picture: Option<(NodeId, Option<Url>)>,
    style: Style,
}

/// Visits everything inside `root` without recursion, because the depth is up to the page. `enter`
/// gets the depth and returns what `leave` needs, or `None` to skip what is inside.
fn walk<S, L>(
    root: NodeRef,
    state: &mut S,
    enter: impl Fn(&mut S, NodeRef, usize) -> Option<L>,
    leave: impl Fn(&mut S, L),
) {
    let mut open = vec![];
    let mut next = root.first_child();
    loop {
        if let Some(node) = next {
            if let Some(left) = enter(state, node, open.len()) {
                open.push((node, left));
                next = node.first_child();
            } else {
                next = node.next_sibling();
            }
        } else if let Some((node, left)) = open.pop() {
            leave(state, left);
            next = node.next_sibling();
        } else {
            return;
        }
    }
}

impl Converter<'_> {
    /// Returns what to do afterwards, or `None` to skip what is inside.
    fn enter(&mut self, node: NodeRef, depth: usize) -> Option<Leave> {
        if node.is_text() {
            if (self.keep)(node.id) {
                self.push_text(&node.text());
            }
            return None;
        }
        let element = node.element_ref()?;
        let name: &str = &element.name.local;
        if is_dropped(name) || !(self.keep)(node.id) {
            return None;
        }
        let mut leave = Leave {
            style: self.style,
            separate: is_separate(name),
            frame: false,
        };
        if leave.separate {
            self.flush();
        }
        let shallow = depth < MAX_DEPTH;
        match name {
            "br" => self.push_break(),
            "math" => self.push_text(&formula(node)),
            "iframe" | "img" | "video" | "audio" | "hr" => {
                if shallow {
                    self.media(name, node, &element);
                }
                return None;
            }
            // KaTeX repeats the formula for display.
            "span" if element.has_class("katex-html") => {}
            "pre" if shallow && !self.only_text() => {
                let code = code(node, self.keep);
                if !code.trim().is_empty() {
                    self.emit(BlockKind::Code {
                        language: language(node),
                        text: code,
                    });
                }
            }
            _ => {
                if shallow {
                    self.format(name, &element);
                    if let Some(kind) = self.frame_for(name, node) {
                        self.frames.push(Frame::new(kind));
                        leave.frame = true;
                    }
                }
                return Some(leave);
            }
        }
        None
    }

    fn leave(&mut self, leave: Leave) {
        if leave.frame {
            self.close_frame();
        } else if leave.separate {
            self.flush();
        }
        self.style = leave.style;
    }

    fn format(&mut self, name: &str, element: &Element) {
        match name {
            "b" | "strong" => self.style.strong = true,
            "i" | "em" | "cite" | "dfn" | "var" => self.style.emphasis = true,
            "code" | "kbd" | "samp" | "tt" | "pre" => self.style.code = true,
            "sub" => self.style.sub = true,
            "sup" => self.style.sup = true,
            "a" => {
                if let Some(url) = attribute(element, "href").and_then(|href| self.resolve(href)) {
                    self.links.push(url);
                    self.style.link = Some(self.links.len() - 1);
                }
            }
            _ => {}
        }
    }

    fn frame_for(&mut self, name: &str, node: NodeRef) -> Option<FrameKind> {
        if self.only_text() {
            return None;
        }
        let parent = &mut self.frames.last_mut()?.kind;
        let inner = match (name, parent) {
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", _) => FrameKind::Heading {
                level: name.as_bytes()[1] - b'0',
            },
            ("li", FrameKind::List { .. }) => FrameKind::Item,
            ("summary", FrameKind::Collapsible { summary }) if summary.is_empty() => {
                FrameKind::Summary
            }
            ("figcaption", FrameKind::Figure { .. }) => FrameKind::Caption,
            ("tr", FrameKind::Table { rows }) => {
                rows.push(vec![]);
                return None;
            }
            ("td" | "th", FrameKind::Table { .. }) => FrameKind::Cell {
                header: name == "th",
            },
            _ => {
                let kind = match name {
                    "ul" | "ol" | "menu" | "dir" => FrameKind::List {
                        ordered: name == "ol",
                        items: vec![],
                    },
                    "blockquote" => FrameKind::Quote,
                    "details" => FrameKind::Collapsible { summary: vec![] },
                    "figure" => FrameKind::Figure { caption: vec![] },
                    "table" if is_data_table(node) => FrameKind::Table { rows: vec![] },
                    _ => return None,
                };
                let is_item = |frame: &&Frame| matches!(frame.kind, FrameKind::Item);
                let items = self.frames.iter().filter(is_item).count();
                let fits = self.frames.len() - items <= MAX_CONTAINERS;
                // A table holds nothing that goes deeper.
                return (fits || name == "table").then_some(kind);
            }
        };
        Some(inner)
    }

    fn close_frame(&mut self) {
        let text = if self.only_text() {
            self.take_text()
        } else {
            self.flush();
            vec![]
        };
        let Some(Frame { kind, mut blocks }) = self.frames.pop() else {
            return;
        };
        let parent = self.frames.last_mut().map(|frame| &mut frame.kind);
        match (kind, parent) {
            (FrameKind::Item, Some(FrameKind::List { items, .. })) => {
                if !blocks.is_empty() {
                    items.push(blocks);
                }
            }
            (FrameKind::Quote, _) => {
                if !blocks.is_empty() {
                    self.emit(BlockKind::Quote { blocks });
                }
            }
            (FrameKind::List { ordered, items }, _) => {
                if !items.is_empty() {
                    self.emit(BlockKind::List { ordered, items });
                }
            }
            (FrameKind::Collapsible { summary }, _) => {
                if !(summary.is_empty() && blocks.is_empty()) {
                    self.emit(BlockKind::Collapsible { summary, blocks });
                }
            }
            (FrameKind::Figure { caption }, _) => {
                let mut images = blocks.iter_mut().rev();
                let place = images.find_map(|block| match &mut block.kind {
                    BlockKind::Image { caption, .. } => Some(caption),
                    _ => None,
                });
                let rest = match place {
                    Some(place) => {
                        *place = caption;
                        vec![]
                    }
                    None => caption,
                };
                blocks.into_iter().for_each(|block| self.emit(block.kind));
                self.emit_paragraph(rest);
            }
            (FrameKind::Table { mut rows }, _) => {
                blocks.into_iter().for_each(|block| self.emit(block.kind));
                rows.retain(|row| row.iter().any(|cell| !cell.text.is_empty()));
                if !rows.is_empty() {
                    self.emit(BlockKind::Table { rows });
                }
            }
            (FrameKind::Heading { level }, _) => {
                if !text.is_empty() {
                    self.emit(BlockKind::Heading { level, text });
                }
            }
            (FrameKind::Summary, Some(FrameKind::Collapsible { summary })) => *summary = text,
            (FrameKind::Caption, Some(FrameKind::Figure { caption })) => {
                if !caption.is_empty() && !text.is_empty() {
                    caption.push(Inline::LineBreak);
                }
                caption.extend(text);
            }
            (FrameKind::Cell { header }, Some(FrameKind::Table { rows })) => {
                if let Some(row) = rows.last_mut() {
                    row.push(Cell { header, text });
                }
            }
            // These are only opened inside the frames above.
            (
                FrameKind::Plain
                | FrameKind::Item
                | FrameKind::Summary
                | FrameKind::Caption
                | FrameKind::Cell { .. },
                _,
            ) => {}
        }
    }

    // Images, audio and video

    fn media(&mut self, name: &str, node: NodeRef, element: &Element) {
        let kind = match name {
            "hr" if self.only_text() => None,
            "hr" => Some(BlockKind::Divider),
            "img" => self.image(node, element),
            "iframe" => self
                .first_web(element, &["data-src", "src"])
                .and_then(|url| {
                    Some(BlockKind::Video {
                        src: VideoRef::YouTube {
                            id: youtube_id(&url)?,
                        },
                    })
                }),
            _ => self
                .first_web(element, &["src"])
                .or_else(|| from_sources(node, |source| self.first_web(source, &["src"])))
                .map(|src| match name {
                    "audio" => BlockKind::Audio { src },
                    _ => BlockKind::Video {
                        src: VideoRef::File { src },
                    },
                }),
        };
        let Some(kind) = kind else {
            return;
        };
        let fits = match &kind {
            BlockKind::Image { src, .. }
            | BlockKind::Audio { src }
            | BlockKind::Video {
                src: VideoRef::File { src },
            } => self.charge_link(src),
            _ => true,
        };
        if fits {
            if !self.only_text() {
                self.flush();
            }
            self.emit(kind);
        }
    }

    fn image(&mut self, node: NodeRef, element: &Element) -> Option<BlockKind> {
        let tiny = |name| attribute(element, name).is_some_and(|size| matches!(size, "0" | "1"));
        if tiny("width") || tiny("height") {
            return None;
        }
        // Pages that load images late keep the real one in a `data-` attribute.
        let lazy = ["data-src", "data-lazy-src", "data-original", "src"];
        let src = self
            .first_web(element, &lazy)
            .or_else(|| self.largest_web(element))
            .or_else(|| self.picture_source(node.parent()?))?;
        let alt = attribute(element, "alt").unwrap_or("");
        Some(BlockKind::Image {
            src,
            alt: alt.split_whitespace().collect::<Vec<_>>().join(" "),
            caption: vec![],
        })
    }

    fn largest_web(&self, element: &Element) -> Option<Url> {
        let set = ["data-srcset", "srcset"]
            .iter()
            .find_map(|name| attribute(element, name))?;
        self.resolve_web(largest(set)?)
    }

    fn picture_source(&mut self, parent: NodeRef) -> Option<Url> {
        if !parent.has_name("picture") {
            return None;
        }
        if let Some((id, found)) = &self.picture
            && *id == parent.id
        {
            return found.clone();
        }
        let found = from_sources(parent, |source| self.largest_web(source));
        self.picture = Some((parent.id, found.clone()));
        found
    }

    /// A link that is safe to give out: http, https or mailto.
    fn resolve(&self, link: &str) -> Option<Url> {
        let link = link.trim();
        if link.is_empty() {
            return None;
        }
        let url = self.base.join(link).ok()?;
        matches!(url.scheme(), "http" | "https" | "mailto").then_some(url)
    }

    /// The same for something to load, so without mailto.
    fn resolve_web(&self, link: &str) -> Option<Url> {
        self.resolve(link).filter(|url| url.scheme() != "mailto")
    }

    /// Returns whether there is room for another copy of this link.
    fn charge_link(&mut self, url: &Url) -> bool {
        self.link_bytes += url.as_str().len();
        self.link_bytes <= MAX_LINK_BYTES
    }

    fn first_web(&self, element: &Element, names: &[&str]) -> Option<Url> {
        names
            .iter()
            .find_map(|name| self.resolve_web(attribute(element, name)?))
    }

    // Text

    fn only_text(&self) -> bool {
        self.frames.last().is_some_and(Frame::only_text)
    }

    /// Adds text, turning each run of spaces and line ends into one space.
    fn push_text(&mut self, text: &str) {
        let mut after_space = match self.runs.last() {
            Some(Run {
                text: Some(text), ..
            }) => text.ends_with(' '),
            _ => true,
        };
        let mut added = String::new();
        for c in text.chars() {
            let space = c.is_ascii_whitespace();
            if !space {
                added.push(c);
            } else if !after_space {
                added.push(' ');
            }
            after_space = space;
        }
        if added.is_empty() {
            return;
        }
        match self.runs.last_mut() {
            Some(Run {
                style,
                text: Some(text),
            }) if *style == self.style => text.push_str(&added),
            _ => self.runs.push(Run {
                style: self.style,
                text: Some(added),
            }),
        }
    }

    fn push_break(&mut self) {
        self.trim_end();
        if !self.runs.is_empty() {
            self.runs.push(Run {
                style: self.style,
                text: None,
            });
        }
    }

    /// Removes a space at the end.
    fn trim_end(&mut self) {
        if let Some(Run {
            text: Some(text), ..
        }) = self.runs.last_mut()
        {
            text.truncate(text.trim_end_matches(' ').len());
            if text.is_empty() {
                self.runs.pop();
            }
        }
    }

    /// The text read so far. Empty when there is nothing to see.
    fn take_text(&mut self) -> Vec<Inline> {
        self.trim_end();
        while self.runs.last().is_some_and(|run| run.text.is_none()) {
            self.runs.pop();
            self.trim_end();
        }
        let runs = take(&mut self.runs);
        let visible = |run: &Run| {
            let text = run.text.as_deref().unwrap_or("");
            !text.trim().is_empty()
        };
        if !runs.iter().any(visible) {
            return vec![];
        }
        let mut text = self.inlines(&runs, 0);
        // There can be a million paragraphs, most with one piece of text.
        text.shrink_to_fit();
        text
    }

    /// Ends the current paragraph, or the line where only text is collected.
    fn flush(&mut self) {
        if !self.only_text() {
            let text = self.take_text();
            self.emit_paragraph(text);
        } else if self.runs.last().is_some_and(|run| run.text.is_some()) {
            self.push_break();
        }
    }

    /// Wraps neighbours with the same formatting together, one kind of formatting per level.
    fn inlines(&mut self, runs: &[Run], level: usize) -> Vec<Inline> {
        if level > 4 {
            let piece = |run: &Run| match &run.text {
                None => Inline::LineBreak,
                Some(text) if run.style.code => Inline::Code(text.clone()),
                Some(text) => Inline::Text(text.clone()),
            };
            return runs.iter().map(piece).collect();
        }
        let key = |run: &Run| match level {
            0 => run.style.link,
            1 => run.style.strong.then_some(0),
            2 => run.style.emphasis.then_some(0),
            3 => run.style.sub.then_some(0),
            _ => run.style.sup.then_some(0),
        };
        let mut out = vec![];
        for group in runs.chunk_by(|a, b| key(a) == key(b)) {
            let text = self.inlines(group, level + 1);
            let Some(link) = key(&group[0]) else {
                out.extend(text);
                continue;
            };
            out.push(match level {
                0 => {
                    let url = self.links[link].clone();
                    if !self.charge_link(&url) {
                        out.extend(text);
                        continue;
                    }
                    Inline::Link { url, text }
                }
                1 => Inline::Strong(text),
                2 => Inline::Emphasis(text),
                3 => Inline::Sub(text),
                _ => Inline::Sup(text),
            });
        }
        out
    }

    // Blocks

    fn emit_paragraph(&mut self, text: Vec<Inline>) {
        if !text.is_empty() {
            self.emit(BlockKind::Paragraph { text });
        }
    }

    /// Adds a block to the innermost frame that takes blocks.
    fn emit(&mut self, kind: BlockKind) {
        let block = Block { id: 0, kind };
        let Some(frame) = self.frames.iter_mut().rfind(|frame| !frame.only_text()) else {
            return;
        };
        match &mut frame.kind {
            // Content of a list outside its items belongs to the item before it.
            FrameKind::List { items, .. } => match items.last_mut() {
                Some(item) => item.push(block),
                None => items.push(vec![block]),
            },
            _ => frame.blocks.push(block),
        }
    }
}

/// The first link that `pick` finds in the `<source>` tags directly inside.
fn from_sources(parent: NodeRef, pick: impl Fn(&Element) -> Option<Url>) -> Option<Url> {
    parent
        .children_it(false)
        .filter(|child| child.has_name("source"))
        .find_map(|child| pick(&*child.element_ref()?))
}

fn attribute<'a>(element: &'a Element, name: &str) -> Option<&'a str> {
    let mut attributes = element.attrs.iter();
    attributes
        .find(|attribute| &*attribute.name.local == name)
        .map(|attribute| &*attribute.value)
}

/// The largest image in a `srcset`. Links in it may contain commas.
fn largest(set: &str) -> Option<&str> {
    let mut best = None;
    let mut rest = set;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            return best.map(|(_, link)| link);
        }
        let end = rest.find(|c: char| c.is_ascii_whitespace());
        let (link, after) = rest.split_at(end.unwrap_or(rest.len()));
        let bare = link.trim_end_matches(',');
        let size = if bare.len() < link.len() {
            rest = after;
            ""
        } else {
            let (size, after) = after.split_once(',').unwrap_or((after, ""));
            rest = after;
            size.trim()
        };
        let size: f64 = size.trim_end_matches(['w', 'x']).parse().unwrap_or(1.0);
        if best.is_none_or(|(largest, _)| size > largest) {
            best = Some((size, bare));
        }
    }
}

fn youtube_id(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    let id = url.path().strip_prefix("/embed/")?;
    let id = id.strip_suffix('/').unwrap_or(id);
    let valid = matches!(host, "youtube.com" | "youtube-nocookie.com")
        && id.len() == 11
        // A playlist, not a video.
        && id != "videoseries"
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    valid.then(|| id.to_owned())
}

/// The source of a formula, or else its text.
fn formula(math: NodeRef) -> String {
    let source = math.descendants_it().find(|node| {
        let element = node.element_ref();
        element.is_some_and(|element| {
            &*element.name.local == "annotation"
                && attribute(&element, "encoding") == Some("application/x-tex")
        })
    });
    source.unwrap_or(math).text().trim().to_owned()
}

/// Whether a table holds data. Many pages use tables only to place content.
fn is_data_table(table: NodeRef) -> bool {
    let mut widest = 0;
    let mut cells = 0;
    for node in table.descendants_it() {
        let Some(element) = node.element_ref() else {
            continue;
        };
        match &*element.name.local {
            // Tables around code hold line numbers.
            "table" | "pre" => return false,
            "tr" => cells = 0,
            "td" | "th" => cells += 1,
            _ => {}
        }
        widest = widest.max(cells);
    }
    widest > 1
}

/// The text of a `<pre>`, with every line on its own.
fn code(pre: NodeRef, keep: &dyn Fn(NodeId) -> bool) -> String {
    let end_line = |out: &mut String, separate: bool| {
        if separate && !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    };
    let enter = |out: &mut String, node: NodeRef, _| {
        if !keep(node.id) {
            return None;
        }
        if node.is_text() {
            out.push_str(&node.text());
            return None;
        }
        let element = node.element_ref()?;
        let name: &str = &element.name.local;
        if name == "br" {
            out.push('\n');
        }
        let separate = is_separate(name);
        end_line(out, separate);
        (!is_dropped(name)).then_some(separate)
    };
    let mut out = String::new();
    walk(pre, &mut out, enter, end_line);
    out.truncate(out.trim_end().len());
    out
}

/// The language in a class such as `language-rust`, on the `<pre>` or the `<code>` inside.
fn language(pre: NodeRef) -> Option<String> {
    let code = pre.children_it(false).find(|child| child.has_name("code"));
    [code, Some(pre)].into_iter().flatten().find_map(|node| {
        let class = node.class()?;
        let name = class.split_ascii_whitespace().find_map(|class| {
            class
                .strip_prefix("language-")
                .or_else(|| class.strip_prefix("lang-"))
        })?;
        let valid = (1..=30).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-#._".contains(&b));
        valid.then(|| name.to_ascii_lowercase())
    })
}
