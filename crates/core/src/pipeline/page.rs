//! Loading the page of an article.

use url::Url;
use uuid::Uuid;

use super::landing::{check_address, is_other_page};
use super::{Pace, PipelineError, blocking, off_thread, successful};
use crate::extract::choose::{Extracted, Mode, extract};
use crate::extract::metadata::{Metadata, page_metadata, same_site};
use crate::extract::tags::{PublisherTag, page_tags};
use crate::extract::{ExtractError, parse_article};
use crate::fetch::{FetchError, Fetcher, Request, Response};
use crate::sources::allows_only_feeds;
use crate::store::{Article, ContentSource, NewPage, Store, StoreError};

const MAX_PAGE_BYTES: usize = 5_000_000;

/// Whether the page of an article has to be loaded: the feed gave only an excerpt, left out pictures,
/// or the user always wants the full page of it. The text of a feed is cleaner than that of a page, so
/// otherwise a full one is enough. Never for a page that is there and up to date, also when it is of
/// no use, nor for one that must not be fetched.
pub fn needs_page(article: &Article) -> bool {
    let is_wanted = article.feed_is_excerpt || article.feed_lacks_pictures || article.full_page;
    is_wanted && !has_page(article) && is_allowed(article)
}

fn has_page(article: &Article) -> bool {
    article.content_source == ContentSource::Page && !article.page_outdated
}

/// Hacker News and others link to services that allow only their feeds, so the link counts too.
fn is_allowed(article: &Article) -> bool {
    !article.no_pages && !article.entry_link.as_ref().is_some_and(allows_only_feeds)
}

/// Loads the page of an article, unless the article already holds it. After an error the article
/// is as it was. A page that must not be fetched gives `PagesNotAllowed`, and one on a host that wants
/// a pause gives the status 429 without asking.
///
/// The feed can change the entry in the meantime. Then the article has
/// `page_outdated`, and the page has to be loaded again.
pub async fn load_full(
    article: Uuid,
    f: &Fetcher,
    pace: &Pace,
    s: &Store,
) -> Result<(), PipelineError> {
    let stored = s.article(article)?.ok_or(StoreError::NotFound)?;
    if has_page(&stored) {
        return Ok(());
    }
    if !is_allowed(&stored) {
        return Err(PipelineError::PagesNotAllowed);
    }
    // Without the content, which would stay in memory during the download: the braces drop the rest.
    let Article {
        feed_id,
        entry_link,
        feed_version,
        metadata: entry,
        ..
    } = { stored };
    let link = entry_link.ok_or(PipelineError::NoLink)?;
    let feed = s.feed(feed_id)?.ok_or(StoreError::NotFound)?;
    let moved_to = s.fetch_state(feed_id)?.moved_to;
    let request = Request {
        url: link.clone(),
        max_bytes: MAX_PAGE_BYTES,
        etag: None,
        last_modified: None,
        read: None,
    };
    let mut turn = pace.turn(&link, None).await;
    // Opening an article is no wish to disturb the site, unlike a click on refresh.
    if pace.is_paused(&link, None) {
        return Err(FetchError::Status(429).into());
    }
    let answer = turn.ask(f, request).await;
    let response = successful(answer?)?;
    let url = response.final_url.clone();
    // The feed's own site has two addresses after it moved.
    let is_own = |link: &Url| {
        same_site(link, &feed.url) || moved_to.as_ref().is_some_and(|site| same_site(link, site))
    };
    let redirected = check_address(&link, &url, is_own)?;
    if !response.is_html() {
        return Err(PipelineError::NotAPage);
    }
    // A parser that panics on a page found no article in it.
    let page = off_thread(move || read_page(&response), ExtractError::NoArticle);
    let (metadata, tags, found) = page.await?;
    if redirected && is_other_page(&link, &entry, &feed.title, &url, &metadata) {
        return Err(PipelineError::OtherPage);
    }
    let page = NewPage {
        loaded_for: feed_version,
        final_url: url,
        metadata,
        tags,
        blocks: found.blocks,
        text: found.text,
    };
    match blocking(|| s.save_page(article, page))? {
        true => Ok(()),
        false => Err(PipelineError::OtherPage),
    }
}

fn read_page(page: &Response) -> Result<(Metadata, Vec<PublisherTag>, Extracted), ExtractError> {
    let url = &page.final_url;
    let found = extract(&page.body, url, Mode::Both)?;
    let doc = parse_article(&page.body)?;
    Ok((
        page_metadata(&doc, url, &found.text),
        page_tags(&doc, url),
        found,
    ))
}
