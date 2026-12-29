//! Refuses pages that would make the HTML parser build a huge or very deep tree.
//!
//! The parser gets slow when many elements are open, and re-creates formatting tags such as `<b>`
//! that were left open, so a small page can become millions of elements. Counting opening and
//! closing tags is not enough, because HTML ignores many closing tags. So this follows the
//! parser's own rules for which elements are open, using only their names. Where it cannot be
//! exact, it may count too many open elements but never too few.
//!
//! The rules are those of <https://html.spec.whatwg.org/multipage/parsing.html>, without
//! scripting. The tests compare the result with the real parser.

use dom_smoothie::dom_query::NodeRef;

use super::convert::walk;
use super::scan::{Scanner, Tag, Token, is_text_only};
use super::{Document, ExtractError};

/// Open elements.
const MAX_DEPTH: usize = 512;
/// The same in a finished tree, with `<html>` and `<body>`, which do not count, and a text inside.
pub(super) const MAX_TREE_DEPTH: usize = MAX_DEPTH + 2;
/// Elements that are not in the page but that the parser adds, larger ones counting for more.
const MAX_RECREATED: usize = 200_000;
/// Steps in the parser's slowest searches: it compares all attributes of a tag with each other, and
/// looks through the open elements and the formatting to re-create for most tags.
const MAX_STEPS: usize = 100_000_000;
/// A step through those lists takes longer than comparing two attributes.
const LIST_STEPS: usize = 4;
/// Different long names. The parser keeps them in a table that gets slow when it is full.
const MAX_LONG_NAMES: usize = 20_000;

/// Returns how many attributes the tree would have.
pub(super) fn check(html: &str) -> Checked<usize> {
    let lower = html.to_ascii_lowercase();
    let mut model = Model::default();
    model.read(Scanner::new(html, &lower))?;
    Ok(model.attributes)
}

/// Checks a tree again after something was moved in it.
pub(super) fn check_tree(page: &Document) -> Checked {
    let mut too_deep = false;
    let enter = |too_deep: &mut bool, _: NodeRef, depth: usize| {
        *too_deep |= depth > MAX_TREE_DEPTH;
        (!*too_deep).then_some(())
    };
    walk(page.root(), &mut too_deep, enter, |_, ()| ());
    if too_deep {
        return Err(ExtractError::TooDeep);
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Space {
    Html,
    Svg,
    Math,
}

/// The parser's "insertion mode", as far as it changes which elements are open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Body,
    Table,
    Caption,
    Columns,
    Section,
    Row,
    Cell,
    /// Inside a `<template>` whose first tag has not chosen a mode yet.
    Template,
}

/// Where the page is before its body starts, where many closing tags are ignored.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Start {
    #[default]
    Head,
    /// In a `<noscript>` in the head, which any tag for the body closes.
    Noscript,
    AfterHead,
    Body,
}

#[derive(Clone, Copy)]
struct Element<'a> {
    id: u32,
    name: &'a str,
    space: Space,
    /// The mode this element puts the parser in, if any.
    mode: Option<Mode>,
    special: bool,
    /// Closing tags do not reach past this element.
    barrier: bool,
    /// Foreign element with HTML inside.
    holds_html: bool,
}

/// A formatting tag that HTML opens again when a block closed it.
#[derive(Clone, Copy)]
struct Formatting<'a> {
    id: u32,
    tag: Tag<'a>,
}

#[derive(Default)]
struct Model<'a> {
    start: Start,
    open: Vec<Element<'a>>,
    /// `None` is a marker: formatting before it stays outside the current cell or object.
    formatting: Vec<Option<Formatting<'a>>>,
    /// The open `<form>`, by element ID.
    form: Option<u32>,
    last_id: u32,
    framesets: usize,
    /// Attributes gathered on the `<html>` and `<body>` elements.
    page_attributes: usize,
    /// Attributes of all elements, with those that the parser adds.
    attributes: usize,
    recreated: usize,
    steps: usize,
    /// Elements in the finished tree, and the most that were open at once.
    #[cfg(test)]
    elements: usize,
    #[cfg(test)]
    deepest: usize,
}

type Checked<T = ()> = Result<T, ExtractError>;

impl<'a> Model<'a> {
    fn read(&mut self, mut scanner: Scanner<'a>) -> Checked {
        self.push(Space::Html, "html")?;
        self.push(Space::Html, "body")?;
        while let Some(token) = scanner.next(self.current().space != Space::Html) {
            limit(scanner.long_names(), MAX_LONG_NAMES)?;
            match token {
                Token::Text(text) => self.text(text)?,
                Token::Start(tag) => {
                    self.charge_tag(tag)?;
                    self.attributes += tag.attribute_count;
                    self.start(tag, &mut scanner)?;
                }
                Token::End(tag) => {
                    self.charge_tag(tag)?;
                    self.end(tag.name)?;
                }
            }
        }
        Ok(())
    }

    // Limits

    fn charge_tag(&mut self, tag: Tag) -> Checked {
        let count = tag.attribute_count;
        self.charge_steps(
            count * count / 2 + LIST_STEPS * (self.open.len() + self.formatting.len()),
        )
    }

    fn charge_steps(&mut self, count: usize) -> Checked {
        self.steps += count;
        limit(self.steps, MAX_STEPS)
    }

    fn charge_recreated(&mut self, tag: Tag) -> Checked {
        self.attributes += tag.attribute_count;
        self.recreated += 1 + tag.attributes.len() / 16;
        limit(self.recreated, MAX_RECREATED)
    }

    // The open elements

    fn current(&self) -> Element<'a> {
        *self.open.last().expect("the first element never closes")
    }

    fn created(&mut self) {
        #[cfg(test)]
        {
            self.elements += 1;
        }
    }

    fn element(&mut self, space: Space, name: &'a str) -> Element<'a> {
        self.created();
        self.last_id += 1;
        let html = space == Space::Html;
        let holds_html = match space {
            Space::Html => false,
            Space::Svg => matches!(name, "foreignobject" | "desc" | "title"),
            Space::Math => matches!(name, "mi" | "mo" | "mn" | "ms" | "mtext"),
        };
        Element {
            id: self.last_id,
            name,
            space,
            mode: mode_of(name).filter(|_| html),
            special: html && is_special(name),
            barrier: holds_html || (html && is_barrier(name)),
            holds_html,
        }
    }

    fn push(&mut self, space: Space, name: &'a str) -> Checked<u32> {
        let element = self.element(space, name);
        self.open.push(element);
        self.check_depth()?;
        Ok(element.id)
    }

    fn check_depth(&mut self) -> Checked {
        #[cfg(test)]
        {
            self.deepest = self.deepest.max(self.open.len());
        }
        // `<html>` and `<body>` do not count.
        limit(self.open.len(), MAX_DEPTH + 2)
    }

    fn push_html(&mut self, name: &'a str) -> Checked {
        self.push(Space::Html, name).map(|_| ())
    }

    /// Keeps the first element, which nothing can close.
    fn truncate(&mut self, length: usize) {
        self.open.truncate(length.max(1));
    }

    fn close_current(&mut self) {
        self.truncate(self.open.len() - 1);
    }

    /// Closes the element at `at`, if any, with everything inside. Returns whether there was one.
    fn close_at(&mut self, at: Option<usize>) -> bool {
        if let Some(at) = at {
            self.truncate(at);
        }
        at.is_some()
    }

    fn position(&self, id: u32) -> Option<usize> {
        self.open.iter().rposition(|element| element.id == id)
    }

    fn is_current(&self, name: &str) -> bool {
        self.current().is(name)
    }

    fn has_open(&self, name: &str) -> bool {
        self.open.iter().any(|element| element.is(name))
    }

    /// The innermost element that matches, unless a barrier is in the way.
    fn find(
        &self,
        barrier: impl Fn(&Element) -> bool,
        wanted: impl Fn(&Element) -> bool,
    ) -> Option<usize> {
        for (at, element) in self.open.iter().enumerate().rev() {
            if wanted(element) {
                return Some(at);
            }
            if barrier(element) {
                return None;
            }
        }
        None
    }

    fn in_scope(&self, name: &str) -> Option<usize> {
        self.find(|element| element.barrier, |element| element.is(name))
    }

    fn in_table_scope(&self, name: &str) -> Option<usize> {
        self.find(ends_table_scope, |element| element.is(name))
    }

    /// Closes elements that HTML closes by itself, except `keep`.
    fn close_implied(&mut self, keep: &str) {
        while implies_end(&self.current()) && !self.is_current(keep) {
            self.close_current();
        }
    }

    /// Closes the innermost `name` in scope, with everything inside.
    fn close(&mut self, name: &str) {
        self.close_at(self.in_scope(name));
    }

    fn close_paragraph(&mut self) {
        let barrier = |element: &Element| element.barrier || element.is("button");
        self.close_at(self.find(barrier, |element| element.is("p")));
    }

    /// Closes elements until one of `names`, a template or the page is current.
    fn close_down_to(&mut self, names: &[&str]) {
        let stop = |element: &Element| {
            element.is("html")
                || element.is("template")
                || names.iter().any(|name| element.is(name))
        };
        let at = self.open.iter().rposition(stop).unwrap_or(0);
        self.truncate(at + 1);
    }

    fn mode(&self) -> Mode {
        let mode = self.open.iter().rev().find_map(|element| element.mode);
        mode.unwrap_or(Mode::Body)
    }

    // Formatting

    fn since_marker(&self) -> usize {
        let marker = self.formatting.iter().rposition(Option::is_none);
        marker.map_or(0, |at| at + 1)
    }

    fn close_marker(&mut self) {
        self.formatting
            .truncate(self.since_marker().saturating_sub(1));
    }

    fn formatting_position(&self, id: u32) -> Option<usize> {
        let same = |entry: &Option<Formatting>| entry.is_some_and(|entry| entry.id == id);
        self.formatting.iter().rposition(same)
    }

    /// The last formatting tag with this name since the marker.
    fn last_formatting(&self, name: &str) -> Option<(usize, Formatting<'a>)> {
        let recent = self.formatting.iter().enumerate().skip(self.since_marker());
        recent
            .rev()
            .filter_map(|(at, entry)| Some((at, (*entry)?)))
            .find(|(_, entry)| entry.tag.name == name)
    }

    /// Opens again the formatting tags that a block closed.
    fn reconstruct(&mut self) -> Checked {
        let is_open = |entry: &Option<Formatting>| {
            entry.is_none_or(|entry| self.position(entry.id).is_some())
        };
        let first = self.formatting.iter().rposition(is_open);
        for at in first.map_or(0, |at| at + 1)..self.formatting.len() {
            if let Some(entry) = self.formatting[at] {
                self.charge_recreated(entry.tag)?;
                let id = self.push(Space::Html, entry.tag.name)?;
                self.formatting[at] = Some(Formatting { id, ..entry });
            }
        }
        Ok(())
    }

    fn start_formatting(&mut self, tag: Tag<'a>) -> Checked {
        // HTML keeps at most three equal ones. Comparing the text can only keep more.
        let mut equal = 0;
        let mut first_equal = 0;
        let mut cost = 0;
        for at in (self.since_marker()..self.formatting.len()).rev() {
            let Some(other) = self.formatting[at] else {
                break;
            };
            cost += 1;
            if other.tag.name == tag.name {
                cost += 8 * (1 + tag.attribute_count + other.tag.attribute_count);
                if other.tag.attributes == tag.attributes {
                    equal += 1;
                    first_equal = at;
                }
            }
        }
        self.charge_steps(cost)?;
        if equal >= 3 {
            self.formatting.remove(first_equal);
        }
        let id = self.push(Space::Html, tag.name)?;
        self.formatting.push(Some(Formatting { id, tag }));
        Ok(())
    }

    /// Closes a formatting tag that may be wrongly nested: the "adoption agency algorithm".
    fn end_formatting(&mut self, name: &'a str) -> Checked {
        let current = self.current();
        if current.is(name) && self.formatting_position(current.id).is_none() {
            self.close_current();
            return Ok(());
        }
        for _ in 0..8 {
            let Some((entry_at, entry)) = self.last_formatting(name) else {
                self.end_other(name);
                return Ok(());
            };
            let Some(at) = self.position(entry.id) else {
                self.formatting.remove(entry_at);
                return Ok(());
            };
            if self.open[at..].iter().skip(1).any(|inner| inner.barrier) {
                return Ok(());
            }
            let Some(mut block) = (at..self.open.len()).find(|&at| self.open[at].special) else {
                self.truncate(at);
                self.formatting.remove(entry_at);
                return Ok(());
            };

            // Between the tag and the block, only the three innermost formatting tags survive.
            let mut new_entry_at = None;
            let mut inner = block;
            for count in 1.. {
                inner -= 1;
                if inner == at {
                    break;
                }
                let found = self.formatting_position(self.open[inner].id);
                match found.and_then(|found| Some((found, self.formatting[found]?))) {
                    Some((found, copied)) if count <= 3 => {
                        self.charge_recreated(copied.tag)?;
                        self.open[inner] = self.element(Space::Html, copied.tag.name);
                        let id = self.open[inner].id;
                        self.formatting[found] = Some(Formatting { id, ..copied });
                        new_entry_at.get_or_insert(id);
                    }
                    found => {
                        if let Some((found, _)) = found {
                            self.formatting.remove(found);
                        }
                        self.open.remove(inner);
                        block -= 1;
                    }
                }
            }

            // The tag moves inside the block.
            self.charge_recreated(entry.tag)?;
            let moved = self.element(Space::Html, name);
            let new_entry = Some(Formatting {
                id: moved.id,
                ..entry
            });
            let after = new_entry_at.and_then(|id| self.formatting_position(id));
            if let Some(after) = after {
                self.formatting.insert(after + 1, new_entry);
            }
            if let Some(old) = self.formatting_position(entry.id) {
                if after.is_some() {
                    self.formatting.remove(old);
                } else {
                    self.formatting[old] = new_entry;
                }
            }
            self.open.insert(block + 1, moved);
            self.open.remove(at);
        }
        Ok(())
    }

    // Before the body

    fn before_body(&self) -> bool {
        self.start != Start::Body && !self.has_open("template")
    }

    fn start_body(&mut self) {
        self.leave_noscript();
        self.start = Start::Body;
    }

    fn leave_noscript(&mut self) {
        if self.start == Start::Noscript {
            self.close_current();
            self.start = Start::Head;
        }
    }

    /// Returns whether the tag still has to be placed.
    fn start_before_body(&mut self, name: &'a str) -> Checked<bool> {
        let in_noscript = matches!(
            name,
            "basefont" | "bgsound" | "html" | "link" | "meta" | "noframes" | "style"
        );
        match name {
            "head" => return Ok(false),
            "noscript" if self.start == Start::Noscript => return Ok(false),
            "noscript" if self.start == Start::Head => {
                self.push_html(name)?;
                self.start = Start::Noscript;
                return Ok(false);
            }
            _ if in_noscript => {}
            _ if is_for_head(name) => self.leave_noscript(),
            _ => self.start_body(),
        }
        Ok(true)
    }

    /// Returns whether the tag still has to be handled.
    fn end_before_body(&mut self, name: &str) -> bool {
        match (self.start, name) {
            (Start::Noscript, "noscript") => self.leave_noscript(),
            (_, "br") => self.start_body(),
            (Start::Noscript, _) => {}
            (Start::Head, "head") => self.start = Start::AfterHead,
            (_, "body" | "html") => self.start_body(),
            _ => {}
        }
        self.start == Start::Body
    }

    // Text

    fn text(&mut self, text: &str) -> Checked {
        let current = self.current();
        if current.space != Space::Html && !current.holds_html {
            return Ok(());
        }
        let spaces = text.bytes().all(|byte| byte.is_ascii_whitespace());
        if self.before_body() {
            if spaces {
                return Ok(());
            }
            self.start_body();
        }
        match self.mode() {
            // Unlike a space, a NUL ends the columns.
            Mode::Columns if spaces => return Ok(()),
            Mode::Columns if self.is_current("colgroup") => self.close_current(),
            Mode::Columns => return Ok(()),
            _ => {}
        }
        let current = self.current();
        let between_cells = matches!(current.name, "table" | "tbody" | "tfoot" | "thead" | "tr");
        // HTML drops NULs, and spaces between cells open nothing.
        let ignored = |byte: u8| byte == 0 || (between_cells && byte.is_ascii_whitespace());
        if text.bytes().all(ignored) {
            return Ok(());
        }
        self.reconstruct()
    }

    // Opening tags

    fn start(&mut self, tag: Tag<'a>, scanner: &mut Scanner<'a>) -> Checked {
        let current = self.current();
        if current.space != Space::Html && !self.takes_html(current, tag.name) {
            if !leaves_foreign(tag) {
                if tag.self_closing {
                    self.created();
                    return Ok(());
                }
                self.push(current.space, tag.name)?;
                if current.space == Space::Math && tag.name == "annotation-xml" {
                    self.open_annotation(tag)?;
                }
                return Ok(());
            }
            self.leave_foreign();
        }
        self.start_html(tag, scanner)
    }

    fn takes_html(&self, current: Element, name: &str) -> bool {
        match current.space {
            Space::Html => true,
            Space::Svg => current.holds_html,
            Space::Math if current.name == "annotation-xml" => current.holds_html || name == "svg",
            Space::Math => current.holds_html && !matches!(name, "mglyph" | "malignmark"),
        }
    }

    /// `<annotation-xml>` holds HTML when its encoding says so.
    fn open_annotation(&mut self, tag: Tag) -> Checked {
        let encoding = tag.attribute("encoding").unwrap_or("");
        // It could be spelled with character references, which are not read here.
        if encoding.contains('&') {
            return Err(ExtractError::TooDeep);
        }
        let html = ["text/html", "application/xhtml+xml"];
        if let Some(element) = self.open.last_mut() {
            element.holds_html = html.iter().any(|name| encoding.eq_ignore_ascii_case(name));
        }
        Ok(())
    }

    fn leave_foreign(&mut self) {
        // `<annotation-xml>` is closed too, even when it holds HTML.
        let stays = |element: &Element| {
            element.space == Space::Html || (element.holds_html && element.name != "annotation-xml")
        };
        let at = self.open.iter().rposition(stays).unwrap_or(0);
        self.truncate(at + 1);
    }

    fn start_html(&mut self, tag: Tag<'a>, scanner: &mut Scanner<'a>) -> Checked {
        let name = tag.name;
        if self.before_body() && !self.start_before_body(name)? {
            return Ok(());
        }
        let table_part = is_table_part(name);
        // Each round closes something or changes the mode, until the tag has its place.
        loop {
            match self.mode() {
                Mode::Template if is_for_head(name) => break,
                Mode::Template => {
                    let mode = match name {
                        "col" => Mode::Columns,
                        "tr" => Mode::Section,
                        "td" | "th" => Mode::Row,
                        _ if table_part => Mode::Table,
                        _ => Mode::Body,
                    };
                    let template = self.open.iter_mut().rfind(|element| element.is("template"));
                    if let Some(template) = template {
                        template.mode = Some(mode);
                    }
                }
                Mode::Columns => match name {
                    "col" => {
                        self.created();
                        return Ok(());
                    }
                    "template" | "html" => break,
                    _ if self.is_current("colgroup") => self.close_current(),
                    _ => return Ok(()),
                },
                Mode::Body if table_part => return Ok(()),
                Mode::Cell if table_part => self.close_cell(),
                Mode::Caption if table_part => self.close_caption(),
                Mode::Row if matches!(name, "td" | "th") => {
                    self.close_down_to(&["tr"]);
                    self.formatting.push(None);
                    return self.push_html(name);
                }
                Mode::Row if table_part => {
                    if !self.close_row() {
                        return Ok(());
                    }
                }
                Mode::Section if matches!(name, "tr" | "td" | "th") => {
                    self.close_down_to(&["tbody", "tfoot", "thead"]);
                    self.push_html("tr")?;
                    if name == "tr" {
                        return Ok(());
                    }
                }
                Mode::Section if table_part => {
                    if !self.close_section() {
                        return Ok(());
                    }
                }
                Mode::Table if table_part => {
                    self.close_down_to(&["table"]);
                    match name {
                        "col" => self.push_html("colgroup")?,
                        "tr" | "td" | "th" => self.push_html("tbody")?,
                        _ => {
                            if name == "caption" {
                                self.formatting.push(None);
                            }
                            return self.push_html(name);
                        }
                    }
                }
                Mode::Table | Mode::Section | Mode::Row if name == "table" => {
                    if !self.close_at(self.in_table_scope("table")) {
                        return Ok(());
                    }
                }
                Mode::Table | Mode::Section | Mode::Row if name == "form" => {
                    if self.form.is_none() && !self.has_open("template") {
                        self.form = Some(self.element(Space::Html, name).id);
                    }
                    return Ok(());
                }
                _ => break,
            }
        }
        if is_text_only(name) {
            return self.start_text_only(name, scanner);
        }
        self.start_in_body(tag, scanner)
    }

    /// Inside frames HTML ignores tags that change how the text after them is read, so what they
    /// seem to hide would count. No article needs both.
    fn refuse_in_frames(&self) -> Checked {
        limit(self.framesets, 0)
    }

    fn start_text_only(&mut self, name: &'a str, scanner: &mut Scanner<'a>) -> Checked {
        if name != "noframes" {
            self.refuse_in_frames()?;
        }
        if name == "xmp" {
            self.close_paragraph();
            self.reconstruct()?;
        }
        self.created();
        match scanner.skip_text_only(name) {
            Some(end) => self.charge_tag(end),
            None => Ok(()),
        }
    }

    fn start_in_body(&mut self, tag: Tag<'a>, scanner: &mut Scanner<'a>) -> Checked {
        let name = tag.name;
        match name {
            "html" | "body" => {
                // The first of each gets the attributes of all.
                self.page_attributes += tag.attribute_count;
                self.charge_steps(self.page_attributes * (1 + tag.attribute_count))
            }
            "head" | "frame" => Ok(()),
            "frameset" => {
                // It ends the SVG or formula around it, whose `<![CDATA[` then hides nothing.
                if self.open.iter().any(|element| element.space != Space::Html) {
                    return Err(ExtractError::TooDeep);
                }
                // Whether these nest depends on what came before, so count them all.
                self.framesets += 1;
                limit(self.framesets, MAX_DEPTH)
            }
            "base" | "basefont" | "bgsound" | "link" | "meta" | "param" | "source" | "track" => {
                self.created();
                Ok(())
            }
            "template" => {
                self.formatting.push(None);
                self.push_html(name)
            }
            _ if name == "p" || is_block(name) => {
                self.close_paragraph();
                self.push_html(name)
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.close_paragraph();
                if is_heading(&self.current()) {
                    self.close_current();
                }
                self.push_html(name)
            }
            "form" => {
                let in_template = self.has_open("template");
                if self.form.is_none() || in_template {
                    self.close_paragraph();
                    let id = self.push(Space::Html, name)?;
                    if !in_template {
                        self.form = Some(id);
                    }
                }
                Ok(())
            }
            "li" | "dd" | "dt" => {
                let closes = |element: &Element| {
                    if name == "li" {
                        element.is("li")
                    } else {
                        element.is("dd") || element.is("dt")
                    }
                };
                let stops = |element: &Element| {
                    element.special && !matches!(element.name, "address" | "div" | "p")
                };
                self.close_at(self.find(stops, closes));
                self.close_paragraph();
                self.push_html(name)
            }
            "plaintext" => {
                self.refuse_in_frames()?;
                self.close_paragraph();
                scanner.skip_all();
                self.push_html(name)
            }
            "button" => {
                self.close(name);
                self.reconstruct()?;
                self.push_html(name)
            }
            "a" => {
                if let Some((_, entry)) = self.last_formatting(name) {
                    self.end_formatting(name)?;
                    if let Some(at) = self.formatting_position(entry.id) {
                        self.formatting.remove(at);
                    }
                    if let Some(at) = self.position(entry.id) {
                        self.open.remove(at);
                    }
                }
                self.reconstruct()?;
                self.start_formatting(tag)
            }
            "nobr" => {
                self.reconstruct()?;
                if self.in_scope(name).is_some() {
                    self.end_formatting(name)?;
                    self.reconstruct()?;
                }
                self.start_formatting(tag)
            }
            _ if is_formatting(name) => {
                self.reconstruct()?;
                self.start_formatting(tag)
            }
            "applet" | "marquee" | "object" => {
                self.reconstruct()?;
                self.formatting.push(None);
                self.push_html(name)
            }
            // The parser closes a paragraph before a table only when the page has a doctype.
            // Leaving it open is the deeper of the two.
            "table" => self.push_html(name),
            "area" | "br" | "embed" | "img" | "image" | "keygen" | "wbr" => {
                self.reconstruct()?;
                self.created();
                Ok(())
            }
            "input" => {
                self.close("select");
                self.reconstruct()?;
                self.created();
                Ok(())
            }
            "hr" => {
                self.close_paragraph();
                if self.in_scope("select").is_some() {
                    self.close_implied("");
                }
                self.created();
                Ok(())
            }
            "select" if self.close_at(self.in_scope(name)) => Ok(()),
            "option" | "optgroup" => {
                if self.in_scope("select").is_some() {
                    self.close_implied(if name == "option" { "optgroup" } else { "" });
                } else if self.is_current("option") {
                    self.close_current();
                }
                self.reconstruct()?;
                self.push_html(name)
            }
            "rb" | "rtc" | "rp" | "rt" => {
                if self.in_scope("ruby").is_some() {
                    self.close_implied(if matches!(name, "rp" | "rt") {
                        "rtc"
                    } else {
                        ""
                    });
                }
                self.push_html(name)
            }
            "math" | "svg" => {
                self.refuse_in_frames()?;
                self.reconstruct()?;
                if tag.self_closing {
                    self.created();
                    return Ok(());
                }
                let space = if name == "svg" {
                    Space::Svg
                } else {
                    Space::Math
                };
                self.push(space, name).map(|_| ())
            }
            _ => {
                self.reconstruct()?;
                self.push_html(name)
            }
        }
    }

    // Tables

    fn close_cell(&mut self) {
        let cell = |element: &Element| element.is("td") || element.is("th");
        if self.close_at(self.find(ends_table_scope, cell)) {
            self.close_marker();
        }
    }

    fn close_caption(&mut self) {
        if self.close_at(self.in_table_scope("caption")) {
            self.close_marker();
        }
    }

    fn close_row(&mut self) -> bool {
        self.close_at(self.in_table_scope("tr"))
    }

    fn close_section(&mut self) -> bool {
        let inside =
            |element: &Element| element.is("table") || element.is("tbody") || element.is("tfoot");
        let found = self.find(ends_table_scope, inside).is_some();
        if found {
            self.close_down_to(&["tbody", "tfoot", "thead"]);
            self.close_current();
        }
        found
    }

    // Closing tags

    fn end(&mut self, name: &'a str) -> Checked {
        if self.current().space != Space::Html {
            if matches!(name, "br" | "p") {
                self.leave_foreign();
                return self.end_html(name);
            }
            for at in (1..self.open.len()).rev() {
                if self.open[at].space == Space::Html {
                    return self.end_html(name);
                }
                if self.open[at].name == name {
                    self.truncate(at);
                    return Ok(());
                }
            }
            return Ok(());
        }
        self.end_html(name)
    }

    fn end_html(&mut self, name: &'a str) -> Checked {
        if self.before_body() && !self.end_before_body(name) {
            return Ok(());
        }
        if name == "template" {
            if self.close_at(self.open.iter().rposition(|element| element.is(name))) {
                self.close_marker();
            }
            return Ok(());
        }
        loop {
            match (self.mode(), name) {
                (Mode::Template, _) => return Ok(()),
                (Mode::Columns, "colgroup") => {
                    if self.is_current(name) {
                        self.close_current();
                    }
                    return Ok(());
                }
                (Mode::Columns, "col") => return Ok(()),
                (Mode::Columns, _) if self.is_current("colgroup") => {
                    self.close_current();
                }
                (Mode::Columns, _) => return Ok(()),
                (Mode::Cell, "td" | "th") => {
                    if self.in_table_scope(name).is_some() {
                        self.close_cell();
                    }
                    return Ok(());
                }
                (Mode::Cell, "table" | "tbody" | "tfoot" | "thead" | "tr") => {
                    if self.in_table_scope(name).is_none() {
                        return Ok(());
                    }
                    self.close_cell();
                }
                (Mode::Caption, "caption") => {
                    self.close_caption();
                    return Ok(());
                }
                (Mode::Caption, "table") => self.close_caption(),
                (Mode::Row, "tr") => {
                    self.close_row();
                    return Ok(());
                }
                (Mode::Row, "tbody" | "tfoot" | "thead") if self.in_table_scope(name).is_none() => {
                    return Ok(());
                }
                (Mode::Row, "table" | "tbody" | "tfoot" | "thead") => {
                    if !self.close_row() {
                        return Ok(());
                    }
                }
                (Mode::Section, "tbody" | "tfoot" | "thead") => {
                    if self.in_table_scope(name).is_some() {
                        self.close_down_to(&["tbody", "tfoot", "thead"]);
                        self.close_current();
                    }
                    return Ok(());
                }
                (Mode::Section, "table") => {
                    if !self.close_section() {
                        return Ok(());
                    }
                }
                (Mode::Table, "table") => {
                    self.close_at(self.in_table_scope(name));
                    return Ok(());
                }
                (Mode::Body, "body" | "html") => return Ok(()),
                (Mode::Body, _) => break,
                (_, "body" | "html") => return Ok(()),
                _ if is_table_part(name) => return Ok(()),
                _ => break,
            }
        }
        self.end_in_body(name)
    }

    fn end_in_body(&mut self, name: &'a str) -> Checked {
        match name {
            "button" | "select" | "dd" | "dt" => self.close(name),
            _ if is_block(name) => self.close(name),
            "applet" | "marquee" | "object" => {
                if self.close_at(self.in_scope(name)) {
                    self.close_marker();
                }
            }
            "form" if self.has_open("template") => self.close(name),
            "form" => {
                let form = self.form.take();
                let same = |element: &Element| Some(element.id) == form;
                if self.find(|element| element.barrier, same).is_some() {
                    self.close_implied("");
                    self.open.retain(|element| !same(element));
                }
            }
            "p" => {
                let before = self.open.len();
                self.close_paragraph();
                if self.open.len() == before {
                    // HTML adds an empty paragraph here.
                    self.created();
                }
            }
            "li" => {
                let barrier =
                    |element: &Element| element.barrier || element.is("ol") || element.is("ul");
                self.close_at(self.find(barrier, |element| element.is(name)));
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.close_at(self.find(|element| element.barrier, is_heading));
            }
            "br" => {
                self.reconstruct()?;
                self.created();
            }
            "a" | "nobr" => return self.end_formatting(name),
            _ if is_formatting(name) => return self.end_formatting(name),
            _ => self.end_other(name),
        }
        Ok(())
    }

    fn end_other(&mut self, name: &str) {
        let stops = |element: &Element| element.special;
        self.close_at(self.find(stops, |element| element.is(name)));
    }
}

impl Element<'_> {
    fn is(&self, name: &str) -> bool {
        self.space == Space::Html && self.name == name
    }
}

fn limit(value: usize, max: usize) -> Checked {
    if value > max {
        return Err(ExtractError::TooDeep);
    }
    Ok(())
}

/// Tags that HTML treats in the same way before and inside the body.
fn is_for_head(name: &str) -> bool {
    matches!(
        name,
        "base"
            | "basefont"
            | "bgsound"
            | "link"
            | "meta"
            | "noframes"
            | "script"
            | "style"
            | "template"
            | "title"
    )
}

fn mode_of(name: &str) -> Option<Mode> {
    Some(match name {
        "caption" => Mode::Caption,
        "colgroup" => Mode::Columns,
        "table" => Mode::Table,
        "tbody" | "tfoot" | "thead" => Mode::Section,
        "td" | "th" => Mode::Cell,
        "template" => Mode::Template,
        "tr" => Mode::Row,
        _ => return None,
    })
}

fn ends_table_scope(element: &Element) -> bool {
    element.is("table") || element.is("template") || element.is("html")
}

fn is_heading(element: &Element) -> bool {
    let name = element.name.as_bytes();
    element.space == Space::Html && matches!(name, [b'h', b'1'..=b'6'])
}

fn implies_end(element: &Element) -> bool {
    element.space == Space::Html
        && matches!(
            element.name,
            "dd" | "dt" | "li" | "option" | "optgroup" | "p" | "rb" | "rp" | "rt" | "rtc"
        )
}

fn is_table_part(name: &str) -> bool {
    matches!(
        name,
        "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
    )
}

/// Tags that close an open paragraph and have no other rule, apart from `<p>`.
fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "center"
            | "details"
            | "dialog"
            | "dir"
            | "div"
            | "dl"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "header"
            | "hgroup"
            | "listing"
            | "main"
            | "menu"
            | "nav"
            | "ol"
            | "pre"
            | "search"
            | "section"
            | "summary"
            | "ul"
    )
}

/// Formatting tags apart from `<a>` and `<nobr>`, which have extra rules.
fn is_formatting(name: &str) -> bool {
    matches!(
        name,
        "b" | "big"
            | "code"
            | "em"
            | "font"
            | "i"
            | "s"
            | "small"
            | "strike"
            | "strong"
            | "tt"
            | "u"
    )
}

fn is_barrier(name: &str) -> bool {
    matches!(
        name,
        "applet"
            | "caption"
            | "html"
            | "marquee"
            | "object"
            | "select"
            | "table"
            | "td"
            | "template"
            | "th"
    )
}

/// The "special" category, leaving out tags that never stay open.
fn is_special(name: &str) -> bool {
    is_barrier(name)
        || matches!(
            name,
            "address"
                | "article"
                | "aside"
                | "blockquote"
                | "body"
                | "button"
                | "center"
                | "colgroup"
                | "dd"
                | "details"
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
                | "isindex"
                | "li"
                | "listing"
                | "main"
                | "menu"
                | "nav"
                | "noscript"
                | "ol"
                | "p"
                | "plaintext"
                | "pre"
                | "section"
                | "summary"
                | "tbody"
                | "tfoot"
                | "thead"
                | "tr"
                | "ul"
        )
}

/// HTML tags that close the SVG or formula they appear in.
fn leaves_foreign(tag: Tag) -> bool {
    match tag.name {
        "b" | "big" | "blockquote" | "body" | "br" | "center" | "code" | "dd" | "div" | "dl"
        | "dt" | "em" | "embed" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "head" | "hr" | "i"
        | "img" | "li" | "listing" | "menu" | "meta" | "nobr" | "ol" | "p" | "pre" | "ruby"
        | "s" | "small" | "span" | "strong" | "strike" | "sub" | "sup" | "table" | "tt" | "u"
        | "ul" | "var" => true,
        "font" => ["color", "face", "size"]
            .iter()
            .any(|name| tag.attribute(name).is_some()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use dom_smoothie::dom_query::{Document, NodeRef};

    use super::*;

    /// Every tag with a rule of its own, and some without one.
    const NAMES: &[&str] = &[
        "a",
        "annotation-xml",
        "applet",
        "b",
        "body",
        "br",
        "button",
        "caption",
        "code",
        "col",
        "colgroup",
        "dd",
        "desc",
        "div",
        "dt",
        "font",
        "foreignobject",
        "form",
        "h1",
        "h2",
        "head",
        "hr",
        "html",
        "i",
        "img",
        "input",
        "isindex",
        "li",
        "math",
        "mglyph",
        "mi",
        "nobr",
        "noscript",
        "object",
        "ol",
        "optgroup",
        "option",
        "p",
        "param",
        "pre",
        "rb",
        "rp",
        "rt",
        "rtc",
        "ruby",
        "select",
        "span",
        "svg",
        "table",
        "tbody",
        "td",
        "template",
        "tfoot",
        "th",
        "thead",
        "title",
        "tr",
        "ul",
        "x-y",
    ];
    const OTHERS: &[&str] = &[
        "x",
        " ",
        "\0",
        "&amp;",
        "<!-- </div> -->",
        "<!--->",
        "<![CDATA[ <b> ]]>",
        "</>",
        "</ >",
        "< ",
        "<b c=1>",
        "<b c=2>",
        "<font color=x>",
        "<svg/>",
        "<g/>",
        "<x a='>' b=\"</p>\" />",
        "<annotation-xml encoding='text/html'>",
        "<script><!--<script></script>--></script>",
        "<style></div></style>",
        "<textarea><p></textarea>",
        "<xmp><p></xmp>",
        "<iframe></p></iframe>",
        "<noframes><p></noframes>",
        "<noembed><p></noembed>",
        "<title></p></title>",
        "<table><tr><td>",
        "<template><col>",
        "<template><tr>",
    ];

    const PAGES: usize = 10_000;

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % limit as u64) as usize
        }

        /// Uses few names per page, so that they affect each other.
        fn page(&mut self) -> String {
            let names: Vec<_> = (0..1 + self.below(8))
                .map(|_| NAMES[self.below(NAMES.len())])
                .collect();
            let others: Vec<_> = (0..1 + self.below(4))
                .map(|_| OTHERS[self.below(OTHERS.len())])
                .collect();
            // A page that has a body, as every real one does.
            let mut page = String::from("<body>");
            for _ in 0..self.below(60) {
                match self.below(8) {
                    0..4 => page += &format!("<{}>", names[self.below(names.len())]),
                    4..6 => page += &format!("</{}>", names[self.below(names.len())]),
                    _ => page += others[self.below(others.len())],
                }
            }
            page
        }
    }

    /// The elements in the real tree, with the content of templates, and how deep they go.
    fn real(html: &str) -> (usize, usize) {
        let doc = Document::from(html);
        let mut todo = vec![(doc.root(), 0)];
        let (mut elements, mut deepest) = (0, 0);
        while let Some((node, depth)) = todo.pop() {
            let mut inside = depth;
            if let Some(element) = node.element_ref() {
                elements += 1;
                inside += 1;
                deepest = deepest.max(inside);
                if let Some(content) = element.template_contents {
                    todo.push((NodeRef::new(content, &doc.tree), inside));
                }
            }
            todo.extend(node.children_it(false).map(|child| (child, inside)));
        }
        (elements, deepest)
    }

    fn modelled(html: &str) -> Option<(usize, usize)> {
        let lower = html.to_ascii_lowercase();
        let mut model = Model::default();
        model.read(Scanner::new(html, &lower)).ok()?;
        // The model leaves out `<head>`.
        Some((model.elements + 1, model.deepest))
    }

    #[test]
    fn follows_the_real_parser() {
        let mut random = Random(0x5eed);
        for n in 0..PAGES {
            let page = random.page();
            // Also without a body, so that the head has to end by itself.
            let start = ["<body>", "", "<noscript>"][n % 3];
            let page = page.replacen("<body>", start, 1);
            let (elements, deepest) = real(&page);
            let (modelled_elements, modelled_deepest) = modelled(&page).unwrap();
            assert_eq!(elements, modelled_elements, "{page:?}");
            // Tags without content add a level. A closed `<form>` can still hold open elements.
            assert!(deepest <= 2 * modelled_deepest + 1, "{page:?}");
        }
    }

    #[test]
    fn never_counts_too_few() {
        // In frames the model counts more than there are. With a doctype, a table closes an open
        // paragraph, so the parser may re-create formatting once more for each paragraph.
        let mut random = Random(0xfeed);
        for n in 0..PAGES {
            let start = ["<!DOCTYPE html>", "<frameset>"][n % 2];
            let page = random.page().replacen("<body>", start, 1);
            let Some((modelled_elements, modelled_deepest)) = modelled(&page) else {
                continue;
            };
            let (elements, deepest) = real(&page);
            assert!(elements <= 2 * modelled_elements, "{page:?}");
            assert!(deepest <= 2 * modelled_deepest + 1, "{page:?}");
        }
    }

    /// The names that the parser may have a rule for, with those of attributes. From `web_atoms`.
    const KNOWN_NAMES: &str = include_str!("../../tests/tag_names.txt");
    const PLACES: [&str; 4] = ["", "<table>", "<svg>", "<math>"];

    /// How deep the real tree gets in each place when `unit` repeats, so that one level too few
    /// becomes many. Fails when the model counts something else.
    fn depths(unit: &str) -> [usize; 4] {
        PLACES.map(|place| {
            let page = format!("<body>{place}{}", unit.repeat(4));
            let (_, real) = real(&page);
            let Some((_, modelled)) = modelled(&page) else {
                // Some mixes with other tags are refused, whatever their depth.
                assert!(unit.contains("<frameset>"), "{page}");
                return real;
            };
            // Tags without content add a level. A closed `<form>` can still hold open elements.
            let most = if unit.contains("form>") { 2 } else { 1 } * modelled + 1;
            // In a table, some elements that the model counts are only open for a moment.
            let least = modelled.saturating_sub(if place == "<table>" { 4 } else { 1 });
            let is_right = (least..=most).contains(&real);
            assert!(is_right, "{page}: {real} deep, not {modelled}");
            real
        })
    }

    /// Runs `work` for all names on several threads.
    fn for_all(names: &[&'static str], work: impl Fn(&'static str) + Sync) {
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        std::thread::scope(|scope| {
            for names in names.chunks(names.len().div_ceil(threads)) {
                scope.spawn(|| names.iter().for_each(|name| work(name)));
            }
        });
    }

    #[test]
    fn knows_every_name_that_the_real_parser_knows() {
        // For another version, take `tag_names.txt` from the `local_names.txt` of its `web_atoms`,
        // in lower case.
        let lock = include_str!("../../../../Cargo.lock").replace('\r', "");
        assert!(lock.contains("name = \"html5ever\"\nversion = \"0.40.1\""));

        let units = |name: &str| {
            [
                "<N>",
                "<N></N>",
                "<N><b></N>",
                "<N><x-y></N>",
                "<p><N>",
                "<b><N></b>",
                "<x-y><N></x-y>",
                "<button><N></button>",
                "<N><li>",
                "<N><dd>",
                "<N><p>",
                "<ruby><N><rb>",
            ]
            .map(|unit| depths(&unit.replace('N', name)))
        };
        let without_rule = units("unknown");
        let with_rule = Mutex::new(vec![]);
        let names: Vec<_> = KNOWN_NAMES.lines().collect();
        for_all(&names, |name| {
            if units(name) != without_rule {
                with_rule.lock().unwrap().push(name);
            }
        });
        let with_rule = with_rule.into_inner().unwrap();
        assert!((100..200).contains(&with_rule.len()), "{with_rule:?}");
        for_all(&with_rule, |a| {
            for b in &with_rule {
                depths(&format!("<{a}><{b}>"));
                depths(&format!("<{a}><{b}></{a}>"));
            }
        });
    }
}
