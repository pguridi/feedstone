//! Loading the page of an article.

use url::Url;
use uuid::Uuid;

use super::landing::{check_address, is_other_page};
use super::{Pace, PipelineError, blocking, off_thread, successful};
use crate::extract::choose::{Extracted, Mode, extract};
use crate::extract::metadata::{Metadata, page_metadata, same_site};
use crate::extract::tags::{PublisherTag, page_tags};
use crate::extract::{ExtractError, parse_page};
use crate::fetch::{Fetcher, Request, Response};
use crate::store::{Article, ContentSource, NewPage, Store, StoreError};

const MAX_PAGE_BYTES: usize = 5_000_000;

/// Whether the feed gave only an excerpt or left out pictures, and the page for it is missing or
/// outdated. The text of a feed is cleaner than that of a page, so otherwise a full one is enough.
pub fn needs_page(article: &Article) -> bool {
    let has_page = article.content_source == ContentSource::Page && !article.page_outdated;
    (article.feed_is_excerpt || article.feed_lacks_pictures) && !has_page
}

/// Loads the page of an article, unless the article already holds it. After an error the article
/// is as it was.
///
/// The feed can change the entry in the meantime. Then the article has
/// `page_outdated`, and the page has to be loaded again.
pub async fn load_full(
    article: Uuid,
    f: &Fetcher,
    pace: &Pace,
    s: &Store,
) -> Result<(), PipelineError> {
    // Without the content, which would stay in memory during the download.
    let Article {
        feed_id,
        link,
        content_source,
        page_outdated,
        feed_version,
        metadata: entry,
        ..
    } = s.article(article)?.ok_or(StoreError::NotFound)?;
    if content_source == ContentSource::Page && !page_outdated {
        return Ok(());
    }
    let link = link.ok_or(PipelineError::NoLink)?;
    let feed = s.feed(feed_id)?.ok_or(StoreError::NotFound)?;
    let moved_to = s.fetch_state(feed_id)?.moved_to;
    let request = Request {
        url: link.clone(),
        max_bytes: MAX_PAGE_BYTES,
        etag: None,
        last_modified: None,
    };
    let turn = pace.turn(&link, None).await;
    let answer = f.get(request).await;
    drop(turn);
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
    blocking(|| s.save_page(article, page))?;
    Ok(())
}

fn read_page(page: &Response) -> Result<(Metadata, Vec<PublisherTag>, Extracted), ExtractError> {
    let url = &page.final_url;
    let found = extract(&page.body, url, Mode::Both)?;
    let doc = parse_page(&page.body)?;
    Ok((
        page_metadata(&doc, url, &found.text),
        page_tags(&doc, url),
        found,
    ))
}
