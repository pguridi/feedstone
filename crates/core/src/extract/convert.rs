//! Converts HTML to blocks through an allowlist.

use std::cell;
use std::collections::HashMap;
use std::mem::take;
use std::rc::Rc;

use dom_smoothie::dom_query::{Element, NodeRef};
use url::Url;

use super::metadata::without_login;
use super::scan::{Scanner, Token, closes_all};
use super::{Document, NodeId, parse_page};
use crate::blocks::{Block, BlockKind, Cell, Inline, VideoRef, drop_spare_room, number};

/// Elements deeper than this only give their text.
const MAX_DEPTH: usize = 100;
/// Lists, quotes and similar inside each other. Keeps stored JSON within what `serde_json` reads.
const MAX_CONTAINERS: usize = 16;
/// Blocks in one article, counting those inside others.
const MAX_BLOCKS: usize = 50_000;
/// Blocks, list items, table rows, cells and pieces of text in one article. Each takes far more
/// memory than the few bytes it needs in the page. The longest real pages found have 28,000.
const MAX_PARTS: usize = 200_000;
/// Work for one article: a step per element looked at in a search, and one per byte of each link
/// made or copied. The page decides how often both happen.
const MAX_WORK: usize = 16_000_000;

/// Converts a parsed page. `keep` is asked about every element and piece of text; when it says
/// no, that part is left out with everything inside.
///
/// An article has at most 50,000 blocks and 200,000 parts, and what comes after is left out. A page
/// that needs too much searching, or too many or too long links, keeps its text but loses further
/// links and media.
pub fn convert(doc: &Document, base: &Url, keep: &dyn Fn(NodeId) -> bool) -> Vec<Block> {
    let mut converter = Converter {
        base,
        keep,
        frames: vec![Frame::new(FrameKind::Plain)],
        runs: vec![],
        links: Links::default(),
        budget: Budget(cell::Cell::new(MAX_WORK)),
        pictures: HashMap::new(),
        blocks: 0,
        parts: 0,
        full: false,
        after_custom: false,
        scope: Scope::default(),
    };
    walk(
        doc.root(),
        &mut converter,
        Converter::enter,
        Converter::leave,
    );
    converter.flush();
    let mut blocks = converter.frames.pop().map_or(vec![], |frame| frame.blocks);
    drop_spare_room(&mut blocks);
    number(&mut blocks);
    blocks
}

/// Converts HTML that is all content, such as a feed item.
pub fn convert_html(html: &str, base: &Url) -> Vec<Block> {
    let doc = parse_page(html).or_else(|_| parse_page(&strip_tags(html)));
    doc.map_or(vec![], |doc| convert(&doc, base, &|_| true))
}

/// The page as text with nothing but paragraph breaks, for pages that are not safe to parse. When
/// there would be too many paragraphs, the last one holds the rest of the text.
/// Character references stay as they are. Deleted text and buttons are left out, even
/// around whole blocks, but only where every one is closed.
fn strip_tags(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let drops_deleted = closes_all(html, &lower, &DELETED);
    let drops_buttons = closes_all(html, &lower, &["button"]);
    let mut scanner = Scanner::new(html, &lower);
    let mut out = String::new();
    // How many of these are open, and whether these are.
    let (mut deleted, mut buttons) = (0_usize, 0_usize);
    let (mut pre, mut heading) = (false, false);
    let mut after_custom = false;
    let mut breaks = 0;
    while let Some(token) = scanner.next_outside_text_only() {
        let (tag, starts) = match token {
            Token::Text(text) => {
                if deleted == 0 && buttons == 0 {
                    // Pieces of text joined together must not become a tag.
                    out.push_str(&text.replace('<', "&lt;"));
                    after_custom = false;
                }
                continue;
            }
            Token::Start(tag) => (tag, true),
            Token::End(tag) => (tag, false),
        };
        match tag.name {
            "pre" => pre = starts,
            "br" => out.push(' '),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => heading = starts,
            "button" if !starts => buttons = buttons.saturating_sub(1),
            "button" if drops_buttons && !heading => buttons += 1,
            name if DELETED.contains(&name) && !starts => deleted = deleted.saturating_sub(1),
            name if DELETED.contains(&name) && drops_deleted && !pre => deleted += 1,
            name if is_custom(name) => {
                if starts && after_custom {
                    out.push(' ');
                }
                after_custom = !starts;
            }
            _ => {}
        }
        if is_separate(tag.name) && !out.ends_with("<p>") {
            // Text before the first break is a paragraph too.
            if breaks < MAX_BLOCKS - 1 {
                breaks += 1;
                out.push_str("<p>");
            } else {
                out.push(' ');
            }
        }
    }
    out
}

/// Text that no longer holds. Blocks have no way to mark it, so it is left out, except in code or
/// around whole paragraphs and other blocks.
/// `parse_page` renames these tags when the page does not close them all.
pub(super) const DELETED: [&str; 3] = ["del", "s", "strike"];

/// Tags made up by the page. What they look like is unknown.
fn is_custom(name: &str) -> bool {
    name.contains('-')
}

/// Dropped with everything inside.
pub(super) fn is_dropped(name: &str) -> bool {
    matches!(
        name,
        "applet"
            | "button"
            | "canvas"
            | "datalist"
            | "embed"
            | "head"
            | "input"
            | "noembed"
            | "noframes"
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
pub(super) fn is_separate(name: &str) -> bool {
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
            | "form"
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
    /// Index into `Links::urls`.
    link: Option<usize>,
    strong: bool,
    emphasis: bool,
    sub: bool,
    sup: bool,
    code: bool,
}

impl Style {
    /// Formatting that wraps text, one kind per level, as `Converter::inlines` nests them. The same
    /// value for neighbours means that they share it.
    fn around(&self, level: usize) -> Option<usize> {
        match level {
            0 => self.link,
            1 => self.strong.then_some(0),
            2 => self.emphasis.then_some(0),
            3 => self.sub.then_some(0),
            4 => self.sup.then_some(0),
            _ => None,
        }
    }

    /// The most parts that text in this style takes: itself and one for each formatting around it.
    fn parts(&self) -> usize {
        1 + (0..5).filter(|&level| self.around(level).is_some()).count()
    }
}

/// What the elements around the current place decide.
#[derive(Clone, Copy, Default)]
struct Scope {
    style: Style,
    heading: bool,
    noscript: bool,
    pre: bool,
    /// Open frames that nest in the output.
    containers: usize,
    /// Index of the innermost figure in `Converter::frames`.
    figure: Option<usize>,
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
    scope: Scope,
    quoted: bool,
    separate: bool,
    custom: bool,
    frame: bool,
}

/// The work left. Every search over other elements, and every link made or copied, takes from it.
struct Budget(cell::Cell<usize>);

impl Budget {
    /// Returns whether there was enough. If not, the caller must leave the work out.
    fn spend(&self, work: usize) -> bool {
        let left = self.0.get().checked_sub(work);
        left.inspect(|left| self.0.set(*left)).is_some()
    }

    /// The same items, ending early when the work runs out.
    fn limit<T>(&self, items: impl Iterator<Item = T>) -> impl Iterator<Item = T> {
        items.take_while(|_| self.spend(1))
    }

    fn copy(&self, url: &Url) -> Option<Url> {
        self.spend(url.as_str().len()).then(|| url.clone())
    }
}

/// The addresses that text links to, each stored once.
#[derive(Default)]
struct Links {
    urls: Vec<Rc<Url>>,
    places: HashMap<Rc<Url>, usize>,
}

impl Links {
    fn place(&mut self, url: Url) -> usize {
        *self.places.entry(Rc::new(url)).or_insert_with_key(|url| {
            self.urls.push(url.clone());
            self.urls.len() - 1
        })
    }
}

struct Converter<'a> {
    base: &'a Url,
    keep: &'a dyn Fn(NodeId) -> bool,
    /// Never empty.
    frames: Vec<Frame>,
    /// Text of the paragraph being read.
    runs: Vec<Run>,
    links: Links,
    budget: Budget,
    /// The image found in the sources of each `<picture>` that needed them, because one can hold
    /// many images.
    pictures: HashMap<NodeId, Option<Url>>,
    /// Blocks made so far.
    blocks: usize,
    /// Parts made so far, counting blocks.
    parts: usize,
    /// A block or another part did not fit, so the rest of the page is left out.
    full: bool,
    /// A custom tag ended and no text followed, so text in the next one needs a space.
    after_custom: bool,
    scope: Scope,
}

/// Visits everything inside `root` without recursion, because the depth is up to the page. `enter`
/// gets the depth and returns what `leave` needs, or `None` to skip what is inside.
pub(super) fn walk<S, L>(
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
        if self.full {
            return None;
        }
        if node.is_text() {
            if (self.keep)(node.id) {
                self.push_text(&node.text());
            }
            return None;
        }
        let element = node.element_ref()?;
        let name: &str = &element.name.local;
        let used = match name {
            // Questions that open their answer.
            "button" => self.scope.heading || holds_block(node, &self.budget),
            "script" => is_formula(&element),
            name if DELETED.contains(&name) => self.scope.pre || holds_block(node, &self.budget),
            _ => !is_dropped(name),
        };
        if !used || !(self.keep)(node.id) {
            return None;
        }
        let mut leave = Leave {
            scope: self.scope,
            quoted: name == "q",
            separate: is_separate(name),
            custom: is_custom(name),
            frame: false,
        };
        if leave.separate {
            self.flush();
        }
        if leave.custom && self.after_custom {
            self.push_text(" ");
        }
        let shallow = depth < MAX_DEPTH;
        match name {
            "br" => self.push_break(),
            "math" => self.push_text(&formula(node, &self.budget)),
            "script" => {
                self.scope.style.code = true;
                self.push_text(node.text().trim());
                self.scope = leave.scope;
            }
            "iframe" | "img" | "video" | "audio" | "hr" => {
                if shallow {
                    self.media(name, node, &element);
                }
                return None;
            }
            // KaTeX repeats the formula for display.
            "span" if element.has_class("katex-html") => {}
            "pre" if shallow && !self.only_text() => {
                let code = code(node, self.keep, &self.budget);
                if !code.trim().is_empty() {
                    self.add(BlockKind::Code {
                        language: language(node, &self.budget),
                        text: code,
                    });
                }
            }
            _ => {
                match name {
                    "q" => self.push_text("“"),
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.scope.heading = true,
                    "noscript" => self.scope.noscript = true,
                    "pre" => self.scope.pre = true,
                    _ => {}
                }
                if shallow {
                    self.format(name, &element);
                    if let Some(kind) = self.frame_for(name, node)
                        && self.has_room()
                    {
                        match kind {
                            FrameKind::Item => {}
                            FrameKind::Figure { .. } => {
                                self.scope.containers += 1;
                                self.scope.figure = Some(self.frames.len());
                            }
                            _ => self.scope.containers += 1,
                        }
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
        if leave.quoted {
            self.push_text("”");
        }
        if leave.frame {
            self.close_frame();
        } else if leave.separate {
            self.flush();
        }
        self.scope = leave.scope;
        self.after_custom |= leave.custom;
    }

    fn format(&mut self, name: &str, element: &Element) {
        let style = &mut self.scope.style;
        match name {
            "b" | "strong" => style.strong = true,
            "i" | "em" | "cite" | "dfn" | "var" => style.emphasis = true,
            "code" | "kbd" | "samp" | "tt" | "pre" => style.code = true,
            "sub" => style.sub = true,
            "sup" => style.sup = true,
            "a" => {
                if let Some(url) = attribute(element, "href").and_then(|href| self.resolve(href)) {
                    self.scope.style.link = Some(self.links.place(url));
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
                self.count_parts(1);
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
                    "table" if is_data_table(node, &self.budget) => {
                        FrameKind::Table { rows: vec![] }
                    }
                    _ => return None,
                };
                let shallow = self.scope.containers < MAX_CONTAINERS;
                // A table holds nothing that goes deeper.
                return (shallow || name == "table").then_some(kind);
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
        // There can be many, most with one block and room for four.
        blocks.shrink_to_fit();
        let parent = self.frames.last_mut().map(|frame| &mut frame.kind);
        match (kind, parent) {
            (FrameKind::Item, Some(FrameKind::List { items, .. })) => {
                if !blocks.is_empty() {
                    items.push(blocks);
                    self.count_parts(1);
                }
            }
            (FrameKind::Quote, _) => {
                if !blocks.is_empty() {
                    self.add(BlockKind::Quote { blocks });
                }
            }
            (FrameKind::List { ordered, items }, _) => {
                if !items.is_empty() {
                    self.add(BlockKind::List { ordered, items });
                }
            }
            (FrameKind::Collapsible { summary }, _) => {
                if !(summary.is_empty() && blocks.is_empty()) {
                    self.add(BlockKind::Collapsible { summary, blocks });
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
                blocks.into_iter().for_each(|block| self.place(block));
                self.emit_paragraph(rest);
            }
            (FrameKind::Table { mut rows }, _) => {
                blocks.into_iter().for_each(|block| self.place(block));
                rows.retain(|row| row.iter().any(|cell| !cell.text.is_empty()));
                if !rows.is_empty() {
                    self.add(BlockKind::Table { rows });
                }
            }
            (FrameKind::Heading { level }, _) => {
                if !text.is_empty() {
                    self.add(BlockKind::Heading { level, text });
                }
            }
            (FrameKind::Summary, Some(FrameKind::Collapsible { summary })) => *summary = text,
            (FrameKind::Caption, Some(FrameKind::Figure { caption })) => {
                if !caption.is_empty() && !text.is_empty() {
                    caption.push(Inline::LineBreak);
                    caption.extend(text);
                    self.count_parts(1);
                } else {
                    caption.extend(text);
                }
            }
            (FrameKind::Cell { header }, Some(FrameKind::Table { rows })) => {
                if let Some(row) = rows.last_mut() {
                    row.push(Cell { header, text });
                    self.count_parts(1);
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
                .or_else(|| self.in_sources(node, |source| self.first_web(source, &["src"])))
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
        if !self.only_text() {
            self.flush();
        }
        self.add(kind);
    }

    fn image(&mut self, node: NodeRef, element: &Element) -> Option<BlockKind> {
        let tiny = |name| attribute(element, name).is_some_and(|size| matches!(size, "0" | "1"));
        if tiny("width") || tiny("height") {
            return None;
        }
        // Pages that load images late keep the real one in a `data-` attribute.
        let src = self
            .first_web(element, &["data-src", "data-lazy-src", "data-original"])
            .or_else(|| self.largest_web(element, &["data-srcset", "data-lazy-srcset"]))
            .or_else(|| self.first_web(element, &["src"]))
            .or_else(|| self.largest_web(element, &["srcset"]))
            .or_else(|| self.picture_source(node.parent()?))?;
        if self.is_copy(&src, element) {
            return None;
        }
        let alt = attribute(element, "alt").unwrap_or("");
        Some(BlockKind::Image {
            src,
            alt: alt.split_whitespace().collect::<Vec<_>>().join(" "),
            caption: vec![],
        })
    }

    /// Whether an image is already here. Pages that load images late repeat them in `<noscript>`.
    fn is_copy(&self, src: &Url, element: &Element) -> bool {
        let figure = self.scope.figure.map(|place| &self.frames[place]);
        if !(self.scope.noscript || figure.is_some()) {
            return false;
        }
        // The two may start with different sizes.
        let largest = self
            .scope
            .noscript
            .then(|| self.largest_web(element, &["srcset"]))
            .flatten();
        let same = |block: &Block| {
            matches!(&block.kind, BlockKind::Image { src: other, .. }
                if other == src || Some(other) == largest.as_ref())
        };
        if let Some(figure) = figure {
            // Long addresses take longer to compare.
            let work = 1 + src.as_str().len() / 64;
            let mut blocks = figure.blocks.iter().take_while(|_| self.budget.spend(work));
            return blocks.any(same);
        }
        // Text in a heading or cell does not count, because images move out of those.
        let last = self.frames.iter().rfind(|frame| !frame.only_text());
        let last = last.and_then(|frame| frame.blocks.last());
        (self.only_text() || self.runs.is_empty()) && last.is_some_and(same)
    }

    /// The largest image in the first of these attributes that has a usable one.
    fn largest_web(&self, element: &Element, names: &[&str]) -> Option<Url> {
        names.iter().find_map(|name| {
            let set = attribute(element, name).filter(|set| self.budget.spend(set.len()))?;
            self.resolve_web(largest(set)?)
        })
    }

    fn picture_source(&mut self, parent: NodeRef) -> Option<Url> {
        if !parent.has_name("picture") {
            return None;
        }
        if !self.pictures.contains_key(&parent.id) {
            let sets = ["data-srcset", "data-lazy-srcset", "srcset"];
            let found = self.in_sources(parent, |source| self.largest_web(source, &sets));
            self.pictures.insert(parent.id, found);
        }
        self.budget.copy(self.pictures[&parent.id].as_ref()?)
    }

    /// The first link that `pick` finds in the `<source>` tags directly inside.
    fn in_sources(&self, parent: NodeRef, pick: impl Fn(&Element) -> Option<Url>) -> Option<Url> {
        self.budget
            .limit(parent.children_it(false))
            .filter(|child| child.has_name("source"))
            .find_map(|child| pick(&*child.element_ref()?))
    }

    /// A link that is safe to give out: http, https or mailto, and without a login.
    fn resolve(&self, link: &str) -> Option<Url> {
        let link = link.trim();
        if link.is_empty() {
            return None;
        }
        // Making a host name ASCII compares its letters with each other.
        let host = host_length(link);
        let work = self.base.as_str().len() + link.len() + host * host / 64;
        if !self.budget.spend(work) {
            return None;
        }
        let url = self.base.join(link).ok()?;
        matches!(url.scheme(), "http" | "https" | "mailto").then(|| without_login(url))
    }

    /// The same for something to load, so without mailto.
    fn resolve_web(&self, link: &str) -> Option<Url> {
        self.resolve(link).filter(|url| url.scheme() != "mailto")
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
        if self.full {
            return;
        }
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
        self.after_custom = false;
        match self.runs.last_mut() {
            Some(Run {
                style,
                text: Some(text),
            }) if *style == self.scope.style => text.push_str(&added),
            _ => self.push_run(Some(added)),
        }
    }

    fn push_run(&mut self, text: Option<String>) {
        let style = self.scope.style;
        self.count_parts(style.parts());
        self.runs.push(Run { style, text });
    }

    /// Counts what is being added. At the limit nothing more is read, but what is open still ends
    /// and is added.
    fn count_parts(&mut self, count: usize) {
        self.parts += count;
        self.full |= self.parts >= MAX_PARTS;
    }

    fn push_break(&mut self) {
        self.trim_end();
        if !self.runs.is_empty() {
            self.push_run(None);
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
        self.inlines(&runs, 0)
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
    fn inlines(&self, runs: &[Run], level: usize) -> Vec<Inline> {
        if level > 4 {
            let piece = |run: &Run| match &run.text {
                None => Inline::LineBreak,
                Some(text) if run.style.code => Inline::Code(text.clone()),
                Some(text) => Inline::Text(text.clone()),
            };
            return runs.iter().map(piece).collect();
        }
        let key = |run: &Run| run.style.around(level);
        let mut out = vec![];
        for group in runs.chunk_by(|a, b| key(a) == key(b)) {
            let text = self.inlines(group, level + 1);
            let Some(link) = key(&group[0]) else {
                // Most paragraphs are a single group.
                if out.is_empty() {
                    out = text;
                } else {
                    out.extend(text);
                }
                continue;
            };
            out.push(match level {
                0 => {
                    let Some(url) = self.budget.copy(&self.links.urls[link]) else {
                        out.extend(text);
                        continue;
                    };
                    Inline::Link { url, text }
                }
                1 => Inline::Strong(text),
                2 => Inline::Emphasis(text),
                3 => Inline::Sub(text),
                _ => Inline::Sup(text),
            });
        }
        // Most have one piece of text, and a list that grew has room for four.
        out.shrink_to_fit();
        out
    }

    // Blocks

    fn emit_paragraph(&mut self, text: Vec<Inline>) {
        if !text.is_empty() {
            self.add(BlockKind::Paragraph { text });
        }
    }

    /// Adds a new block if there is room, keeping a place for each open frame.
    fn add(&mut self, kind: BlockKind) {
        if self.has_room() {
            self.blocks += 1;
            self.count_parts(1);
            self.place(Block { id: 0, kind });
        }
    }

    fn has_room(&mut self) -> bool {
        // The page itself is a frame too.
        let room = self.blocks + self.frames.len() <= MAX_BLOCKS;
        self.full |= !room;
        room
    }

    /// Puts a block in the innermost frame that takes blocks.
    fn place(&mut self, block: Block) {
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

/// The length of the part where a link has its host, if it has one.
fn host_length(link: &str) -> usize {
    const ENDS: [char; 4] = ['/', '\\', '?', '#'];
    let (scheme, rest) = match link.split_once(':') {
        Some((scheme, rest)) if !scheme.contains(ENDS) => (true, rest),
        _ => (false, link),
    };
    // Line ends and tabs between the slashes are ignored.
    let slash = |c: char| matches!(c, '/' | '\\');
    let host = rest.trim_start_matches(|c: char| slash(c) || c.is_ascii_whitespace());
    let slashes = rest[..rest.len() - host.len()].matches(slash).count();
    if !scheme && slashes < 2 {
        return 0;
    }
    host.find(ENDS).unwrap_or(host.len())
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

/// Whether a `<script>` holds a formula for MathJax instead of code.
fn is_formula(script: &Element) -> bool {
    let kind = attribute(script, "type").unwrap_or("");
    let kind = kind.split(';').next().unwrap_or("").trim();
    kind.eq_ignore_ascii_case("math/tex")
}

/// The source of a formula, or else its text.
fn formula(math: NodeRef, budget: &Budget) -> String {
    let source = budget.limit(math.descendants_it()).find(|node| {
        let element = node.element_ref();
        element.is_some_and(|element| {
            &*element.name.local == "annotation"
                && attribute(&element, "encoding") == Some("application/x-tex")
        })
    });
    source.unwrap_or(math).text().trim().to_owned()
}

/// Whether text that is normally dropped may be more than the page meant. HTML ignores a closing
/// tag in the wrong place, and then the rest of the article is inside. Also says yes when the work
/// runs out, because losing text is worse than showing too much.
fn holds_block(node: NodeRef, budget: &Budget) -> bool {
    node.descendants_it().any(|inner| {
        !budget.spend(1)
            || inner.element_ref().is_some_and(|element| {
                matches!(
                    &*element.name.local,
                    "p" | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "ul"
                        | "ol"
                        | "dl"
                        | "menu"
                        | "dir"
                        | "blockquote"
                        | "table"
                        | "pre"
                )
            })
    })
}

/// Whether a table holds data. Many pages use tables only to place content.
fn is_data_table(table: NodeRef, budget: &Budget) -> bool {
    let mut widest = 0;
    let mut cells = 0;
    for node in budget.limit(table.descendants_it()) {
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
fn code(pre: NodeRef, keep: &dyn Fn(NodeId) -> bool, budget: &Budget) -> String {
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
        let used = !is_dropped(name) || (name == "button" && holds_block(node, budget));
        used.then_some(separate)
    };
    let mut out = String::new();
    walk(pre, &mut out, enter, end_line);
    out.truncate(out.trim_end().len());
    out
}

/// The language in a class such as `language-rust`, on the `<pre>` or the `<code>` inside.
fn language(pre: NodeRef, budget: &Budget) -> Option<String> {
    let code = budget
        .limit(pre.children_it(false))
        .find(|child| child.has_name("code"));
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
