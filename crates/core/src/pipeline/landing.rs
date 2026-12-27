//! Tells whether a page that was redirected within its site is still the article.
//!
//! Many sites move posts, so a page is refused only when it is clearly something else.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use url::{Url, form_urlencoded};

use crate::extract::metadata::{same_page, without_tracking};

/// Shorter words are in most texts, so they do not show that two have the same subject.
const MIN_WORD: usize = 4;

/// Whether this is the first page of a site. `/?p=5` is not.
pub(super) fn is_home(url: &Url) -> bool {
    let url = without_tracking(url);
    url.path() == "/" && url.query().is_none()
}

/// What an entry says about its article.
pub(super) struct Expected<'a> {
    pub link: &'a Url,
    pub title: Option<&'a str>,
    pub feed_title: &'a str,
}

/// What a page says about itself.
pub(super) struct Landing<'a> {
    pub url: &'a Url,
    pub canonical: Option<&'a Url>,
    pub title: Option<&'a str>,
    pub site_name: Option<&'a str>,
}

/// Whether the page is clearly not the article: it calls itself the home page, or neither its
/// title nor its address has anything in common with the entry.
pub(super) fn is_other_page(entry: &Expected, page: &Landing) -> bool {
    if let Some(canonical) = page.canonical {
        if same_page(canonical, entry.link) {
            return false;
        }
        if is_home(canonical) && !is_home(entry.link) {
            return true;
        }
    }
    let (Some(expected), Some(title)) = (entry.title, page.title) else {
        return false;
    };
    if is_unclear(expected) || is_unclear(title) {
        return false;
    }
    // The name of the site is in many titles, also in that of a login page.
    let mut site = words(entry.feed_title);
    site.extend(page.site_name.map(words).unwrap_or_default());
    let subject = |text| &words(text) - &site;
    let (expected, title) = (subject(expected), subject(title));
    if expected.is_empty() || title.is_empty() || !expected.is_disjoint(&title) {
        return false;
    }
    let name = last_segment(entry.link);
    let expected = &expected | &words(&name);
    page.canonical.into_iter().chain([page.url]).all(|address| {
        let found = last_segment(address);
        found != name && words(&found).is_disjoint(&expected)
    })
}

/// The last part of the path without its extension, which is often made from the title.
fn last_segment(url: &Url) -> String {
    let mut segments = url.path_segments().into_iter().flatten();
    let last = segments.rfind(|part| !part.is_empty());
    let last = last.unwrap_or_default();
    let name = last.split('.').next().unwrap_or_default();
    // Decodes `%C3%B1`.
    let decoded = form_urlencoded::parse(name.as_bytes()).next();
    decoded.map_or(String::new(), |(name, _)| name.to_lowercase())
}

/// The words that can show a subject, in lower case and without accents.
fn words(text: &str) -> HashSet<String> {
    let text: String = decomposed(&text.to_lowercase())
        .filter(|c| !is_combining_mark(*c))
        .collect();
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= MIN_WORD)
        .map(String::from)
        .collect()
}

/// Whether a text has letters of Thai or a later script. These may not separate words, and a title
/// in another script than the entry may be a translation, so nothing can be told from them.
fn is_unclear(text: &str) -> bool {
    decomposed(text).any(|c| c.is_alphanumeric() && c >= '\u{e00}')
}

/// Accents become characters of their own, so Latin letters with several stay before Thai.
fn decomposed(text: &str) -> impl Iterator<Item = char> {
    text.nfd()
}
