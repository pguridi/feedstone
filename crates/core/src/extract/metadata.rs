//! Collects and checks article metadata.

use std::collections::HashMap;
use std::slice;

use dom_smoothie::dom_query::{Document, NodeData, NodeRef};
use jiff::{Timestamp, civil, fmt::rfc2822, tz::Offset};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

/// Longest text kept for each field, in characters.
const MAX_TITLE: usize = 500;
const MAX_DESCRIPTION: usize = 2_000;
const MAX_NAME: usize = 200;
const MAX_KIND: usize = 40;
const MAX_LINK: usize = 2_048;
const MAX_AUTHORS: usize = 20;
/// All JSON-LD read from one page, in bytes. Parsed JSON takes many times its size in memory.
const MAX_JSON_LD: usize = 1_000_000;
/// How much of an element is searched for its text, so nested elements stay cheap.
const MAX_NODES: usize = 1_000;
const MAX_NODE_TEXT: usize = 10_000;
/// Language detection needs this many letters, and reads this many characters.
const MIN_LETTERS: usize = 100;
const MAX_DETECT: usize = 10_000;

/// Where a value was found. Earlier variants are trusted more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Origin {
    JsonLd,
    /// The page's `meta` and `link` tags, and its `lang` attribute.
    Meta,
    Feed,
    /// Visible markup, such as the `h1`, and the `title` element.
    Markup,
    /// Worked out from the text. Only the language is.
    Detected,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sourced<T> {
    pub value: T,
    pub origin: Origin,
}

/// The structured facts about one article. All of it is outside content: plain, limited text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    pub title: Option<Sourced<String>>,
    pub authors: Option<Sourced<Vec<String>>>,
    pub published: Option<Sourced<Timestamp>>,
    pub updated: Option<Sourced<Timestamp>>,
    pub description: Option<Sourced<String>>,
    pub image: Option<Sourced<Url>>,
    pub language: Option<Sourced<String>>,
    pub site_name: Option<Sourced<String>>,
    pub section: Option<Sourced<String>>,
    pub kind: Option<Sourced<String>>,
    pub canonical: Option<Sourced<Url>>,
    pub word_count: u32,
}

/// Collects what the page says about itself. `text` is the article's plain text.
pub fn page_metadata(doc: &Document, url: &Url, text: &str) -> Metadata {
    let page = Page::new(doc);
    let canonical = page
        .canonical_links()
        .iter()
        .filter_map(|link| web_link(url, link))
        .find(|link| same_site(link, url));

    let roots = json_ld(doc);
    let data = LinkedData::new(&roots);
    let about: Vec<_> = canonical.iter().chain([url]).map(page_key).collect();
    let article = data.article(&about, Some(url));
    let from_json = |key, inner: &[&str], max| {
        data.strings(article, key, inner)
            .find_map(|text| plain(text, max))
    };
    let json_date = |key| data.strings(article, key, &[]).find_map(date);

    let published = first(
        json_date("datePublished"),
        page.meta_value(
            &[
                "article:published_time",
                "og:article:published_time",
                "datepublished",
                "date",
                "dc.date",
                "dc.date.issued",
            ],
            date,
        ),
        page.only("[itemprop=datePublished]", date)
            .or_else(|| page.only("time:not([itemprop])", date)),
    );
    let updated = first(
        json_date("dateModified"),
        page.meta_value(
            &["article:modified_time", "og:updated_time", "datemodified"],
            date,
        ),
        page.only("[itemprop=dateModified]", date),
    );
    let declared = first(
        data.strings(article, "inLanguage", &["alternateName", "name"])
            .find_map(language_tag),
        page.language(),
        None,
    );

    Metadata {
        title: first(
            from_json("headline", &[], MAX_TITLE).or_else(|| from_json("name", &[], MAX_TITLE)),
            page.meta_text(&["og:title", "twitter:title"], MAX_TITLE),
            page.only("h1", |text| plain(text, MAX_TITLE))
                .or_else(|| page.only("head title", |text| plain(text, MAX_TITLE))),
        ),
        authors: first(
            author_names(data.strings(article, "author", &["name"])),
            ["author", "article:author", "dc.creator"]
                .iter()
                .find_map(|key| author_names(page.meta(key))),
            [
                "[itemprop=author] [itemprop=name]",
                "[itemprop=author]:not([itemscope])",
                "[rel~=author]",
            ]
            .iter()
            .find_map(|place| page.only(place, |text| author_names([text]))),
        ),
        updated: not_before(updated, &published),
        published,
        description: first(
            from_json("description", &[], MAX_DESCRIPTION),
            page.meta_text(
                &["og:description", "description", "twitter:description"],
                MAX_DESCRIPTION,
            ),
            None,
        ),
        image: first(
            data.strings(article, "image", &["url", "contentUrl"])
                .find_map(|link| web_link(url, link)),
            page.meta_value(&["og:image", "og:image:url", "twitter:image"], |link| {
                web_link(url, link)
            }),
            None,
        ),
        language: choose_language(declared, detect_language(text)),
        site_name: first(
            from_json("publisher", &["name"], MAX_NAME),
            page.meta_text(&["og:site_name", "application-name"], MAX_NAME),
            None,
        ),
        section: first(
            from_json("articleSection", &["name"], MAX_NAME),
            page.meta_text(&["article:section"], MAX_NAME),
            None,
        ),
        kind: first(
            kind(article).map(String::from),
            // Such as `article` or `video.other`.
            page.meta_value(&["og:type"], |kind| {
                plain(kind.split('.').next()?, MAX_KIND).map(|kind| kind.to_lowercase())
            }),
            None,
        ),
        canonical: first(None, canonical, None),
        word_count: count_words(text),
    }
}

/// Combines what a page and its feed say about one article.
pub fn merge(page: Metadata, feed: Metadata) -> Metadata {
    let published = better(page.published, feed.published);
    let language = match (page.language, feed.language) {
        (Some(page), Some(feed)) if page.origin == Origin::Detected => {
            choose_language(Some(feed), Some(page))
        }
        (page, feed) => better(page, feed),
    };
    Metadata {
        title: better(page.title, feed.title),
        authors: better(page.authors, feed.authors),
        updated: not_before(better(page.updated, feed.updated), &published),
        published,
        description: better(page.description, feed.description),
        image: better(page.image, feed.image),
        language,
        site_name: better(page.site_name, feed.site_name),
        section: better(page.section, feed.section),
        kind: better(page.kind, feed.kind),
        // Only the page was checked against its own address, so a feed cannot claim another
        // site's article.
        canonical: page.canonical,
        word_count: match page.word_count {
            0 => feed.word_count,
            count => count,
        },
    }
}

/// The date to order by. A missing or future date must not keep an article at the top.
pub fn sort_date(m: &Metadata, first_seen: Timestamp) -> Timestamp {
    m.published
        .as_ref()
        .map_or(first_seen, |published| published.value.min(first_seen))
}

fn first<T>(json_ld: Option<T>, meta: Option<T>, markup: Option<T>) -> Option<Sourced<T>> {
    let found = |value: Option<T>, origin| value.map(|value| Sourced { value, origin });
    found(json_ld, Origin::JsonLd)
        .or(found(meta, Origin::Meta))
        .or(found(markup, Origin::Markup))
}

fn better<T>(page: Option<Sourced<T>>, feed: Option<Sourced<T>>) -> Option<Sourced<T>> {
    match (page, feed) {
        (Some(page), Some(feed)) if feed.origin < page.origin => Some(feed),
        (page, feed) => page.or(feed),
    }
}

fn not_before(
    updated: Option<Sourced<Timestamp>>,
    published: &Option<Sourced<Timestamp>>,
) -> Option<Sourced<Timestamp>> {
    updated.filter(|updated| {
        published
            .as_ref()
            .is_none_or(|published| updated.value >= published.value)
    })
}

/// Outside text as one line of at most `max` characters, or `None` when nothing is left.
/// Drops control characters and those that hide or reorder text.
pub(super) fn plain(text: &str, max: usize) -> Option<String> {
    let mut line = String::new();
    let mut length = 0;
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = length > 0;
            continue;
        }
        let hidden = matches!(c, '\u{200b}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
        if c.is_control() || hidden {
            continue;
        }
        if length + usize::from(space) >= max {
            break;
        }
        if space {
            line.push(' ');
            length += 1;
            space = false;
        }
        line.push(c);
        length += 1;
    }
    (length > 0).then_some(line)
}

/// The start of an element's text. Reads a limited part of it.
pub(super) fn node_text(node: &NodeRef) -> String {
    let mut text = String::new();
    for part in node.descendants_it().take(MAX_NODES) {
        part.query(|node| {
            if let NodeData::Text { contents } = &node.data {
                text.extend(
                    contents
                        .chars()
                        .take(MAX_NODE_TEXT - text.len().min(MAX_NODE_TEXT)),
                );
            }
        });
        if text.len() >= MAX_NODE_TEXT {
            break;
        }
    }
    text
}

fn count_words(text: &str) -> u32 {
    let words = text
        .split_whitespace()
        .filter(|word| word.contains(char::is_alphanumeric));
    u32::try_from(words.count()).unwrap_or(u32::MAX)
}

/// Names in order, without repeats and links. `None` when no name is left.
fn author_names<'a>(raw: impl IntoIterator<Item = &'a str>) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for name in raw.into_iter().filter_map(|name| plain(name, MAX_NAME)) {
        if !looks_like_link(&name) && !names.contains(&name) {
            names.push(name);
            if names.len() == MAX_AUTHORS {
                break;
            }
        }
    }
    (!names.is_empty()).then_some(names)
}

fn looks_like_link(name: &str) -> bool {
    name.contains("://")
        || name.starts_with("//")
        || name.starts_with("www.")
        || (name.contains('/') && name.contains('.') && !name.contains(' '))
}

/// A date with its offset. Without one it is read as UTC.
fn date(text: &str) -> Option<Timestamp> {
    let text = text.trim();
    text.parse()
        .or_else(|_| rfc2822::DateTimeParser::new().parse_timestamp(text))
        .or_else(|_| Offset::UTC.to_timestamp(text.parse::<civil::DateTime>()?))
        .ok()
}

fn web_link(base: &Url, link: &str) -> Option<Url> {
    let link = link.trim();
    if link.is_empty() || link.len() > MAX_LINK {
        return None;
    }
    base.join(link)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

fn site(url: &Url) -> (&str, Option<u16>) {
    let host = url.host_str().unwrap_or_default();
    (host.strip_prefix("www.").unwrap_or(host), url.port())
}

/// Whether two links share a host, ignoring `www.`. Subdomains count as other sites, because on
/// shared hosts they belong to other people.
fn same_site(a: &Url, b: &Url) -> bool {
    site(a) == site(b)
}

/// Equal for two links to the same page, ignoring the scheme, `www.`, a last slash and the fragment.
pub(super) fn page_key(url: &Url) -> String {
    let (host, port) = site(url);
    let path = url.path().trim_end_matches('/');
    format!("{host}:{port:?}{path}?{}", url.query().unwrap_or_default())
}

/// The page's `meta` tags, and lookups in its markup.
pub(super) struct Page<'a> {
    doc: &'a Document,
    metas: Vec<(String, String)>,
}

impl<'a> Page<'a> {
    pub(super) fn new(doc: &'a Document) -> Self {
        let metas = doc.select("meta[content]");
        let metas = metas
            .iter()
            .filter_map(|meta| {
                let key = meta.attr("property").or_else(|| meta.attr("name"))?;
                Some((key.trim().to_lowercase(), meta.attr("content")?.to_string()))
            })
            .collect();
        Page { doc, metas }
    }

    /// Every value of one `meta` tag, in page order. `key` is lower case.
    pub(super) fn meta(&self, key: &str) -> impl Iterator<Item = &str> {
        self.metas
            .iter()
            .filter(move |(name, _)| name == key)
            .map(|(_, content)| content.as_str())
    }

    fn meta_value<T>(&self, keys: &[&str], read: impl Fn(&str) -> Option<T>) -> Option<T> {
        keys.iter().find_map(|key| self.meta(key).find_map(&read))
    }

    fn meta_text(&self, keys: &[&str], max: usize) -> Option<String> {
        self.meta_value(keys, |text| plain(text, max))
    }

    /// Links that may be the page's canonical one, best first. They are not checked yet.
    pub(super) fn canonical_links(&self) -> Vec<String> {
        let links = self.doc.select("link[rel~=canonical]");
        links
            .iter()
            .filter_map(|link| link.attr("href").map(|href| href.to_string()))
            .chain(self.meta("og:url").map(String::from))
            .collect()
    }

    fn language(&self) -> Option<String> {
        self.doc
            .select_single("html")
            .attr("lang")
            .and_then(|lang| language_tag(&lang))
            .or_else(|| self.meta_value(&["og:locale"], language_tag))
    }

    /// The value in visible markup, if all matching elements agree. Pages also show the authors
    /// and dates of other articles, and choosing between them would be a guess.
    fn only<T: PartialEq>(&self, place: &str, read: impl Fn(&str) -> Option<T>) -> Option<T> {
        let mut found = None;
        for node in self.doc.select(place).iter() {
            let value = node
                .attr("content")
                .or_else(|| node.attr("datetime"))
                .map_or_else(
                    || read(&node_text(node.nodes().first()?)),
                    |value| read(&value),
                );
            match (&found, value) {
                (_, None) => {}
                (None, value) => found = value,
                (Some(found), Some(value)) if *found == value => {}
                _ => return None,
            }
        }
        found
    }
}

/// The page's JSON-LD, up to a total size. Broken data is skipped.
pub(super) fn json_ld(doc: &Document) -> Vec<Value> {
    let mut left = MAX_JSON_LD;
    let scripts = doc.select("script[type]");
    scripts
        .iter()
        .filter(|script| {
            let kind = script.attr_or("type", "").to_ascii_lowercase();
            kind.trim().starts_with("application/ld+json")
        })
        .filter_map(|script| {
            let text = script.text();
            left = left.checked_sub(text.len())?;
            serde_json::from_str(&text).ok()
        })
        .collect()
}

/// Stands for an article that was not found: every lookup in it is empty.
static NO_ARTICLE: Value = Value::Null;

/// JSON-LD objects that describe the page, and all that can be looked up by ID.
pub(super) struct LinkedData<'a> {
    nodes: Vec<&'a Value>,
    by_id: HashMap<&'a str, &'a Value>,
}

impl<'a> LinkedData<'a> {
    pub(super) fn new(roots: &'a [Value]) -> Self {
        let mut nodes: Vec<&Value> = roots.iter().collect();
        let mut by_id = HashMap::new();
        let mut next = 0;
        while let Some(&node) = nodes.get(next) {
            next += 1;
            match node {
                Value::Array(list) => nodes.extend(list),
                Value::Object(fields) => {
                    nodes.extend(
                        ["@graph", "mainEntity"]
                            .iter()
                            .filter_map(|key| node.get(key)),
                    );
                    // An object with only an ID refers to one described elsewhere.
                    if let Some(Value::String(id)) = fields.get("@id")
                        && fields.len() > 1
                    {
                        by_id.entry(id.as_str()).or_insert(node);
                    }
                }
                _ => {}
            }
        }
        LinkedData { nodes, by_id }
    }

    /// The article, video or episode that the page is about, or an empty value. `about` holds the
    /// page's keys. When none matches, a single article is still used, but never one of several.
    pub(super) fn article(&self, about: &[String], base: Option<&Url>) -> &'a Value {
        let of_kind = |article: bool| {
            let nodes = self.nodes.iter().copied();
            nodes.filter(move |node| kind(node).is_some_and(|kind| (kind == "article") == article))
        };
        let matching = |node: &&Value| {
            ["url", "@id", "mainEntityOfPage"].iter().any(|key| {
                self.strings(node, key, &["@id", "url"]).any(|link| {
                    Url::options()
                        .base_url(base)
                        .parse(link)
                        .is_ok_and(|link| about.contains(&page_key(&link)))
                })
            })
        };
        let single = |article| {
            let mut nodes = of_kind(article);
            nodes.next().filter(|_| nodes.next().is_none())
        };
        of_kind(true)
            .find(matching)
            .or_else(|| of_kind(false).find(matching))
            .or_else(|| single(true))
            .or_else(|| single(false).filter(|_| of_kind(true).next().is_none()))
            .unwrap_or(&NO_ARTICLE)
    }

    /// The strings in one field, which may hold one value or a list. For an object, reads the
    /// first of the `inner` fields it has, following a reference by ID once.
    pub(super) fn strings<'b>(
        &'b self,
        node: &'b Value,
        key: &str,
        inner: &'b [&str],
    ) -> impl Iterator<Item = &'b str> {
        let read = |object: &'b Value| inner.iter().find_map(|key| object.get(key)?.as_str());
        let values = match node.get(key) {
            Some(Value::Array(list)) => list,
            Some(value) => slice::from_ref(value),
            None => &[],
        };
        values.iter().filter_map(move |value| {
            value.as_str().or_else(|| read(value)).or_else(|| {
                let id = value.get("@id")?.as_str()?;
                read(self.by_id.get(id)?)
            })
        })
    }
}

/// The kind of thing a JSON-LD object describes, if it is something to read, watch or hear.
fn kind(node: &Value) -> Option<&'static str> {
    let types = match node.get("@type")? {
        Value::Array(list) => list,
        value => slice::from_ref(value),
    };
    types.iter().filter_map(Value::as_str).find_map(|name| {
        // Types may be written in full, as in `https://schema.org/Article`.
        match name.rsplit('/').next()? {
            "VideoObject" => Some("video"),
            "PodcastEpisode" => Some("podcast"),
            "SocialMediaPosting" | "DiscussionForumPosting" | "Report" => Some("article"),
            name if name.ends_with("Article") || name.ends_with("BlogPosting") => Some("article"),
            _ => None,
        }
    })
}

/// The languages `whatlang` can detect, as its three-letter codes and the usual two-letter ones.
const LANGUAGES: [(&str, &str); 70] = [
    ("epo", "eo"),
    ("eng", "en"),
    ("rus", "ru"),
    ("cmn", "zh"),
    ("spa", "es"),
    ("por", "pt"),
    ("ita", "it"),
    ("ben", "bn"),
    ("fra", "fr"),
    ("deu", "de"),
    ("ukr", "uk"),
    ("kat", "ka"),
    ("ara", "ar"),
    ("hin", "hi"),
    ("jpn", "ja"),
    ("heb", "he"),
    ("yid", "yi"),
    ("pol", "pl"),
    ("amh", "am"),
    ("jav", "jv"),
    ("kor", "ko"),
    ("nob", "nb"),
    ("dan", "da"),
    ("swe", "sv"),
    ("fin", "fi"),
    ("tur", "tr"),
    ("nld", "nl"),
    ("hun", "hu"),
    ("ces", "cs"),
    ("ell", "el"),
    ("bul", "bg"),
    ("bel", "be"),
    ("mar", "mr"),
    ("kan", "kn"),
    ("ron", "ro"),
    ("slv", "sl"),
    ("hrv", "hr"),
    ("srp", "sr"),
    ("mkd", "mk"),
    ("lit", "lt"),
    ("lav", "lv"),
    ("est", "et"),
    ("tam", "ta"),
    ("vie", "vi"),
    ("urd", "ur"),
    ("tha", "th"),
    ("guj", "gu"),
    ("uzb", "uz"),
    ("pan", "pa"),
    ("aze", "az"),
    ("ind", "id"),
    ("tel", "te"),
    ("pes", "fa"),
    ("mal", "ml"),
    ("ori", "or"),
    ("mya", "my"),
    ("nep", "ne"),
    ("sin", "si"),
    ("khm", "km"),
    ("tuk", "tk"),
    ("aka", "ak"),
    ("zul", "zu"),
    ("sna", "sn"),
    ("afr", "af"),
    ("lat", "la"),
    ("slk", "sk"),
    ("cat", "ca"),
    ("tgl", "tl"),
    ("hye", "hy"),
    ("cym", "cy"),
];

/// A declared language such as `pt-BR`, or `None` when it has another form.
fn language_tag(text: &str) -> Option<String> {
    let tag = text.trim().replace('_', "-");
    let primary = tag.split('-').next()?;
    let valid = tag.len() <= 35
        && (2..=3).contains(&primary.len())
        && primary.chars().all(|c| c.is_ascii_alphabetic())
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !matches!(primary, "und" | "mul" | "zxx");
    valid.then_some(tag)
}

fn detect_language(text: &str) -> Option<Sourced<String>> {
    let end = text
        .char_indices()
        .nth(MAX_DETECT)
        .map_or(text.len(), |(end, _)| end);
    let text = &text[..end];
    if text.chars().filter(|c| c.is_alphabetic()).count() < MIN_LETTERS {
        return None;
    }
    let found = whatlang::detect(text).filter(|found| found.is_reliable())?;
    let (_, code) = LANGUAGES
        .iter()
        .find(|(long, _)| *long == found.lang().code())?;
    Some(Sourced {
        value: code.to_string(),
        origin: Origin::Detected,
    })
}

/// Keeps the declared language, unless there is none or the text clearly disagrees.
fn choose_language(
    declared: Option<Sourced<String>>,
    detected: Option<Sourced<String>>,
) -> Option<Sourced<String>> {
    match (declared, detected) {
        (Some(declared), Some(detected)) if disagree(&declared.value, &detected.value) => {
            Some(detected)
        }
        (declared, detected) => declared.or(detected),
    }
}

/// False for a declared language that the detector does not know, because it would then name a
/// similar one, such as Portuguese for Galician.
fn disagree(declared: &str, detected: &str) -> bool {
    let primary = declared.split('-').next().unwrap_or_default();
    let primary = match primary.to_ascii_lowercase().as_str() {
        "no" => "nb".to_string(),
        "iw" => "he".to_string(),
        "fil" => "tl".to_string(),
        primary => primary.to_string(),
    };
    let known = LANGUAGES
        .iter()
        .find(|(long, short)| *long == primary || *short == primary);
    // Croatian and Serbian in Latin script are too close to tell apart.
    let close = |code: &str| matches!(code, "hr" | "sr");
    known.is_some_and(|(_, code)| *code != detected && !(close(code) && close(detected)))
}
