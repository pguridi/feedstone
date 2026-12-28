//! Finds what a page puts around and between the paragraphs of its article: boxes with links to
//! other articles, notes about the author, forms, and tables of contents.
//!
//! This only names boxes. What the article is gets chosen on the whole page, and then the named
//! boxes are taken out of it, so text in no such box cannot get lost.
//!
//! A box is known by its structure: where its links lead, and how little else it says. Losing a real
//! sentence is worse than leaving junk, so no rule may take more than `MAX_BOX` letters or a quarter
//! of the page at once. A table of contents may be longer, because its lines are also headings.
//! `choose` limits what all of them take together.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use dom_smoothie::dom_query::NodeRef;
use url::Url;

use super::choose::{attribute_is, count, hides, letters};
use super::metadata::{MAX_LINK, same_page, same_site, start_of};
use super::{Document, NodeId};
use crate::hash::fnv1a;

/// Boxes with more letters than this may be part of the article.
const MAX_BOX: usize = 600;
/// Letters outside links in a box that is only known by its name or its form.
const MAX_SAID: usize = 250;
/// Letters outside links in a box of links, such as "Recommended for you".
const MAX_LABEL: usize = 80;
/// Titles of articles are longer than this, and names of sections shorter.
const MIN_TITLE: usize = 15;
/// Letters in a line that only announces what comes next.
const MAX_LEAD: usize = 30;
/// Links to places on the page in a table of contents.
const MIN_CONTENTS: usize = 3;
/// Without this much text beside it, a box may be the article.
const MIN_ARTICLE: usize = 300;
/// With less text above it, a box may hold the introduction.
const MIN_BEFORE: usize = 150;
/// Shorter pieces of text are labels and buttons.
const MIN_PIECE: usize = 40;
/// Letters before the name of the author in a line such as "Written by ...".
const MAX_BY: usize = 15;
/// Bytes of a line that are read. Longer ones are no label and no title.
const MAX_LINE: usize = 1_000;
/// How far into an element its first words are looked for, and how often that is done on a page.
const MAX_STEPS: usize = 200;
const MAX_SEARCHES: usize = 20_000;
/// Of a class. The rest is not read.
pub(super) const MAX_CLASS: usize = 500;

/// What a paragraph says before a link to another article of the site. Other words before a link,
/// such as "Correction:" or "January:", belong to the text.
static LEADS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let leads = [
        "read also",
        "also read",
        "lea también",
        "lee también",
        "leé también",
        "leer también",
        "te puede interesar",
        "también te puede interesar",
        "leia também",
    ];
    leads.into_iter().map(letters).collect()
});
/// Words in names of classes that developers give to such boxes. They are in English on
/// most sites, whatever the language of the text. IDs do not count: many are made from headings.
const NAMES: [&str; 24] = [
    "advert",
    "advertisement",
    "breadcrumb",
    "breadcrumbs",
    "donate",
    "donation",
    "modal",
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
const AUTHOR_NAMES: [&str; 6] = ["author", "autor", "autora", "bio", "contrib", "contributor"];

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
    Heading,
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
    /// A hash of the address of one of those, and whether another one leads elsewhere.
    own_page: Option<u64>,
    several_pages: bool,
    /// Has a sentence outside headings and links. It may be about a product, or tell what a story is
    /// about.
    says: bool,
    /// Those that have a heading or a picture, or are in a heading.
    card_links: usize,
    here_links: usize,
    /// Has a heading or a picture.
    rich: bool,
    /// Has a field for an address or for text.
    asks: bool,
    /// Has a button or a field. Links do not count.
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

/// The elements around the article, each with everything inside.
pub(super) fn around(page: &Document, url: &Url, authors: &[String]) -> HashSet<NodeId> {
    let (parts, article) = read(page, url);
    let mut found = HashSet::new();
    if article < MIN_ARTICLE {
        return found;
    }
    let authors = authors.iter().map(|author| line(author));
    let mut search = Search {
        repeated: repeated_links(&parts),
        parts: &parts,
        // A single word can be the start of any sentence.
        authors: authors.filter(|author| author.contains(' ')).collect(),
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

/// For each place, how many links before it lead to a place on the page and say the same as one of
/// its headings.
fn repeated_links(parts: &[Part]) -> Vec<usize> {
    if !parts.iter().any(|part| part.here_links >= MIN_CONTENTS) {
        return vec![0; parts.len() + 1];
    }
    // Either may have a number in front.
    let title = |place| {
        let text = letters(&first_words(parts, place));
        text.trim_start_matches(|c: char| c.is_ascii_digit())
            .to_owned()
    };
    let headings = (0..parts.len()).filter(|place| parts[*place].role == Role::Heading);
    let headings: HashSet<_> = headings.take(MAX_SEARCHES).map(title).collect();
    let mut count = 0;
    let mut before = Vec::with_capacity(parts.len() + 1);
    for (place, part) in parts.iter().enumerate() {
        before.push(count);
        if part.here_links > 0 && part.node.has_name("a") {
            let title = title(place);
            count += usize::from(!title.is_empty() && headings.contains(&title));
        }
    }
    before.push(count);
    before
}

/// The first pieces of text in an element, also those that are folded away.
fn first_words(parts: &[Part], place: usize) -> String {
    let mut text = String::new();
    let inside = &parts[place + 1..parts[place].end];
    let texts = inside
        .iter()
        .take(MAX_STEPS)
        .filter(|part| part.role == Role::Text);
    for part in texts {
        // Boxes in boxes read the same text again.
        text.push_str(start_of(&part.node.text(), MAX_LINE));
        text.push(' ');
        if text.len() > MAX_LINE {
            break;
        }
    }
    text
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
            own_page: None,
            several_pages: false,
            says: false,
            card_links: 0,
            rich: false,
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
                    part.says = true;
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
        let part = &mut rest[0];
        if part.link == Link::Own && part.node.has_name("a") {
            part.card_links = usize::from(part.rich || is_in_heading(&part.node));
        }
        if let Some(parent) = before.get_mut(part.parent) {
            parent.end = parent.end.max(part.end);
            parent.plain += part.plain;
            parent.own += part.own;
            parent.here += part.here;
            parent.service += part.service;
            parent.own_links += part.own_links;
            let differ = |(one, other)| one != other;
            parent.several_pages |=
                part.several_pages || parent.own_page.zip(part.own_page).is_some_and(differ);
            parent.own_page = parent.own_page.or(part.own_page);
            // Of what is hidden, nothing is `plain`.
            parent.says |= part.says && part.role != Role::Heading;
            parent.card_links += part.card_links;
            parent.here_links += part.here_links;
            parent.rich |= part.rich;
            parent.asks |= part.asks;
            parent.acts |= part.acts;
            parent.solid |= part.solid;
        }
    }
    (parts, article)
}

/// Whether a link is in a heading, directly or in one element such as a `span`.
fn is_in_heading(link: &NodeRef) -> bool {
    link.ancestors_it(Some(2)).any(|parent| is_heading(&parent))
}

fn is_heading(node: &NodeRef) -> bool {
    ["h2", "h3", "h4", "h5", "h6"]
        .iter()
        .any(|name| node.has_name(name))
}

/// The line before a box when it only announces it. Something else may follow the box, and then the
/// line may announce that.
fn label_before(node: &NodeRef) -> Option<NodeId> {
    let before = node.prev_element_sibling()?;
    let heading = is_heading(&before);
    if !heading && !before.has_name("p") && !before.has_name("div") {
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
    let is_last = || {
        node.next_element_sibling()
            .is_none_or(|next| is_heading(&next))
    };
    let is_label = count(&text) <= MAX_LEAD
        && (LEADS.contains(&letters(&text))
            || (heading || text.trim_end().ends_with(':')) && is_last());
    is_label.then_some(before.id)
}

fn read_element(part: &mut Part, url: &Url) {
    let Some(name) = part.node.node_name() else {
        return;
    };
    part.silent |= hides(&part.node);
    part.acts = matches!(&*name, "button" | "input");
    match &*name {
        "div" | "section" | "article" | "aside" | "nav" | "footer" | "form" | "header"
        | "address" | "dialog" => part.role = Role::Box,
        "ul" | "ol" => part.role = Role::List,
        "p" => part.role = Role::Paragraph,
        "h1" => {
            part.role = Role::Heading;
            part.solid = true;
        }
        "h2" | "h3" | "h4" | "h5" | "h6" => {
            part.role = Role::Heading;
            part.rich = true;
        }
        "img" => part.rich = true,
        "blockquote" | "pre" | "table" | "dl" | "math" => part.solid = true,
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
            let href = part.node.attr("href").filter(|_| part.link == Link::Own);
            part.own_page = href.map(|href| fnv1a(href.as_bytes()));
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
    let is_said = |name| rel.split_ascii_whitespace().any(|word| word == name);
    if is_said("tag") {
        Link::Service
    } else if is_said("sponsored") {
        // To a shop, also when the link goes through the site.
        Link::None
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
    /// As `line` writes them.
    authors: Vec<String>,
    /// Of `repeated_links`.
    repeated: Vec<usize>,
    /// Letters of all the real text of the page.
    article: usize,
    /// How often first words may still be read.
    left: usize,
}

impl Search<'_> {
    /// Of `first_words`, as long as the page may still be searched.
    fn first_words(&mut self, place: usize) -> Option<String> {
        self.left = self.left.checked_sub(1)?;
        Some(first_words(self.parts, place))
    }

    fn is_around(&mut self, place: usize) -> bool {
        let part = &self.parts[place];
        // Something solid is only in articles, or is the title of the page.
        if part.silent || part.solid || part.letters() == 0 {
            return false;
        }
        if part.letters() * 4 > self.article {
            return false;
        }
        if matches!(part.role, Role::Box | Role::List) && self.is_contents(place) {
            return true;
        }
        if part.letters() > MAX_BOX {
            return false;
        }
        match part.role {
            Role::Box => {
                has_services(part)
                    || is_box_of_links(part)
                    || self.has_cards(place)
                    || part.plain <= MAX_SAID
                        && (is_form(part) || is_named(part) || is_dialog(&part.node))
                    || self.is_about_author(place)
            }
            Role::List => has_services(part),
            Role::Paragraph => self.only_leads_elsewhere(place) || self.is_about_author(place),
            Role::Heading | Role::Text | Role::Other => false,
        }
    }

    /// Whether nearly everything in an element leads to other places on the page, and says the same
    /// as the headings there. So it holds nothing that is not also in the text.
    fn is_contents(&self, place: usize) -> bool {
        let part = &self.parts[place];
        let repeated = self.repeated[part.end] - self.repeated[place];
        part.here_links >= MIN_CONTENTS
            && part.plain + part.own + part.service <= MAX_LEAD
            && repeated * 5 >= part.here_links * 4
    }

    /// Whether a box after the text is a row of equal boxes, each with a heading or a picture and a
    /// link to another page of the site. The link may be empty and cover the box.
    fn has_cards(&self, place: usize) -> bool {
        let part = &self.parts[place];
        let is_late = part.before * 5 > self.article * 3;
        if !is_late || part.own_links < 2 || part.says {
            return false;
        }
        let mut next = place + 1;
        let mut first = None;
        let (mut cards, mut inside) = (0, 0);
        while next < part.end {
            let child = &self.parts[next];
            next = child.end;
            if child.own_links == 0 || !child.rich || child.role != Role::Box {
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

    /// Whether an element starts with the name of the author, and has a class that says that it is
    /// about them. The name alone is no sign: it may say who speaks or who reviews. Above the text the
    /// introduction may stand beside the name.
    fn is_about_author(&mut self, place: usize) -> bool {
        let part = &self.parts[place];
        let is_after_text = part.before * 2 >= self.article;
        if !is_after_text || !has_name(&part.node, &AUTHOR_NAMES) {
            return false;
        }
        let Some(text) = self.first_words(place) else {
            return false;
        };
        let text = line(&text);
        self.authors.iter().any(|author| is_by(&text, author))
    }

    /// Whether a paragraph is only a known phrase and then a link to another article, such as "Read
    /// also: ...". The phrase may be in the link.
    fn only_leads_elsewhere(&mut self, place: usize) -> bool {
        let part = &self.parts[place];
        let has_link = part.own >= MIN_TITLE && part.own_links == 1;
        if !has_link || part.here + part.service > 0 || part.plain > MAX_LEAD {
            return false;
        }
        let Some(text) = self.first_words(place) else {
            return false;
        };
        let lead = text.split_once([':', '|']).map(|(lead, _)| letters(lead));
        // Outside the link is nothing else.
        lead.is_some_and(|lead| {
            LEADS.contains(&lead) && (part.plain == 0 || part.plain == count(&lead))
        })
    }
}

/// Whether an element is mostly tags or links for sharing.
fn has_services(part: &Part) -> bool {
    part.service > 2 * part.own && part.own + part.service >= 4 * (part.plain + part.here)
}

/// Whether a box in or after the text has titles of other articles on the site and little else. A
/// list of links that the author wrote looks the same, but has no cards. A single link may be the
/// name of a product or the heading of a section, so its box needs a name.
fn is_box_of_links(part: &Part) -> bool {
    let rest = part.plain + part.here + part.service;
    let is_aside = part.node.has_name("aside") || part.node.has_name("nav");
    let is_said = is_aside || has_name(&part.node, &NAMES);
    part.before >= MIN_BEFORE
        && rest <= MAX_LABEL
        && part.own >= 2 * rest
        && part.own >= MIN_TITLE * part.own_links
        && part.own_links > 0
        && (is_said || part.several_pages && part.card_links * 2 >= part.own_links)
}

/// Whether the name of a box says that it is not part of the article. A name alone is not enough
/// for real text: such boxes want something pressed. A link is a weaker sign than a button, because
/// sentences have links too. Above the text a box can hold the introduction, whatever its name, and
/// a long line in a menu is no text yet.
fn is_named(part: &Part) -> bool {
    part.before >= MIN_BEFORE
        && (part.acts || part.letters() <= MAX_LABEL && part.own_links + part.here_links > 0)
        && has_name(&part.node, &NAMES)
}

/// Whether a box asks for an address. Above the text the introduction may be in the same box.
fn is_form(part: &Part) -> bool {
    part.asks && part.before >= MIN_BEFORE
}

fn is_dialog(node: &NodeRef) -> bool {
    node.has_name("dialog")
        || attribute_is(node, "role", "dialog")
        || attribute_is(node, "aria-modal", "true")
}

/// Whether one of these is a whole word in the class of an element.
fn has_name(node: &NodeRef, names: &[&str]) -> bool {
    let Some(value) = node.class() else {
        return false;
    };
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
}

/// A text in small letters, with one space between words.
fn line(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// Whether a text starts with the name of its author, or with a few words such as "Written by" and
/// then the name. Not when the name says who speaks. Both are written by `line`.
fn is_by(text: &str, author: &str) -> bool {
    text.split_once(author).is_some_and(|(before, after)| {
        count(before) <= MAX_BY
            && !after.trim_start().starts_with(':')
            && !after.starts_with(char::is_alphanumeric)
    })
}

/// Boxes of one kind share their first class, and the next ones can say what is in each.
fn first_word(text: &str) -> Option<String> {
    text.split_ascii_whitespace().next().map(str::to_owned)
}
