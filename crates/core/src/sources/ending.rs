//! Leaves out last lines that only repeat what the reader shows elsewhere.
//!
//! Losing a real sentence is worse than leaving such a line, so every word of it has to be known.

use url::Url;

use super::excerpt::{beside_links, inline_text, links};
use crate::blocks::{Block, BlockKind, Inline};
use crate::extract::choose::letters;
use crate::extract::metadata::{Metadata, same_site, without_tracking};

/// Whole lines that say where an article is from, in lower case. `{title}` is a link to the article
/// with its title, `{site}` one with the name of the feed, and `{author}` one with an author.
const ORIGINS: [&str; 6] = [
    "{title}",
    "seguir leyendo: {title}",
    "the post {title} appeared first on {site}",
    "la entrada {title} se publicó primero en {site}",
    "o post {title} apareceu primeiro em {site}",
    "la noticia {title} fue publicada originalmente en {site} por {author}",
];
/// What may stand before the links to tags.
const TAG_LABELS: [&str; 4] = ["", "tags", "etiquetas", "marcadores"];
/// Folders in the address of the page of a tag.
const TAG_FOLDERS: [&str; 11] = [
    "tag",
    "tags",
    "topic",
    "topics",
    "category",
    "etiqueta",
    "etiquetas",
    "tema",
    "temas",
    "categoria",
    "categorias",
];

/// Removes the last paragraphs while they are only links to the item's tags, or one of `ORIGINS`.
/// Something is always left. Returns whether any left.
pub(super) fn drop_repeats(
    blocks: &mut Vec<Block>,
    metadata: &Metadata,
    link: Option<&Url>,
    tags: &[String],
) -> bool {
    let Some(link) = link else {
        return false;
    };
    let before = blocks.len();
    while blocks.len() > 1
        && let Some(BlockKind::Paragraph { text }) = blocks.last().map(|block| &block.kind)
        && (is_origin(text, metadata, link) || is_tags(text, link, tags))
    {
        blocks.pop();
    }
    blocks.len() < before
}

fn is_origin(paragraph: &[Inline], metadata: &Metadata, link: &Url) -> bool {
    let mut line = String::new();
    for inline in paragraph {
        let Inline::Link { url, text } = inline else {
            line.push_str(&inline_text([inline]));
            continue;
        };
        let text = letters(&inline_text(text));
        let is = |value: &str| !text.is_empty() && letters(value) == text;
        let title = metadata.title.as_ref();
        let site = metadata.site_name.as_ref();
        let mut authors = metadata.authors.iter().flat_map(|authors| &authors.value);
        // The spaces around a link may be inside it.
        line.push_str(if !same_site(url, link) {
            return false;
        } else if title.is_some_and(|title| is(&title.value))
            && without_tracking(url) == without_tracking(link)
        {
            " {title} "
        } else if site.is_some_and(|site| is(&site.value)) {
            " {site} "
        } else if authors.any(|author| is(author)) {
            " {author} "
        } else {
            return false;
        });
    }
    let words: Vec<_> = line.split_whitespace().collect();
    let line = words.join(" ").to_lowercase();
    ORIGINS.contains(&line.trim_matches(['-', '–', '—', '.', ' ']))
}

fn is_tags(paragraph: &[Inline], link: &Url, tags: &[String]) -> bool {
    let is_tag = |(url, text): (&Url, &[Inline])| {
        let text = letters(&inline_text(text));
        same_site(url, link) && is_tag_page(url) && tags.iter().any(|tag| letters(tag) == text)
    };
    let is_separator = |c: char| c.is_whitespace() || [',', '·', '|', '/', ':'].contains(&c);
    let beside = beside_links(paragraph).to_lowercase();
    TAG_LABELS.contains(&beside.trim_matches(is_separator))
        && links(paragraph).next().is_some()
        && links(paragraph).all(is_tag)
}

fn is_tag_page(url: &Url) -> bool {
    let parts = url.path_segments().into_iter().flatten();
    let mut parts = parts.skip_while(|part| !TAG_FOLDERS.contains(part)).skip(1);
    parts.any(|part| !part.is_empty())
}
