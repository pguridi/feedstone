//! Tells whether the page that a link led to is still the article.
//!
//! Many sites move posts, so a redirect within the site is followed when something shows that it leads
//! to the article. When nothing does, the page is refused and the text of the feed stays.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use url::{Url, form_urlencoded};

use super::PipelineError;
use crate::extract::metadata::{Metadata, is_home, same_page, same_site, stem, value};
use crate::sources::allows_only_feeds;

/// Shorter words are in most texts, so they do not show that two have the same subject.
const MIN_WORD: usize = 4;

/// Names of pages that are never the article, without hyphens and underscores. The names of the other
/// pages of a site need no list: when nothing in common with the entry is found, they are refused.
const NEVER_ARTICLES: [&str; 13] = [
    "404", "app", "apps", "auth", "error", "login", "logon", "notfound", "register", "signin",
    "signup", "sso", "wplogin",
];

/// Refuses a page that turned out to be on Substack or Medium, such as behind a shortener. Only the
/// answer tells, so the request was made by then.
pub(super) fn check_service(url: &Url) -> Result<(), PipelineError> {
    match allows_only_feeds(url) {
        true => Err(PipelineError::PagesNotAllowed),
        false => Ok(()),
    }
}

/// Refuses an address that cannot be the article's. Otherwise tells whether the link was redirected
/// within its site, so that the page itself has to be checked too. `is_own` tells the feed's site.
pub(super) fn check_address(
    link: &Url,
    url: &Url,
    is_own: impl Fn(&Url) -> bool,
) -> Result<bool, PipelineError> {
    check_service(url)?;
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

/// Whether the page is not the article, or nothing shows that it is. The text of the feed is safer
/// than that of a login page.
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
    let (name, landing) = (last_segment(link), last_segment(url));
    if landing == name {
        return false;
    }
    if NEVER_ARTICLES.contains(&&*landing.replace(['-', '_'], "")) {
        return true;
    }

    // The name of the site is in many titles, also in that of a login page.
    let site_name = value(&page.site_name).map_or("", |name| name);
    let site = &words(feed_title) | &words(site_name);
    let subject =
        |title: Option<&String>| title.map_or(HashSet::new(), |title| &words(title) - &site);
    let (entry_title, page_title) = (value(&entry.title), value(&page.title));
    let (expected, title) = (subject(entry_title), subject(page_title));
    let same_title = entry_title
        .zip(page_title)
        .is_some_and(|(entry, page)| entry != feed_title && has_title(page, entry));
    if same_title || !expected.is_disjoint(&title) {
        return false;
    }
    let expected = &expected | &words(&name);
    let mut addresses = canonical.map(last_segment).into_iter().chain([landing]);
    if addresses.any(|found| found == name || !words(&found).is_disjoint(&expected)) {
        return false;
    }
    // Both titles have a subject, and not the same one.
    let differs = !expected.is_empty() && !title.is_empty();
    differs || !has_number(url)
}

/// Whether a page's title is this one, alone or beside the name of the site.
fn has_title(page: &str, title: &str) -> bool {
    let title = title.trim().to_lowercase();
    let page = page.to_lowercase();
    let mut parts = page
        .split([
            '|', '\u{2039}', '\u{203a}', '\u{b7}', '\u{2013}', '\u{2014}',
        ])
        .flat_map(|part| part.split(" - "));
    !title.is_empty() && (page.trim() == title || parts.any(|part| part.trim() == title))
}

/// Whether an address has the number of a post, as in `/p/77` and `/index.php?id=77`.
fn has_number(url: &Url) -> bool {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|c| c.is_ascii_digit());
    last_segment(url).split(['-', '_']).any(is_number)
        || url.query_pairs().any(|(_, value)| is_number(&value))
}

/// The last part of the path without its extension, which is often made from the title.
fn last_segment(url: &Url) -> String {
    let mut segments = url.path_segments().into_iter().flatten();
    let last = segments.rfind(|part| !part.is_empty());
    let last = last.unwrap_or_default();
    let name = stem(last);
    // Decodes `%C3%B1`.
    let decoded = form_urlencoded::parse(name.as_bytes()).next();
    decoded.map_or(String::new(), |(name, _)| name.to_lowercase())
}

/// The words that can show a subject, in lower case and without accents. Thai and later scripts may
/// not separate words, so nothing can be told from theirs.
fn words(text: &str) -> HashSet<String> {
    let text: String = text
        .to_lowercase()
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect();
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= MIN_WORD && word.chars().all(|c| c < '\u{e00}'))
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Such as by a shortener, or from another site. The request was made by then.
    #[test]
    fn a_page_that_turns_out_to_be_on_medium_is_refused() {
        let check = |link: &str, url: &str| {
            let (link, url): (Url, Url) = (link.parse().unwrap(), url.parse().unwrap());
            check_address(&link, &url, |url| same_site(url, &link))
        };
        for link in ["https://short.example/a", "https://medium.com/a"] {
            for url in [
                "https://medium.com/@name/one",
                "https://name.substack.com/p/one",
            ] {
                let checked = check(link, url);
                assert!(
                    matches!(checked, Err(PipelineError::PagesNotAllowed)),
                    "{link} {url}: {checked:?}"
                );
            }
        }
        assert!(check("https://news.example/a", "https://news.example/b").unwrap());
    }
}
