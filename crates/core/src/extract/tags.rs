//! Collects and cleans the publisher's tags.

use dom_smoothie::dom_query::Document;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;
use url::Url;

use super::metadata::{LinkedData, Page, json_ld, node_text, page_key, plain};

const MAX_TAGS: usize = 10;
const MAX_TAG: usize = 40;

/// A tag the site or feed put on its own article. `key` is lower case without accents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublisherTag {
    pub display: String,
    pub key: String,
}

/// Tags from `article:tag`, article keywords in JSON-LD and `rel="tag"` links. The header's
/// `keywords` often describe the whole site, so they are skipped.
pub fn page_tags(doc: &Document) -> Vec<PublisherTag> {
    let page = Page::new(doc);
    let roots = json_ld(doc);
    let data = LinkedData::new(&roots);
    let about: Vec<_> = page
        .canonical_links()
        .iter()
        .filter_map(|link| Url::parse(link).ok())
        .map(|link| page_key(&link))
        .collect();
    let article = data.article(&about, None);
    // One string holds a list separated by commas; in an array each string is one tag.
    let separator = |c| c == ',' && matches!(article.get("keywords"), Some(Value::String(_)));
    let keywords = data
        .strings(article, "keywords", &["name"])
        .flat_map(|text| text.split(separator));

    let links = doc.select("a[rel~=tag]");
    let links = links
        .nodes()
        .iter()
        .filter_map(|link| plain(&node_text(link), 2 * MAX_TAG))
        .map(|text| without_counter(&text).to_string());

    clean_tags(
        page.meta("article:tag")
            .chain(keywords)
            .map(String::from)
            .chain(links),
    )
}

/// The first tags that are short enough, as plain text and without repeats.
pub fn clean_tags(raw: impl IntoIterator<Item = String>) -> Vec<PublisherTag> {
    let mut tags: Vec<PublisherTag> = Vec::new();
    for display in raw.into_iter().filter_map(|tag| plain(&tag, MAX_TAG + 1)) {
        let key = key(&display);
        if display.chars().count() > MAX_TAG || tags.iter().any(|tag| tag.key == key) {
            continue;
        }
        tags.push(PublisherTag { display, key });
        if tags.len() == MAX_TAGS {
            break;
        }
    }
    tags
}

/// Lower case without accents. Marks of other scripts stay, because there they change the word.
fn key(display: &str) -> String {
    display
        .to_lowercase()
        .nfd()
        .filter(|c| !matches!(c, '\u{300}'..='\u{36f}'))
        .nfc()
        .collect()
}

/// Removes the number of articles that some sites show in a tag link, as in `ai 2,369`.
fn without_counter(text: &str) -> &str {
    match text.rsplit_once(' ') {
        Some((tag, number)) if is_counter(number) => tag,
        _ => text,
    }
}

/// A number with separators between thousands, or of at least 3 digits. A recent year is more
/// likely part of the tag, as in `Mundial 2026`.
fn is_counter(number: &str) -> bool {
    let mut groups = number.split([',', '.']);
    let first = groups.next().unwrap_or_default();
    let rest: Vec<_> = groups.collect();
    if !number.ends_with(|c: char| c.is_ascii_digit())
        || !number
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ',' | '.'))
    {
        return false;
    }
    if rest.is_empty() {
        let year = first.len() == 4 && (first.starts_with("19") || first.starts_with("20"));
        first.len() >= 3 && !year
    } else {
        (1..=3).contains(&first.len()) && rest.iter().all(|group| group.len() == 3)
    }
}
