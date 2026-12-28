//! Leaves out last lines that only repeat what an item says elsewhere.

use url::Url;

use super::excerpt::{inline_text, links};
use crate::blocks::{Block, BlockKind, Inline};
use crate::extract::choose::letters;
use crate::extract::metadata::{count_words, same_site, without_tracking};

/// Most words beside the links of a line that says where the article is from, such as "A was
/// originally published in B on Medium, where people are continuing the conversation by ...".
const MAX_ORIGIN: u32 = 20;
/// Most words beside the links of a line of tags, such as "Tags:".
const MAX_LABEL: u32 = 1;

/// Removes the last paragraphs while they are only the tags, or a link to the article itself with
/// its title. The reader shows both already. Something is always left.
pub(super) fn drop_repeats(
    blocks: &mut Vec<Block>,
    title: Option<&str>,
    link: Option<&Url>,
    tags: &[String],
) {
    let Some(link) = link else {
        return;
    };
    let own = without_tracking(link);
    let title = title.map(letters).filter(|title| !title.is_empty());
    let tags: Vec<_> = tags.iter().map(|tag| letters(tag)).collect();
    let repeats = |text: &[Inline]| {
        let beside = text.iter().filter(|i| !matches!(i, Inline::Link { .. }));
        let beside = count_words(&inline_text(beside));
        let links: Vec<_> = links(text)
            .map(|(url, text)| (url, letters(&inline_text(text))))
            .collect();
        let is_origin = beside <= MAX_ORIGIN
            && links
                .iter()
                .any(|(url, text)| title.as_ref() == Some(text) && without_tracking(url) == own);
        let is_tags = beside <= MAX_LABEL
            && !links.is_empty()
            && links
                .iter()
                .all(|(url, text)| same_site(url, link) && tags.contains(text));
        is_origin || is_tags
    };
    while blocks.len() > 1
        && let Some(BlockKind::Paragraph { text }) = blocks.last().map(|block| &block.kind)
        && repeats(text)
    {
        blocks.pop();
    }
}
