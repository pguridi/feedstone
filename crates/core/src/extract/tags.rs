//! Collects and cleans the publisher's tags.

use std::collections::HashSet;

use dom_smoothie::dom_query::Document;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use url::Url;

use super::metadata::{
    LinkedData, Page, decode, is_joiner, json_ld, node_text, page_key, plain, values, web_link,
};

const MAX_TAGS: usize = 10;
const MAX_TAG: usize = 40;
/// How many tag links are read to tell whether their numbers are counters.
const MAX_LINKS: usize = 1_000;
/// Stands for the address of a page that does not give it. `.invalid` is never a real site.
const UNKNOWN_PAGE: &str = "https://page.invalid/";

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
    let unknown = Url::parse(UNKNOWN_PAGE).expect("a valid link");
    let canonical: Vec<_> = page
        .canonical_links()
        .iter()
        .filter_map(|link| web_link(&unknown, link))
        .collect();
    let address = canonical.first().unwrap_or(&unknown);
    let about: HashSet<_> = canonical.iter().chain([address]).map(page_key).collect();
    let article = data.article(&about, address);
    // One value may hold a list separated by commas. Of several values, each is one tag.
    let is_list = values(article, "keywords").len() == 1;
    let keywords = data
        .strings(article, "keywords", &["name"])
        .map(decode)
        .flat_map(|text| match is_list {
            true => text.split(',').map(String::from).collect(),
            false => vec![text.into_owned()],
        });

    let links: Vec<_> = doc
        .select("a[rel~=tag]")
        .nodes()
        .iter()
        .take(MAX_LINKS)
        .filter_map(|link| plain(&node_text(link), 2 * MAX_TAG))
        .collect();

    clean_tags(
        page.meta("article:tag")
            .flat_map(|list| list.split(','))
            .map(String::from)
            .chain(keywords)
            .chain(without_counters(links)),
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
        .filter(|c| !matches!(c, '\u{300}'..='\u{36f}') && !is_joiner(*c))
        .nfc()
        .collect()
}

/// Removes the numbers of articles that some sites show in tag links, as in `ai 2,369`. A plain
/// number may belong to the tag, as in `Boeing 737`, so it goes only when all links end in one.
fn without_counters(links: Vec<String>) -> Vec<String> {
    let distinct: HashSet<_> = links.iter().collect();
    let endings: Option<Vec<_>> = distinct
        .iter()
        .map(|link| split_number(link).map(|(_, number)| number))
        .collect();
    // Years alone are tags such as `Mundial 2026`.
    let all_counters =
        distinct.len() >= 2 && endings.is_some_and(|numbers| !numbers.iter().all(Number::is_year));
    links
        .iter()
        .map(|link| match split_number(link) {
            Some((tag, number)) if all_counters || number.is_clear_counter() => tag,
            _ => link,
        })
        .map(String::from)
        .collect()
}

/// A number at the end of a tag link.
struct Number<'a> {
    text: &'a str,
    in_parentheses: bool,
}

impl Number<'_> {
    fn is_clear_counter(&self) -> bool {
        self.in_parentheses || self.text.contains([',', '.'])
    }

    fn is_year(&self) -> bool {
        self.text.len() == 4 && (self.text.starts_with("19") || self.text.starts_with("20"))
    }
}

/// Splits `ai 2,369` or `ai (12)` into the tag and its number. Points and commas may only separate
/// thousands, so `web 2.0` has none.
fn split_number(link: &str) -> Option<(&str, Number<'_>)> {
    let in_parentheses = link.ends_with(')');
    let (tag, text) = match link.strip_suffix(')') {
        Some(link) => link.rsplit_once('(')?,
        None => link.rsplit_once(' ')?,
    };
    let groups: Vec<_> = text.split([',', '.']).collect();
    let digits = groups
        .iter()
        .all(|group| !group.is_empty() && group.bytes().all(|c| c.is_ascii_digit()));
    let thousands = groups.len() == 1
        || (groups[0].len() <= 3 && groups[1..].iter().all(|group| group.len() == 3));
    let tag = tag.trim_end();
    (digits && thousands && !tag.is_empty()).then_some((
        tag,
        Number {
            text,
            in_parentheses,
        },
    ))
}
