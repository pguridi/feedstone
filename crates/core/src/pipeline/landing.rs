//! Tells whether the page that a link led to is still the article.
//!
//! Many sites move posts, so a page is refused only when it is clearly something else.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use url::{Url, form_urlencoded};

use super::PipelineError;
use crate::extract::metadata::{Metadata, same_page, same_site, value, without_tracking};

/// Shorter words are in most texts, so they do not show that two have the same subject.
const MIN_WORD: usize = 4;

/// Whether this is the first page of a site. `/?p=5` is not.
fn is_home(url: &Url) -> bool {
    let url = without_tracking(url);
    url.path() == "/" && url.query().is_none()
}

/// Refuses an address that cannot be the article's. Otherwise tells whether the link was redirected
/// within its site, so that the page itself has to be checked too. `is_own` tells the feed's site.
pub(super) fn check_address(
    link: &Url,
    url: &Url,
    is_own: impl Fn(&Url) -> bool,
) -> Result<bool, PipelineError> {
    // A site that sends its own readers elsewhere has lost the page. A link to a third site may
    // pass through a shortener or a feed service, so there the last address is the right one.
    if is_own(link) && !is_own(url) {
        return Err(PipelineError::OtherSite);
    }
    let redirected = (is_own(link) || same_site(link, url)) && !same_page(link, url);
    if redirected && is_home(url) && !is_home(link) {
        return Err(PipelineError::HomePage);
    }
    Ok(redirected)
}

/// Whether the page is clearly not the article: it calls itself the home page, or neither its
/// title nor its address has anything in common with the entry.
pub(super) fn is_other_page(
    link: &Url,
    entry: &Metadata,
    feed_title: &str,
    url: &Url,
    page: &Metadata,
) -> bool {
    let canonical = value(&page.canonical);
    if let Some(canonical) = canonical {
        if same_page(canonical, link) {
            return false;
        }
        if is_home(canonical) && !is_home(link) {
            return true;
        }
    }
    let (Some(expected), Some(title)) = (value(&entry.title), value(&page.title)) else {
        return false;
    };
    if is_unclear(expected) || is_unclear(title) {
        return false;
    }
    // The name of the site is in many titles, also in that of a login page.
    let mut site = words(feed_title);
    site.extend(
        value(&page.site_name)
            .map(|name| words(name))
            .unwrap_or_default(),
    );
    let subject = |text| &words(text) - &site;
    let (expected, title) = (subject(expected), subject(title));
    if expected.is_empty() || title.is_empty() || !expected.is_disjoint(&title) {
        return false;
    }
    let name = last_segment(link);
    let expected = &expected | &words(&name);
    canonical.into_iter().chain([url]).all(|address| {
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
    let text: String = text
        .to_lowercase()
        .nfd()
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
    // Decomposed, so that Latin letters with several accents stay before Thai.
    text.nfd().any(|c| c.is_alphanumeric() && c >= '\u{e00}')
}
