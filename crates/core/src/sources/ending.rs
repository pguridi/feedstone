//! Leaves out last lines that only repeat what the reader shows elsewhere.
//!
//! Losing a real sentence is worse than leaving such a line, so every word of it has to be known.

use std::collections::HashSet;

use url::Url;

use super::excerpt::{beside_links, inline_text, links};
use crate::blocks::{Block, BlockKind, Inline};
use crate::extract::choose::letters;
use crate::extract::metadata::{Metadata, same_site, value, without_tracking};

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
/// None of them has more links.
const MAX_ORIGIN_LINKS: usize = 3;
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
    let known = Known::new(metadata, link, tags);
    let before = blocks.len();
    while blocks.len() > 1
        && let Some(BlockKind::Paragraph { text }) = blocks.last().map(|block| &block.kind)
        && (known.is_origin(text) || known.is_tags(text))
    {
        blocks.pop();
    }
    blocks.len() < before
}

/// What a last line may repeat. Names are only letters, worked out once for all links.
struct Known<'a> {
    link: &'a Url,
    /// `link` without what tells where a reader came from.
    page: Url,
    title: String,
    site: String,
    authors: Vec<String>,
    tags: HashSet<String>,
}

impl<'a> Known<'a> {
    fn new(metadata: &Metadata, link: &'a Url, tags: &[String]) -> Self {
        let authors = value(&metadata.authors).into_iter().flatten();
        Known {
            link,
            page: without_tracking(link),
            title: value(&metadata.title).map_or(String::new(), |title| letters(title)),
            site: value(&metadata.site_name).map_or(String::new(), |site| letters(site)),
            authors: authors.map(|author| letters(author)).collect(),
            tags: tags.iter().map(|tag| letters(tag)).collect(),
        }
    }

    fn is_origin(&self, paragraph: &[Inline]) -> bool {
        if links(paragraph).nth(MAX_ORIGIN_LINKS).is_some() {
            return false;
        }
        let mut line = String::new();
        for inline in paragraph {
            match inline {
                Inline::Link { url, text } => match self.placeholder(url, text) {
                    Some(placeholder) => line.push_str(placeholder),
                    None => return false,
                },
                other => {
                    let text = inline_text([other]);
                    // It could pass for a placeholder.
                    if text.contains('{') {
                        return false;
                    }
                    line.push_str(&text);
                }
            }
        }
        let words: Vec<_> = line.split_whitespace().collect();
        let line = words.join(" ").to_lowercase();
        ORIGINS.contains(&line.trim_matches(['-', '–', '—', '.', ' ']))
    }

    /// What stands for a link in `ORIGINS`. The spaces around a link may be inside it.
    fn placeholder(&self, url: &Url, text: &[Inline]) -> Option<&'static str> {
        let text = letters(&inline_text(text));
        if text.is_empty() || !same_site(url, self.link) {
            None
        } else if text == self.title && without_tracking(url) == self.page {
            Some(" {title} ")
        } else if text == self.site {
            Some(" {site} ")
        } else {
            self.authors.contains(&text).then_some(" {author} ")
        }
    }

    fn is_tags(&self, paragraph: &[Inline]) -> bool {
        let is_tag = |(url, text): (&Url, &[Inline])| {
            let tag = letters(&inline_text(text));
            same_site(url, self.link) && self.tags.contains(&tag) && is_page_of(&tag, url)
        };
        let is_separator = |c: char| c.is_whitespace() || [',', '·', '|', '/', ':'].contains(&c);
        let beside = beside_links(paragraph).to_lowercase();
        TAG_LABELS.contains(&beside.trim_matches(is_separator))
            && links(paragraph).next().is_some()
            && links(paragraph).all(is_tag)
    }
}

/// Whether an address ends at a tag, and not at a file or a story below it. `tag` is only letters.
/// Its name there may be another, such as `ai`, but a dot could be that of a file.
fn is_page_of(tag: &str, url: &Url) -> bool {
    let parts = url.path_segments().into_iter().flatten();
    let mut parts = parts.filter(|part| !part.is_empty());
    let (name, folder) = (parts.next_back(), parts.next_back());
    folder.is_some_and(|folder| TAG_FOLDERS.contains(&folder))
        && name.is_some_and(|name| !name.contains('.') || letters(name) == tag)
        && without_tracking(url).query().is_none()
}
