//! Finds what a page puts around and between the paragraphs of its article: boxes with links to
//! other articles, notes about the author, forms, and tables of contents.
//!
//! A box is known by its structure: where its links lead, and how little else it says. Names of
//! classes only count for small boxes. Losing a real sentence is worse than leaving junk, so every
//! rule has a limit on the text that it may remove.

use std::collections::{HashMap, HashSet};

use dom_smoothie::dom_query::NodeRef;
use url::Url;

use super::choose::{attribute_is, count, hides};
use super::metadata::{MAX_LINK, same_page, same_site, start_of};
use super::{Document, NodeId};

/// Boxes with more letters than this may be part of the article.
pub(super) const MAX_BOX: usize = 600;
/// Letters outside links in a box of links, such as "Recommended for you".
const MAX_LABEL: usize = 80;
/// Titles of articles are longer than this, and names of sections shorter.
const MIN_TITLE: usize = 15;
/// Letters before a link in a line such as "Read also: ...", and in the link itself.
pub(super) const MAX_LEAD: usize = 30;
const MIN_LINKED: usize = 25;
/// Without this much text beside it, a box may be the article.
const MIN_ARTICLE: usize = 300;
/// With less text above it, a box may hold the introduction.
const MIN_BEFORE: usize = 150;
/// Shorter pieces of text are labels and buttons.
const MIN_PIECE: usize = 40;
/// Letters before the name of the author in a line such as "Written by ...".
const MAX_BY: usize = 15;
/// Some pages have the note about an author more than once, such as above and below the text.
const MAX_NOTES: usize = 3;
/// Bytes in a line that only leads to another article. Longer ones are not read.
const MAX_LINE: usize = 1_000;
/// How far into a box its first words are looked for, and how often that is done on a page.
const MAX_STEPS: usize = 200;
const MAX_SEARCHES: usize = 20_000;
/// Of a class or an ID. The rest is not read.
pub(super) const MAX_CLASS: usize = 500;

/// Words in names of classes and IDs that developers give to such boxes. They are in English on
/// most sites, whatever the language of the text.
const NAMES: [&str; 27] = [
    "advert",
    "advertisement",
    "breadcrumb",
    "breadcrumbs",
    "cta",
    "donate",
    "donation",
    "modal",
    "nav",
    "navigation",
    "newsletter",
    "offcanvas",
    "pagination",
    "popup",
    "promo",
    "promotion",
    "recirc",
    "recommended",
    "related",
    "republish",
    "share",
    "sharing",
    "signup",
    "subscribe",
    "subscription",
    "tooltip",
    "upsell",
];
/// The same for a note about the author, which also has to name the author.
const AUTHOR_NAMES: [&str; 7] = [
    "author",
    "autor",
    "autora",
    "bio",
    "byline",
    "contrib",
    "contributor",
];

#[derive(Clone, Copy, PartialEq)]
enum Link {
    /// To a page of the same site.
    Own,
    /// To a place on this page.
    Here,
    /// To a list of articles with the same tag, or to a site for sharing this one.
    Service,
    /// Text outside links, or in one to another site.
    None,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Box,
    List,
    Paragraph,
    Text,
    Other,
}

/// One element or piece of text. The numbers include everything inside.
struct Part<'a> {
    node: NodeRef<'a>,
    parent: usize,
    /// The position after everything inside.
    end: usize,
    role: Role,
    link: Link,
    /// Nobody sees its text, such as that of a script.
    silent: bool,
    /// Letters outside links or in links to other sites, and in each other kind of link.
    plain: usize,
    own: usize,
    here: usize,
    service: usize,
    own_links: usize,
    here_links: usize,
    /// Has a field for an address or for text.
    asks: bool,
    /// Has something to press, such as a link or a button.
    acts: bool,
    /// Has something that only articles have.
    solid: bool,
    /// Letters of real text before this place.
    before: usize,
}

impl Part<'_> {
    fn letters(&self) -> usize {
        self.plain + self.own + self.here + self.service
    }
}

/// Drops the authors that the text itself is about, such as a company, because then a line with the
/// name is no note.
pub(super) fn drop_subjects(page: &Document, authors: &mut Vec<String>) {
    let mut left: Vec<_> = authors
        .iter()
        .map(|author| (author.to_lowercase(), MAX_NOTES))
        .collect();
    let root = page.root();
    // Scripts name the author many times.
    let is_code = |node: &NodeRef| node.has_name("script") || node.has_name("style");
    let texts = root.descendants_it().filter(NodeRef::is_text);
    let texts = texts.filter(|text| !text.parent().is_some_and(|parent| is_code(&parent)));
    for text in texts.map(|node| node.text()) {
        if left.is_empty() {
            break;
        }
        if count(&text) >= MIN_PIECE {
            let text = text.to_lowercase();
            left.retain_mut(|(author, left)| {
                !text.contains(author.as_str()) || left.checked_sub(1).map(|n| *left = n).is_some()
            });
        }
    }
    authors.retain(|author| left.iter().any(|(name, _)| *name == author.to_lowercase()));
}

/// The elements around the article, each with everything inside.
pub(super) fn around(page: &Document, url: &Url, authors: &[String]) -> HashSet<NodeId> {
    let (parts, article) = read(page, url);
    let mut found = HashSet::new();
    if article < MIN_ARTICLE {
        return found;
    }
    let mut search = Search {
        parts: &parts,
        authors,
        article,
        left: MAX_SEARCHES,
    };
    let mut next = 0;
    while let Some(part) = parts.get(next) {
        if search.is_around(next) {
            found.insert(part.node.id);
            found.extend(label_before(&part.node));
            next = part.end;
        } else {
            next += 1;
        }
    }
    found
}

/// Reads a page once. Also gives the letters of all its real text.
fn read<'a>(page: &'a Document, url: &Url) -> (Vec<Part<'a>>, usize) {
    let mut places = HashMap::new();
    let mut parts: Vec<Part> = vec![];
    let mut article = 0;
    for node in page.root().descendants() {
        let place = parts.len();
        let parent = node.parent().and_then(|parent| places.get(&parent.id));
        let parent = parent.copied().unwrap_or(place);
        let (link, silent) = parts
            .get(parent)
            .map_or((Link::None, false), |part| (part.link, part.silent));
        let mut part = Part {
            node,
            parent,
            end: place + 1,
            role: Role::Other,
            link,
            silent,
            plain: 0,
            own: 0,
            here: 0,
            service: 0,
            own_links: 0,
            here_links: 0,
            asks: false,
            acts: false,
            solid: false,
            before: article,
        };
        if node.is_text() {
            part.role = Role::Text;
            // The links of a folded table of contents are hidden, but they say what it is.
            if !silent || link == Link::Here {
                let count = count(&node.text());
                match link {
                    Link::None => part.plain = count,
                    Link::Own => part.own = count,
                    Link::Here => part.here = count,
                    Link::Service => part.service = count,
                }
                if link == Link::None && count >= MIN_PIECE {
                    article += count;
                }
            }
        } else {
            read_element(&mut part, url);
            places.insert(node.id, place);
        }
        parts.push(part);
    }
    // Children come after their parents.
    for place in (1..parts.len()).rev() {
        let (before, rest) = parts.split_at_mut(place);
        let part = &rest[0];
        if let Some(parent) = before.get_mut(part.parent) {
            parent.end = parent.end.max(part.end);
            parent.plain += part.plain;
            parent.own += part.own;
            parent.here += part.here;
            parent.service += part.service;
            parent.own_links += part.own_links;
            parent.here_links += part.here_links;
            parent.asks |= part.asks;
            parent.acts |= part.acts;
            parent.solid |= part.solid;
        }
    }
    (parts, article)
}

/// The line before a box when it only announces it, such as "Read also:".
fn label_before(node: &NodeRef) -> Option<NodeId> {
    let before = node.prev_element_sibling()?;
    if !before.has_name("p") && !before.has_name("div") {
        return None;
    }
    let mut text = String::new();
    // Reading a long text takes time.
    for (step, inside) in before.descendants_it().enumerate() {
        if step >= MAX_STEPS || text.len() > MAX_LINE {
            return None;
        }
        if inside.is_text() {
            text.push_str(start_of(&inside.text(), MAX_LINE + 1));
        }
    }
    let is_label =
        text.len() <= MAX_LINE && count(&text) <= MAX_LEAD && text.trim_end().ends_with(':');
    is_label.then_some(before.id)
}

fn read_element(part: &mut Part, url: &Url) {
    let Some(name) = part.node.node_name() else {
        return;
    };
    part.silent |= hides(&part.node);
    part.acts = matches!(&*name, "a" | "button" | "input");
    match &*name {
        "div" | "section" | "article" | "aside" | "nav" | "footer" | "form" | "header"
        | "address" | "dialog" => part.role = Role::Box,
        "ul" | "ol" => part.role = Role::List,
        "p" => part.role = Role::Paragraph,
        "h1" | "blockquote" | "pre" | "table" | "math" => part.solid = true,
        "script" | "style" | "noscript" | "template" | "svg" | "button" | "select" | "head" => {
            part.silent = true;
        }
        "input" => part.asks = attribute_is(&part.node, "type", "email"),
        "textarea" => {
            part.asks = true;
            part.silent = true;
        }
        "a" => {
            part.link = kind_of_link(&part.node, url);
            part.own_links = usize::from(part.link == Link::Own);
            part.here_links = usize::from(part.link == Link::Here);
        }
        _ => {}
    }
}

fn kind_of_link(link: &NodeRef, url: &Url) -> Link {
    let Some(href) = link.attr("href").filter(|href| href.len() <= MAX_LINK) else {
        return Link::None;
    };
    let href = href.trim();
    if href.starts_with('#') && href.len() > 1 {
        return Link::Here;
    }
    let Ok(to) = url.join(href) else {
        return Link::None;
    };
    let rel = link.attr("rel").unwrap_or_default();
    if rel.split_ascii_whitespace().any(|word| word == "tag") {
        Link::Service
    } else if same_site(&to, url) {
        match to.fragment() {
            Some(_) if same_page(&to, url) => Link::Here,
            _ => Link::Own,
        }
    } else if to.query().is_some_and(|query| {
        // Sites for sharing get the address of the page.
        let path = url.path().trim_matches('/');
        path.len() > MIN_TITLE && query.replace("%2F", "/").replace("%2f", "/").contains(path)
    }) {
        Link::Service
    } else {
        Link::None
    }
}

struct Search<'a> {
    parts: &'a [Part<'a>],
    authors: &'a [String],
    /// Letters of all the real text of the page.
    article: usize,
    /// How often first words may still be read.
    left: usize,
}

impl Search<'_> {
    fn is_around(&mut self, place: usize) -> bool {
        let part = &self.parts[place];
        if part.silent || part.letters() == 0 {
            return false;
        }
        let minor = part.letters() * 4 <= self.article;
        let small = minor && part.letters() <= MAX_BOX;
        match part.role {
            Role::Box => {
                is_contents(part)
                    || is_box_of_links(part)
                    || self.has_cards(place)
                    || minor && is_dialog(&part.node)
                    || small
                        && (self.has_short_links(part)
                            || !part.solid && (part.asks || self.is_named(part))
                            || self.is_about_author(place))
            }
            Role::List => is_contents(part) || small && self.has_short_links(part),
            Role::Paragraph => {
                small && (self.only_leads_elsewhere(place) || self.is_about_author(place))
            }
            Role::Text | Role::Other => false,
        }
    }

    /// Whether an element stands after most of the text.
    fn is_late(&self, part: &Part) -> bool {
        part.before * 5 > self.article * 3
    }

    /// Whether an element is mostly tags or links for sharing, or stands after the text and is
    /// mostly links to sections of the site.
    fn has_short_links(&self, part: &Part) -> bool {
        let linked = part.own + part.service;
        let short = part.own_links >= 3 && part.own < MIN_TITLE * part.own_links;
        !part.solid
            && linked >= 4 * (part.plain + part.here)
            && (part.service > 2 * part.own || short && self.is_late(part))
    }

    /// Whether a box after the text is a row of equal boxes, each with a link to another page of the
    /// site. The link may be empty and cover the box.
    fn has_cards(&self, place: usize) -> bool {
        let part = &self.parts[place];
        if part.solid || !self.is_late(part) || part.own_links < 2 || part.letters() > self.article
        {
            return false;
        }
        let mut next = place + 1;
        let mut first = None;
        let (mut cards, mut inside) = (0, 0);
        while next < part.end {
            let child = &self.parts[next];
            next = child.end;
            if child.own_links == 0 || !(1..=MAX_BOX).contains(&child.letters()) {
                continue;
            }
            let Some(class) = child.node.class().and_then(|class| first_word(&class)) else {
                continue;
            };
            if *first.get_or_insert_with(|| class.clone()) == class {
                cards += 1;
                inside += child.letters();
            }
        }
        cards >= 2 && inside * 5 >= part.letters() * 4
    }

    /// Whether the name of a box says that it is not part of the article. A name alone is not enough
    /// for real text: such boxes want something pressed. Above the text a box can hold the
    /// introduction, whatever its name, and a long line in a menu is no text yet.
    fn is_named(&self, part: &Part) -> bool {
        part.before >= MIN_BEFORE
            && (part.acts || part.letters() <= MAX_LABEL)
            && has_name(&part.node, &NAMES)
    }

    /// Whether a box starts with the name of the author. One before most of the text can be an
    /// introduction, so it also needs a class that says what it is, as a paragraph always does.
    fn is_about_author(&mut self, place: usize) -> bool {
        let part = &self.parts[place];
        if part.solid || self.authors.is_empty() {
            return false;
        }
        let late = part.role == Role::Box && part.before * 2 > self.article;
        if !late && !has_name(&part.node, &AUTHOR_NAMES) {
            return false;
        }
        let text = self.first_words(place);
        self.authors.iter().any(|author| is_by(&text, author))
    }

    /// The first pieces of text in an element.
    fn first_words(&mut self, place: usize) -> String {
        let mut text = String::new();
        if self.left == 0 {
            return text;
        }
        self.left -= 1;
        let inside = &self.parts[place + 1..self.parts[place].end];
        for part in inside.iter().take(MAX_STEPS) {
            if part.role == Role::Text && !part.silent {
                // Boxes in boxes read the same text again.
                text.push_str(start_of(part.node.text().trim_start(), MAX_BOX));
                text.push(' ');
                if text.len() > MAX_BOX {
                    break;
                }
            }
        }
        text
    }

    /// Whether a paragraph is a short text and then a link to another article, such as "Read also:
    /// ...". The short text may be in the link.
    fn only_leads_elsewhere(&mut self, place: usize) -> bool {
        let part = &self.parts[place];
        if part.own < MIN_LINKED || part.plain > MAX_LEAD || part.here + part.service > 0 {
            return false;
        }
        if self.left == 0 || part.end - place > MAX_STEPS {
            return false;
        }
        self.left -= 1;
        let inside = &self.parts[place + 1..part.end];
        let Some(last) = inside.iter().rposition(|part| part.node.has_name("a")) else {
            return false;
        };
        let mut texts = inside.iter().filter(|part| part.role == Role::Text);
        if texts.any(|part| part.node.text().len() > MAX_LINE) {
            return false;
        }
        let texts = |parts: &[Part]| -> String {
            let texts = parts.iter().filter(|part| part.role == Role::Text);
            texts.map(|part| part.node.text().to_string()).collect()
        };
        let end = inside[last].end - place - 1;
        let (lead, linked) = (texts(&inside[..last]), texts(&inside[last..end]));
        if count(&texts(&inside[end..])) > 0 {
            return false;
        }
        if count(&lead) == 0 {
            let split = linked.split_once([':', '|']);
            return split.is_some_and(|(lead, title)| {
                (1..=MAX_LEAD).contains(&count(lead)) && count(title) >= MIN_LINKED
            });
        }
        count(&lead) <= MAX_LEAD
            && lead.trim_end().ends_with([':', '|'])
            && count(&linked) >= MIN_LINKED
    }
}

/// Whether nearly everything in an element leads to other places on the page.
fn is_contents(part: &Part) -> bool {
    part.here_links >= 3
        && part.plain + part.own + part.service <= MAX_LEAD
        && part.here > part.plain
}

/// Whether a box has titles of other articles on the site and little else.
fn is_box_of_links(part: &Part) -> bool {
    let rest = part.plain + part.here + part.service;
    !part.solid
        && rest <= MAX_LABEL
        && part.own >= 2 * rest
        // A single link needs a label. Without one it may be a paragraph.
        && (part.own_links > 1 || part.own_links == 1 && rest > 0)
        && part.own >= MIN_TITLE * part.own_links
}

fn is_dialog(node: &NodeRef) -> bool {
    node.has_name("dialog")
        || attribute_is(node, "role", "dialog")
        || attribute_is(node, "aria-modal", "true")
}

/// Whether one of these is a whole word in the class or the ID of an element.
fn has_name(node: &NodeRef, names: &[&str]) -> bool {
    ["class", "id"].iter().any(|attribute| {
        node.attr(attribute).is_some_and(|value| {
            let mut word = String::new();
            let mut after_small = false;
            for c in value.chars().take(MAX_CLASS).chain([' ']) {
                // `newsletterBox` is two words too.
                if !c.is_ascii_alphabetic() || after_small && c.is_ascii_uppercase() {
                    if names.contains(&word.as_str()) {
                        return true;
                    }
                    word.clear();
                }
                if c.is_ascii_alphabetic() {
                    word.push(c.to_ascii_lowercase());
                }
                after_small = c.is_ascii_lowercase();
            }
            false
        })
    })
}

/// Whether a text starts with the name of its author, or with a few words such as "Written by" and
/// then the name. Not when the name says who speaks.
pub(super) fn is_by(text: &str, author: &str) -> bool {
    let line = |text: &str| {
        let words: Vec<_> = text.split_whitespace().collect();
        words.join(" ").to_lowercase()
    };
    let author = line(author);
    // A single word can be the start of any sentence.
    if !author.contains(' ') {
        return false;
    }
    let text = line(text);
    let Some((before, after)) = text.split_once(&author) else {
        return false;
    };
    count(before) <= MAX_BY
        && !after.trim_start().starts_with(':')
        && !after.starts_with(char::is_alphanumeric)
}

/// Boxes of one kind share their first class, and the next ones can say what is in each.
fn first_word(text: &str) -> Option<String> {
    text.split_ascii_whitespace().next().map(str::to_owned)
}
