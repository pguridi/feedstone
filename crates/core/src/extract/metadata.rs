//! Collects and checks article metadata.

use std::borrow::Cow;
use std::collections::HashMap;
use std::slice;

use dom_smoothie::dom_query::{Document, NodeData, NodeRef};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::char::is_combining_mark;
use url::Url;
use whatlang::Lang;

use super::date::read_date;
use super::words::count_words;

/// Longest text kept for each field, in characters.
const MAX_TITLE: usize = 500;
const MAX_DESCRIPTION: usize = 2_000;
const MAX_NAME: usize = 200;
const MAX_KIND: usize = 40;
pub(super) const MAX_LINK: usize = 2_048;
const MAX_AUTHORS: usize = 20;
/// All JSON-LD read from one page, in bytes. Parsed JSON takes many times its size in memory.
const MAX_JSON_LD: usize = 1_000_000;
/// How many values of one JSON-LD field are read, and how many bytes of each. A short reference can
/// repeat a long value many times, so the size of the page does not limit the work.
const MAX_VALUES: usize = 100;
pub(crate) const MAX_VALUE: usize = 10_000;
/// How many elements are compared for one value, and how much of each is searched for its text, so
/// nested elements stay cheap.
const MAX_NODES: usize = 1_000;
/// Language detection needs this many letters, and reads this many bytes.
const MIN_LETTERS: usize = 100;
const MAX_DETECT: usize = 10_000;
/// 1990-01-01. Earlier dates mean that a system had none, such as 0001-01-01 and 1970-01-01.
const EARLIEST: Timestamp = Timestamp::constant(631_152_000, 0);
const DAY: SignedDuration = SignedDuration::from_hours(24);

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

pub(crate) fn value<T>(field: &Option<Sourced<T>>) -> Option<&T> {
    field.as_ref().map(|field| &field.value)
}

/// When something happened to an article.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArticleDate {
    /// Midnight UTC when the source gave only a day.
    pub at: Timestamp,
    /// Whether the source gave both a time and an offset. Otherwise `at` may be hours off.
    pub exact: bool,
}

/// The structured facts about one article. All of it is outside content: plain, limited text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    pub title: Option<Sourced<String>>,
    pub authors: Option<Sourced<Vec<String>>>,
    pub published: Option<Sourced<ArticleDate>>,
    pub updated: Option<Sourced<ArticleDate>>,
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
    let canonical = page.canonical(url);

    let roots = json_ld(doc);
    let data = LinkedData::new(&roots);
    let article = data.article(url, canonical.as_ref());
    let from_json = |key: &str, inner: &[&str], max| {
        data.texts(article, key, inner)
            .find_map(|text| plain(&text, max))
    };
    let dates = |json_key, meta_keys: &[&str]| {
        let json_ld = data.strings(article, json_key, &[]);
        let meta = meta_keys.iter().flat_map(|key| page.meta(key));
        json_ld
            .filter_map(date)
            .map(|date| (date, Origin::JsonLd))
            .chain(meta.filter_map(date).map(|date| (date, Origin::Meta)))
            .map(|(value, origin)| Sourced { value, origin })
            .collect::<Vec<_>>()
    };
    let markup_date = |places: &[&str]| {
        page.first_only(places, date).map(|value| Sourced {
            value,
            origin: Origin::Markup,
        })
    };

    let published = best_date(dates(
        "datePublished",
        &[
            "article:published_time",
            "og:article:published_time",
            "datepublished",
            "date",
            "dc.date",
            "dc.date.issued",
        ],
    ))
    .or_else(|| markup_date(&["[itemprop=datePublished]", "time:not([itemprop])"]));
    let updated = dates(
        "dateModified",
        &["article:modified_time", "og:updated_time", "datemodified"],
    );
    let updated = best_update(updated, &published)
        .or_else(|| best_update(markup_date(&["[itemprop=dateModified]"]), &published));
    let declared = first(
        data.strings(article, "inLanguage", &["alternateName", "name"])
            .find_map(language_tag),
        page.language(),
        || None,
    );

    Metadata {
        title: first(
            ["headline", "name"]
                .iter()
                .find_map(|key| from_json(key, &[], MAX_TITLE)),
            page.meta_text(&["og:title", "twitter:title"], MAX_TITLE),
            || page.first_only(&["h1", "head title"], |text| plain(text, MAX_TITLE)),
        ),
        authors: first(
            author_names(data.texts(article, "author", &["name"])),
            ["author", "article:author", "dc.creator"]
                .iter()
                .find_map(|key| author_names(page.meta(key))),
            || {
                let places = [
                    "[itemprop=author] [itemprop=name]",
                    "[itemprop=author]:not([itemscope])",
                    "[rel~=author]",
                ];
                page.first_only(&places, |text| author_names([text]))
            },
        ),
        updated,
        published,
        description: first(
            from_json("description", &[], MAX_DESCRIPTION),
            page.meta_text(
                &["og:description", "description", "twitter:description"],
                MAX_DESCRIPTION,
            ),
            || None,
        ),
        image: first(
            data.strings(article, "image", &["url", "contentUrl"])
                .find_map(|link| web_link(url, link)),
            page.picture(url),
            || None,
        ),
        language: choose_language(declared, detect_language(text)),
        site_name: first(
            from_json("publisher", &["name"], MAX_NAME),
            page.meta_text(&["og:site_name", "application-name"], MAX_NAME),
            || None,
        ),
        section: first(
            from_json("articleSection", &["name"], MAX_NAME),
            page.meta_text(&["article:section"], MAX_NAME),
            || None,
        ),
        kind: first(
            kind(article).map(String::from),
            // Such as `article` or `video.other`.
            page.meta_value(&["og:type"], |kind| {
                let kind = plain(kind.split('.').next()?, MAX_KIND)?.to_lowercase();
                // The default of many sites. It says nothing about the article.
                (kind != "website").then_some(kind)
            }),
            || None,
        ),
        canonical: first(None, canonical, || None),
        word_count: count_words(text),
    }
}

/// What a feed says about one item, before any check.
#[derive(Default)]
pub(crate) struct FeedValues<'a> {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub published: Option<ArticleDate>,
    pub updated: Option<ArticleDate>,
    pub description: Option<&'a str>,
    pub image: Option<&'a str>,
    pub language: Option<&'a str>,
    pub site_name: Option<&'a str>,
}

/// Applies the checks for pages to what a feed says. `url` is the feed's address, and `text` the
/// item's plain text.
pub(crate) fn feed_metadata(values: FeedValues, url: &Url, text: &str) -> Metadata {
    fn sourced<T>(value: Option<T>) -> Option<Sourced<T>> {
        let origin = Origin::Feed;
        value.map(|value| Sourced { value, origin })
    }
    let date = |date: Option<ArticleDate>| sourced(date.filter(|date| date.at >= EARLIEST));
    let short = |text: Option<&str>, max| sourced(text.and_then(|text| plain(text, max)));

    let published = date(values.published);
    Metadata {
        title: short(values.title.as_deref(), MAX_TITLE),
        authors: sourced(author_names(values.authors)),
        updated: best_update(date(values.updated), &published),
        published,
        description: short(values.description, MAX_DESCRIPTION),
        image: sourced(values.image.and_then(|link| feed_link(url, link))),
        language: choose_language(
            sourced(values.language.and_then(language_tag)),
            detect_language(text),
        ),
        site_name: short(values.site_name, MAX_NAME),
        word_count: count_words(text),
        ..Metadata::default()
    }
}

/// Combines what a page and its feed say about one article.
pub fn merge(page: Metadata, feed: Metadata) -> Metadata {
    let published = best_date(page.published.into_iter().chain(feed.published));
    let language = match page.language {
        Some(page) if page.origin == Origin::Detected => choose_language(feed.language, Some(page)),
        page => better(page, feed.language),
    };
    Metadata {
        title: better(page.title, feed.title),
        authors: better(page.authors, feed.authors),
        updated: best_update(page.updated.into_iter().chain(feed.updated), &published),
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

/// The date to order by: when it was published or, when only that is known, last changed. A missing
/// or future date must not keep an article at the top.
pub fn sort_date(m: &Metadata, first_seen: Timestamp) -> Timestamp {
    date_of(m).map_or(first_seen, |date| date.min(first_seen))
}

/// When an article was published or, when only that is known, last changed.
pub(crate) fn date_of(m: &Metadata) -> Option<Timestamp> {
    let date = m.published.as_ref().or(m.updated.as_ref());
    date.map(|date| date.value.at)
}

/// The best value a page gives. Markup is searched only when nothing better was found.
fn first<T>(
    json_ld: Option<T>,
    meta: Option<T>,
    markup: impl FnOnce() -> Option<T>,
) -> Option<Sourced<T>> {
    let found = |value: Option<T>, origin| value.map(|value| Sourced { value, origin });
    found(json_ld, Origin::JsonLd)
        .or_else(|| found(meta, Origin::Meta))
        .or_else(|| found(markup(), Origin::Markup))
}

/// The value from the more trusted place. The page wins a tie.
fn better<T>(page: Option<Sourced<T>>, feed: Option<Sourced<T>>) -> Option<Sourced<T>> {
    page.into_iter()
        .chain(feed)
        .min_by_key(|found| found.origin)
}

/// The date from the most trusted place, or an exact one that can mean the same moment. Exact dates
/// in markup may belong to a comment or another article, so they never replace the page's own data.
fn best_date(
    dates: impl IntoIterator<Item = Sourced<ArticleDate>>,
) -> Option<Sourced<ArticleDate>> {
    let mut dates: Vec<_> = dates.into_iter().collect();
    dates.sort_by_key(|date| date.origin);
    let trusted = dates.first()?;
    let least_trusted = match trusted.origin {
        Origin::JsonLd | Origin::Meta => Origin::Feed,
        _ => Origin::Markup,
    };
    let exact = dates.iter().find(|date| {
        let apart = date.value.at.duration_since(trusted.value.at).abs();
        date.value.exact && date.origin <= least_trusted && apart < DAY
    });
    Some(exact.unwrap_or(trusted).clone())
}

/// The best of the dates that are not before publication.
fn best_update(
    dates: impl IntoIterator<Item = Sourced<ArticleDate>>,
    published: &Option<Sourced<ArticleDate>>,
) -> Option<Sourced<ArticleDate>> {
    best_date(dates.into_iter().filter(|updated| {
        published.as_ref().is_none_or(|published| {
            let early = published.value.at.duration_since(updated.value.at);
            if published.value.exact == updated.value.exact {
                early <= SignedDuration::ZERO
            } else {
                // A day alone is stored as its first moment, maybe before an exact time that day.
                early < DAY
            }
        })
    }))
}

/// Outside text as one line of at most `max` characters, or `None` when nothing visible is left.
/// Drops control characters and those that hide or reorder text.
pub(crate) fn plain(text: &str, max: usize) -> Option<String> {
    let mut line = String::new();
    let mut length = 0;
    let mut space = false;
    for c in start_of(text, MAX_VALUE).chars() {
        if c.is_whitespace() {
            space = length > 0;
            continue;
        }
        if c.is_control() || is_hidden(c) || (length == 0 && is_joiner(c)) {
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
    line.truncate(line.trim_end_matches(|c| c == ' ' || is_joiner(c)).len());
    line.contains(is_visible).then_some(line)
}

/// Whether a character shows something by itself. Marks need a letter to sit on. U+2800 is a blank
/// braille cell.
pub(crate) fn is_visible(c: char) -> bool {
    !(c.is_whitespace() || is_joiner(c) || is_combining_mark(c) || c == '\u{2800}')
}

/// Joins or separates letters. Persian and some emoji need these inside a word.
pub(crate) fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// Characters that show nothing, or change the direction of the text around them. Some can carry a
/// message that only a machine reads.
pub(crate) fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180e}'
            | '\u{200b}'
            | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

/// Replaces HTML entities once, because many sites escape text before putting it in JSON-LD. The
/// result is plain text: without `<` the parser cannot find a tag in it.
pub(crate) fn decode(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return text.into();
    }
    let decoded = Document::fragment(text.replace('<', "&lt;")).text();
    decoded.to_string().into()
}

/// The start of an element's text, with a space between lines and without code. Reads a limited
/// part of it.
pub(super) fn node_text(node: &NodeRef) -> String {
    let mut text = String::new();
    for part in node.descendants_it().take(MAX_NODES) {
        if is_line(&part) || part.prev_sibling().is_some_and(|before| is_line(&before)) {
            text.push(' ');
        }
        let is_code = |node: NodeRef| node.has_name("script") || node.has_name("style");
        part.query(|data| {
            if let NodeData::Text { contents } = &data.data
                && !part.parent().is_some_and(is_code)
            {
                text.push_str(start_of(contents, MAX_VALUE.saturating_sub(text.len())));
            }
        });
        if text.len() >= MAX_VALUE {
            break;
        }
    }
    text
}

/// Whether browsers show an element on lines of its own, or it ends a line.
fn is_line(node: &NodeRef) -> bool {
    const LINES: [&str; 18] = [
        "br", "div", "p", "li", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "section",
        "header", "footer", "tr", "td", "hr",
    ];
    node.node_name().is_some_and(|name| LINES.contains(&&*name))
}

/// At most `max` bytes from the start of a text.
pub(crate) fn start_of(text: &str, max: usize) -> &str {
    &text[..text.floor_char_boundary(max)]
}

/// Names in order, without repeats and links. `None` when no name is left.
fn author_names(raw: impl IntoIterator<Item = impl AsRef<str>>) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for name in raw
        .into_iter()
        .filter_map(|name| plain(name.as_ref(), MAX_NAME))
    {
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
    let lower = name.to_lowercase();
    lower.contains("://")
        || lower.starts_with("www.")
        || lower.starts_with("mailto:")
        || (!name.contains(' ') && name.contains('.') && (name.contains('/') || is_domain(name)))
}

/// Tells `elpais.com` from names such as `J.K.Rowling` and `will.i.am`.
fn is_domain(name: &str) -> bool {
    let Some((_, ending)) = name.rsplit_once('.') else {
        return false;
    };
    let common = ["com", "net", "org"].contains(&ending.to_lowercase().as_str());
    let labels = |label: &str| {
        label.len() > 1 && !label.contains(|c: char| !c.is_alphanumeric() && c != '-')
    };
    common || (name.split('.').all(labels) && ending.chars().all(char::is_lowercase))
}

/// A date from `EARLIEST` on.
fn date(text: &str) -> Option<ArticleDate> {
    read_date(text).filter(|date| date.at >= EARLIEST)
}

/// A link made absolute, if it is http or https and not too long.
pub(crate) fn web_link(base: &Url, link: &str) -> Option<Url> {
    let link = link.trim();
    if link.is_empty() || link.len() > MAX_LINK {
        return None;
    }
    base.join(link)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

/// A link that a feed gives. Never with a login: the user's is only for the feed.
pub(crate) fn feed_link(base: &Url, link: &str) -> Option<Url> {
    web_link(base, link).map(without_login)
}

pub(crate) fn without_login(mut url: Url) -> Url {
    // These fail only for links without a host, which have no login.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url
}

/// The host of a link. A dot at its end changes nothing.
pub(crate) fn host_of(url: &Url) -> &str {
    let host = url.host_str().unwrap_or_default();
    host.strip_suffix('.').unwrap_or(host)
}

fn site(url: &Url) -> (&str, Option<u16>) {
    let host = host_of(url);
    (host.strip_prefix("www.").unwrap_or(host), url.port())
}

/// Whether two links share a host, ignoring `www.`. Subdomains count as other sites, because on
/// shared hosts they belong to other people.
pub(crate) fn same_site(a: &Url, b: &Url) -> bool {
    site(a) == site(b)
}

/// Hosts where the path says whose pages they are, and where anybody can put a feed or a file. Each
/// with what may stand before the name of the owner.
const SHARED_HOSTS: &[(&str, &[&str])] = &[
    ("bitbucket.org", &[]),
    ("codeberg.org", &[]),
    ("framagit.org", &[]),
    ("gitea.com", &[]),
    ("gitlab.com", &[]),
    ("gitlab.freedesktop.org", &[]),
    ("gitlab.gnome.org", &[]),
    ("huggingface.co", &["datasets", "spaces"]),
    ("invent.kde.org", &[]),
    ("medium.com", &["feed"]),
    ("notabug.org", &[]),
    ("s3.amazonaws.com", &[]),
    ("salsa.debian.org", &[]),
    ("storage.googleapis.com", &[]),
];

/// Whether many people share a host, each with a part of its path.
pub(crate) fn is_shared_host(url: &Url) -> bool {
    let (host, _) = site(url);
    SHARED_HOSTS.iter().any(|(shared, _)| *shared == host)
}

/// The start of a path that says whose pages are there: `/` when the host is not shared. `None` when
/// somebody shares it, but nobody knows who.
fn owner(host: &str, path: &str) -> Option<String> {
    let mut parts = path.split('/').filter(|part| !part.is_empty()).peekable();
    let first = parts.peek().copied().unwrap_or_default();
    let home = first.strip_prefix('~').or_else(|| {
        let (sign, name) = first.split_at_checked(3)?;
        sign.eq_ignore_ascii_case("%7e").then_some(name)
    });
    if let Some(name) = home {
        return Some(format!("/~{name}"));
    }
    let Some((_, before)) = SHARED_HOSTS.iter().find(|(shared, _)| *shared == host) else {
        return Some("/".into());
    };
    parts.next_if(|part| before.contains(part));
    // GitLab has under `-` what belongs to nobody there.
    let name = parts.next().filter(|name| *name != "-")?;
    Some(format!("/{name}"))
}

/// Whether what is at two paths of a host is by the same people.
fn is_same_owner(host: &str, a: &str, b: &str) -> bool {
    let owner_of_a = owner(host, a);
    owner_of_a.is_some() && owner_of_a == owner(host, b)
}

/// Whether two links are on the same site, and there in the pages of the same people.
pub(crate) fn same_owner(a: &Url, b: &Url) -> bool {
    same_site(a, b) && is_same_owner(site(a).0, a.path(), b.path())
}

/// Equal for two links that have the same owner: see `same_owner`. `None` when nobody knows whose it is.
pub(crate) fn owner_key(url: &Url) -> Option<String> {
    let owner = owner(site(url).0, url.path())?;
    Some(format!("{}{owner}", site_key(url)))
}

/// The site that a link is on, without its login or the rest of its address: they may be secret.
/// On a host that many people share, with the part of the path that names its owner.
pub(crate) fn site_of(url: &Url) -> Option<Url> {
    let owner = owner(site(url).0, url.path());
    feed_link(url, owner.as_deref().unwrap_or("/"))
}

/// Whether it is known whose pages are at a link: not on a host that many people share when the path does
/// not say it, as for the snippets of GitLab.
pub(crate) fn has_owner(url: &Url) -> bool {
    owner(site(url).0, url.path()).is_some()
}

/// Whether a link leads to a part of a page, such as one comment, or to a page that only a script
/// shows, as `#!/page`. Some feeds only tell there where a reader came from.
pub(crate) fn has_own_fragment(url: &Url) -> bool {
    const SOURCES: &[&str] = &["atom-", "utm_", "xtor="];
    let fragment = url.fragment().unwrap_or_default();
    !fragment.is_empty()
        && fragment != "rss"
        && !SOURCES.iter().any(|start| fragment.starts_with(start))
}

/// A link without its fragment and the parameters that only tell a site where a reader came from.
/// Everything else stays as written, such as `?id=5`.
pub(crate) fn without_tracking(url: &Url) -> Url {
    const TRACKING: &[&str] = &[
        "fbclid", "gclid", "gbraid", "wbraid", "dclid", "msclkid", "yclid", "twclid", "ttclid",
        "igshid", "mc_cid", "mc_eid", "mkt_tok", "_hsenc", "_hsmi",
    ];
    let is_tracking = |parameter: &str| {
        let name = parameter.split('=').next().unwrap_or_default();
        let start = name.get(..4).unwrap_or_default();
        start.eq_ignore_ascii_case("utm_")
            || TRACKING
                .iter()
                .any(|known| name.eq_ignore_ascii_case(known))
    };
    let query = url.query().unwrap_or_default();
    let kept = query
        .split('&')
        .filter(|parameter| !is_tracking(parameter))
        .collect::<Vec<_>>()
        .join("&");
    let mut url = url.clone();
    url.set_query((!kept.is_empty()).then_some(&kept));
    url.set_fragment(None);
    url
}

/// Whether this is the first page of a site, or of one of its languages. `/?p=5` is not.
pub(crate) fn is_home(url: &Url) -> bool {
    let url = without_tracking(url);
    let segments = url.path_segments().into_iter().flatten();
    let mut segments = segments.filter(|part| !part.is_empty()).peekable();
    segments.next_if(|part| is_language(part));
    segments.next_if(|part| stem(part).eq_ignore_ascii_case("index"));
    segments.next().is_none() && url.query().is_none()
}

/// Such as `es` or `pt-br`.
fn is_language(segment: &str) -> bool {
    let is_code = |part: &str| part.len() == 2 && part.bytes().all(|c| c.is_ascii_alphabetic());
    segment.len() <= 5 && segment.split(['-', '_']).all(is_code)
}

/// A file name without its extension.
pub(crate) fn stem(segment: &str) -> &str {
    segment.split('.').next().unwrap_or_default()
}

/// Whether two links lead to the same page. See `page_key`.
pub(crate) fn same_page(a: &Url, b: &Url) -> bool {
    page_key(a) == page_key(b)
}

/// Equal for two links to the same page, ignoring the scheme, `www.`, a last slash, the fragment
/// and tracking parameters.
pub(crate) fn page_key(url: &Url) -> String {
    let url = without_tracking(url);
    let path = url.path().trim_end_matches('/');
    // Medium's way to tell that a reader came from its feed, also on domains of its publications.
    let query = url.query().unwrap_or_default().split('&');
    let query: Vec<_> = query
        .filter(|parameter| !parameter.starts_with("source=rss-"))
        .collect();
    format!("{}{path}?{}", site_key(&url), query.join("&"))
}

/// How the `page_key` of each page of this site begins. Equal for two links of the same site: see `same_site`.
pub(crate) fn site_key(url: &Url) -> String {
    let (host, port) = site(url);
    format!("{host}:{port:?}")
}

/// The `page_key` by which articles of different feeds are one story. `None` for the first page of a
/// site, to which many stories lead, and for a part of a page, which is not the story.
pub(crate) fn story_key(url: &Url) -> Option<String> {
    (!is_home(url) && !has_own_fragment(url)).then(|| page_key(url))
}

/// Whether the page with this `page_key` is by the people of the site at `url`: see `same_owner`.
pub(crate) fn is_on_site(page_key: &str, url: &Url) -> bool {
    let Some(rest) = page_key.strip_prefix(&site_key(url)) else {
        return false;
    };
    let path = rest.split('?').next().unwrap_or_default();
    rest.starts_with(['/', '?']) && is_same_owner(site(url).0, path, url.path())
}

/// The picture that a page names for links to it, which is also the one of its metadata unless its
/// JSON-LD names another.
pub(crate) fn named_picture(doc: &Document, url: &Url) -> Option<Url> {
    Page::new(doc).picture(url)
}

/// What a page says about itself, without anything from a feed. Without a name of its site, that is
/// the host of its address.
pub(crate) fn page_alone(mut page: Metadata, address: Option<&Url>) -> Metadata {
    if page.site_name.is_none() {
        page.site_name = address.map(|address| Sourced {
            value: site(address).0.to_owned(),
            origin: Origin::Markup,
        });
    }
    page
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

    fn picture(&self, url: &Url) -> Option<Url> {
        let keys = ["og:image", "og:image:url", "twitter:image"];
        self.meta_value(&keys, |link| web_link(url, link))
    }

    /// The first canonical link on the same site as the page, without user name and password.
    pub(super) fn canonical(&self, url: &Url) -> Option<Url> {
        let links = self.doc.select("link[rel~=canonical]");
        links
            .iter()
            .filter_map(|link| web_link(url, &link.attr("href")?))
            .chain(self.meta("og:url").filter_map(|link| web_link(url, link)))
            .find(|link| same_site(link, url))
            .map(without_login)
    }

    fn language(&self) -> Option<String> {
        self.doc
            .select_single("html")
            .attr("lang")
            .and_then(|lang| language_tag(&lang))
            .or_else(|| self.meta_value(&["og:locale"], language_tag))
    }

    /// The value from the first of these places that has a clear one.
    fn first_only<T: PartialEq>(
        &self,
        places: &[&str],
        read: impl Fn(&str) -> Option<T>,
    ) -> Option<T> {
        places.iter().find_map(|place| self.only(place, &read))
    }

    /// The value in visible markup, if all matching elements agree. Pages also show the authors
    /// and dates of other articles, and choosing between them would be a guess.
    fn only<T: PartialEq>(&self, place: &str, read: impl Fn(&str) -> Option<T>) -> Option<T> {
        // To match `a b`, everything above each `b` is searched for an `a`, so count those first.
        let last = place.rsplit(' ').next()?;
        if self.doc.select(last).length() > MAX_NODES {
            return None;
        }
        let mut found = None;
        for node in self.doc.select(place).nodes() {
            let value = match node.attr("content").or_else(|| node.attr("datetime")) {
                Some(value) => read(&value),
                None => read(&node_text(node)),
            };
            let Some(value) = value else { continue };
            if found.as_ref().is_some_and(|found| *found != value) {
                return None;
            }
            found = Some(value);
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

    /// The article, video or episode that the page is about, or an empty value. It must name the
    /// page by its address or its checked canonical link. A single one may also name no page at all.
    pub(super) fn article(&self, url: &Url, canonical: Option<&Url>) -> &'a Value {
        let about: Vec<_> = canonical.into_iter().chain([url]).map(page_key).collect();
        let pages = |node: &'a Value| {
            ["url", "@id", "mainEntityOfPage"]
                .into_iter()
                .flat_map(move |key| self.strings(node, key, &["@id", "url"]))
                // `_:` starts a label for an object without an address.
                .filter(|link| !link.starts_with("_:"))
                .filter_map(|link| web_link(url, link))
        };
        let known = self
            .nodes
            .iter()
            .copied()
            .filter(|node| kind(node).is_some());
        let (articles, media): (Vec<&'a Value>, Vec<&'a Value>) =
            known.partition(|node| kind(node) == Some("article"));
        let about_this = articles
            .iter()
            .chain(&media)
            .copied()
            .find(|node| pages(node).any(|link| about.contains(&page_key(&link))));
        let only = match (articles.as_slice(), media.as_slice()) {
            ([only], _) | ([], [only]) => Some(*only),
            _ => None,
        };
        let unnamed = only.filter(|only| pages(only).next().is_none());
        about_this.or(unnamed).unwrap_or(&NO_ARTICLE)
    }

    /// Like `strings`, for text that people read: HTML entities are decoded. In
    /// links, `&copy=` is a parameter and not a copyright sign.
    pub(super) fn texts<'b>(
        &'b self,
        node: &'b Value,
        key: &str,
        inner: &'b [&str],
    ) -> impl Iterator<Item = Cow<'b, str>> {
        self.strings(node, key, inner).map(decode)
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
        values(node, key).iter().filter_map(move |value| {
            let text = value.as_str().or_else(|| read(value)).or_else(|| {
                let id = value.get("@id")?.as_str()?;
                read(self.by_id.get(id)?)
            })?;
            Some(start_of(text, MAX_VALUE))
        })
    }
}

/// The start of one field as a list, because JSON-LD allows one value where it allows several.
pub(super) fn values<'a>(node: &'a Value, key: &str) -> &'a [Value] {
    match node.get(key) {
        Some(Value::Array(list)) => &list[..list.len().min(MAX_VALUES)],
        Some(value) => slice::from_ref(value),
        None => &[],
    }
}

/// The kind of thing a JSON-LD object describes, if it is something to read, watch or hear.
fn kind(node: &Value) -> Option<&'static str> {
    let mut types = values(node, "@type").iter().filter_map(Value::as_str);
    types.find_map(|name| {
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

/// The usual two-letter code. `whatlang` only gives three-letter ones.
fn short_code(lang: Lang) -> &'static str {
    match lang {
        Lang::Epo => "eo",
        Lang::Eng => "en",
        Lang::Rus => "ru",
        Lang::Cmn => "zh",
        Lang::Spa => "es",
        Lang::Por => "pt",
        Lang::Ita => "it",
        Lang::Ben => "bn",
        Lang::Fra => "fr",
        Lang::Deu => "de",
        Lang::Ukr => "uk",
        Lang::Kat => "ka",
        Lang::Ara => "ar",
        Lang::Hin => "hi",
        Lang::Jpn => "ja",
        Lang::Heb => "he",
        Lang::Yid => "yi",
        Lang::Pol => "pl",
        Lang::Amh => "am",
        Lang::Jav => "jv",
        Lang::Kor => "ko",
        Lang::Nob => "nb",
        Lang::Dan => "da",
        Lang::Swe => "sv",
        Lang::Fin => "fi",
        Lang::Tur => "tr",
        Lang::Nld => "nl",
        Lang::Hun => "hu",
        Lang::Ces => "cs",
        Lang::Ell => "el",
        Lang::Bul => "bg",
        Lang::Bel => "be",
        Lang::Mar => "mr",
        Lang::Kan => "kn",
        Lang::Ron => "ro",
        Lang::Slv => "sl",
        Lang::Hrv => "hr",
        Lang::Srp => "sr",
        Lang::Mkd => "mk",
        Lang::Lit => "lt",
        Lang::Lav => "lv",
        Lang::Est => "et",
        Lang::Tam => "ta",
        Lang::Vie => "vi",
        Lang::Urd => "ur",
        Lang::Tha => "th",
        Lang::Guj => "gu",
        Lang::Uzb => "uz",
        Lang::Pan => "pa",
        Lang::Aze => "az",
        Lang::Ind => "id",
        Lang::Tel => "te",
        Lang::Pes => "fa",
        Lang::Mal => "ml",
        Lang::Ori => "or",
        Lang::Mya => "my",
        Lang::Nep => "ne",
        Lang::Sin => "si",
        Lang::Khm => "km",
        Lang::Tuk => "tk",
        Lang::Aka => "ak",
        Lang::Zul => "zu",
        Lang::Sna => "sn",
        Lang::Afr => "af",
        Lang::Lat => "la",
        Lang::Slk => "sk",
        Lang::Cat => "ca",
        Lang::Tgl => "tl",
        Lang::Hye => "hy",
        Lang::Cym => "cy",
    }
}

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
    let text = start_of(text, MAX_DETECT);
    if text.chars().filter(|c| c.is_alphabetic()).count() < MIN_LETTERS {
        return None;
    }
    let found = whatlang::detect(text).filter(|found| found.is_reliable())?;
    Some(Sourced {
        value: short_code(found.lang()).to_string(),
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
    let primary = primary.to_ascii_lowercase();
    let primary = match primary.as_str() {
        "no" => "nb",
        "iw" => "he",
        "fil" => "tl",
        primary => primary,
    };
    let known = Lang::all()
        .iter()
        .find(|lang| lang.code() == primary || short_code(**lang) == primary);
    // Croatian and Serbian in Latin script are too close to tell apart.
    let close = |code: &str| matches!(code, "hr" | "sr");
    known
        .map(|lang| short_code(*lang))
        .is_some_and(|code| code != detected && !(close(code) && close(detected)))
}

#[cfg(test)]
mod tests {
    use url::Url;

    use super::{owner_key, same_owner, same_site, site_of};

    /// It is shown to the user, also for a feed whose address holds a secret.
    #[test]
    fn a_site_has_nothing_of_the_login_the_query_or_the_rest_of_the_path() {
        for (address, expected) in [
            ("https://medium.com/feed/@ana", "https://medium.com/@ana"),
            ("https://gitlab.com/ana", "https://gitlab.com/ana"),
            ("https://www.gitlab.com./ana", "https://www.gitlab.com./ana"),
            (
                "https://huggingface.co/datasets/ana",
                "https://huggingface.co/ana",
            ),
            ("https://uni.example/~ana", "https://uni.example/~ana"),
            ("https://uni.example/%7Eana", "https://uni.example/~ana"),
            // Many people share this one, but the path does not say who.
            ("https://gitlab.com/-", "https://gitlab.com/"),
            // On any other host no part of the path is a name.
            ("https://blog.example", "https://blog.example/"),
            ("https://blog.example/secret", "https://blog.example/"),
        ] {
            let login = address.replace("https://", "https://secret:secret@");
            for with_secret in [
                address.to_owned(),
                format!("{address}?token=secret"),
                format!("{address}?secret"),
                format!("{address}#secret"),
                format!("{address}/secret/feed"),
                format!("{address}//secret"),
                login.clone(),
                login.replace("secret:", ":"),
                format!("{login}/secret?token=secret#secret"),
            ] {
                let site = site_of(&with_secret.parse().unwrap()).unwrap();
                assert_eq!(site.as_str(), expected, "{with_secret}");
            }
        }
    }

    #[test]
    fn a_dot_at_the_end_of_a_host_changes_nothing() {
        let [plain, dot, other] = [
            "https://a.example/1",
            "https://www.a.example./2",
            "https://b.example./",
        ]
        .map(|url| url.parse().unwrap());
        assert!(same_site(&plain, &dot));
        assert!(!same_site(&dot, &other));
    }

    #[test]
    fn an_owner_has_one_key_for_all_links() {
        let links = [
            "https://a.example/",
            "http://www.a.example/blog/?p=1#top",
            "https://me:secret@a.example/feed",
            "https://a.example:8443/",
            "https://a.example/~ana/feed",
            "https://a.example/~ben/",
            "https://b.a.example/",
            "https://medium.com/@ana",
            "https://medium.com/feed/@ana",
            "https://medium.com/@ben/post",
            "https://medium.com/",
        ];
        let links = links.map(|link| Url::parse(link).unwrap());
        for a in &links {
            for b in &links {
                let is_same = owner_key(a).is_some() && owner_key(a) == owner_key(b);
                assert_eq!(is_same, same_owner(a, b), "{a} {b}");
            }
        }
    }
}
