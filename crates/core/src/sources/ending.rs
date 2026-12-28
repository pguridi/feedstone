//! Leaves out last lines that only repeat what an item says elsewhere.

use std::collections::HashSet;

use url::Url;

use super::excerpt::{inline_text, links, words_beside};
use crate::blocks::{Block, BlockKind, Inline};
use crate::extract::choose::letters;
use crate::extract::metadata::{same_site, without_tracking};

/// Most words beside the links of a line that says where the article is from, such as "A was
/// originally published in B on Medium, where people are continuing the conversation by ...".
const MAX_ORIGIN: u32 = 20;
/// Most words beside the links of a line of tags, such as "Tags:".
const MAX_LABEL: u32 = 1;

/// Removes the last paragraphs while they are only the tags, or a link to the article itself with
/// its title. The reader shows both already. Something is always left. Returns whether any left.
pub(super) fn drop_repeats(
    blocks: &mut Vec<Block>,
    title: Option<&str>,
    link: Option<&Url>,
    tags: &[String],
) -> bool {
    let Some(link) = link else {
        return false;
    };
    let own_link = without_tracking(link);
    let own_title = title.map(letters).filter(|title| !title.is_empty());
    let own_tags: HashSet<_> = tags.iter().map(|tag| letters(tag)).collect();
    let repeats = |paragraph: &[Inline]| {
        let beside = words_beside(paragraph);
        if beside > MAX_ORIGIN {
            return false;
        }
        let mut found = links(paragraph).map(|(url, text)| (url, letters(&inline_text(text))));
        let mut only_tags = beside <= MAX_LABEL && links(paragraph).next().is_some();
        found.any(|(url, text)| {
            only_tags &= same_site(url, link) && own_tags.contains(&text);
            own_title.as_ref() == Some(&text) && without_tracking(url) == own_link
        }) || only_tags
    };
    let before = blocks.len();
    while blocks.len() > 1
        && let Some(BlockKind::Paragraph { text }) = blocks.last().map(|block| &block.kind)
        && repeats(text)
    {
        blocks.pop();
    }
    blocks.len() < before
}
