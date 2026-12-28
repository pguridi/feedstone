//! Tells the own words of a feed from what it took of the page that it links to.
//!
//! The comparison in `choose` asks whether a page has every line of a feed. That does not fit here: a
//! copy in which one line differs would count as a comment, and be shown above the same article.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::slice::from_ref;

use super::words::{MIN_SENTENCE, count_words, is_unspaced};
use crate::blocks::{Block, BlockKind, Inline, plain_text};

/// Words that follow each other on the page too are taken from there when they are as many.
const RUN: usize = 4;
/// A text with more than this many copied words for each of its own is a copy with small differences,
/// such as the name of a photographer.
const MAX_COPIED: u32 = 4;
/// Longer texts of a page and a feed together, in bytes, are not compared: see `choose`.
const MAX_COMPARED: usize = 500_000;

/// Whether a feed says something that is not on the page: more than an excerpt, a copy, a quote or a
/// link. `page` has all that the page says, also its title and description.
pub(crate) fn has_own_words(feed: &[Block], page: &str) -> bool {
    // What is quoted is of somebody else.
    let said = feed.iter().filter(|block| !is_quote_or_link(block));
    let said: Vec<_> = said.map(|block| plain_text(from_ref(block))).collect();
    let length: usize = said.iter().map(String::len).sum();
    if length == 0 || length + page.len() > MAX_COMPARED {
        return false;
    }
    let page = Page::new(page);
    let (mut own, mut copied) = (0, 0);
    for line in said.iter().flat_map(|text| text.lines()) {
        let words = words(line);
        let new = page.lacks(&words);
        let count = count_words(&new.join(" "));
        copied += count_words(&words.join(" ")) - count;
        if count >= MIN_SENTENCE || ends_as_sentence(line) {
            own += count;
        }
    }
    own > 0 && own.saturating_mul(MAX_COPIED) >= copied
}

/// Whether a block is a quote, or a paragraph with nothing but links, such as "Comments".
fn is_quote_or_link(block: &Block) -> bool {
    match &block.kind {
        BlockKind::Quote { .. } => true,
        BlockKind::Paragraph { text } => text.iter().all(|inline| match inline {
            Inline::Link { .. } | Inline::LineBreak => true,
            Inline::Text(text) => !text.contains(char::is_alphanumeric),
            _ => false,
        }),
        _ => false,
    }
}

/// Whether a line ends as a sentence does, and not as one that was cut or that leads to more.
fn ends_as_sentence(line: &str) -> bool {
    let end = line.trim_end_matches(|c: char| !c.is_alphanumeric());
    let end = &line[end.len()..];
    end.contains(['.', '!', '?', '。', '！', '？']) && !end.contains('…') && !end.contains("...")
}

/// The words of a page, to look others up.
struct Page {
    runs: HashSet<[u64; RUN]>,
    lines: HashSet<Vec<u64>>,
}

impl Page {
    fn new(text: &str) -> Page {
        let lines: Vec<_> = text.lines().map(|line| hashes(&words(line))).collect();
        let all = lines.concat();
        Page {
            runs: all.array_windows().copied().collect(),
            lines: lines.into_iter().filter(|line| line.len() < RUN).collect(),
        }
    }

    /// The words of a line that the page does not have in the same place of a sentence.
    fn lacks<'a>(&self, line: &'a [String]) -> Vec<&'a str> {
        let hashes = hashes(line);
        let mut is_new = vec![!self.lines.contains(&hashes); line.len()];
        for (start, run) in hashes.array_windows::<RUN>().enumerate() {
            if self.runs.contains(run) {
                is_new[start..start + RUN].fill(false);
            }
        }
        let words = line.iter().zip(is_new);
        words
            .filter_map(|(word, is_new)| is_new.then_some(word.as_str()))
            .collect()
    }
}

/// Words in lower case, without signs. A character of Japanese or Chinese is a word here.
fn words(line: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    for c in line.chars() {
        let is_alone = is_unspaced(c);
        // An apostrophe has several forms, and is inside a word.
        if is_alone || !(c.is_alphanumeric() || matches!(c, '\'' | '’')) {
            words.push(String::new());
        }
        if c.is_alphanumeric() {
            words
                .last_mut()
                .expect("it is never empty")
                .extend(c.to_lowercase());
        }
        if is_alone {
            words.push(String::new());
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

fn hashes(words: &[String]) -> Vec<u64> {
    let hash = |word: &String| {
        let mut hasher = DefaultHasher::new();
        word.hash(&mut hasher);
        hasher.finish()
    };
    words.iter().map(hash).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "The lighthouse returns\n\
        For ten years the keepers climbed the stairs every evening and filled the lamp with oil.\n\
        On Monday the council voted to light it again, after a long argument about the price.\n\
        “We never stopped cleaning the glass,” said Ana Mar, who kept the key all this time.\n\
        The first boat to see it will be the ferry at nine. Tickets are sold on the pier.";
    const FIRST: &str =
        "For ten years the keepers climbed the stairs every evening and filled the lamp with oil.";
    const COMMENT: &str = "I took that ferry as a child, and nobody told me the lamp was dark.";

    fn paragraph(text: &str) -> BlockKind {
        BlockKind::Paragraph {
            text: vec![Inline::Text(text.into())],
        }
    }

    fn quote(text: &str) -> BlockKind {
        BlockKind::Quote {
            blocks: blocks(vec![paragraph(text)]),
        }
    }

    fn link(text: &str) -> Inline {
        Inline::Link {
            url: "https://talk.example/1".parse().unwrap(),
            text: vec![Inline::Text(text.into())],
        }
    }

    fn blocks(kinds: Vec<BlockKind>) -> Vec<Block> {
        kinds
            .into_iter()
            .map(|kind| Block { id: 0, kind })
            .collect()
    }

    fn says(kinds: Vec<BlockKind>) -> bool {
        has_own_words(&blocks(kinds), PAGE)
    }

    #[test]
    fn a_comment_is_of_the_feed_alone_or_beside_a_quote() {
        assert!(says(vec![paragraph(COMMENT)]));
        assert!(says(vec![quote(FIRST), paragraph(COMMENT)]));
        // However long the quote is.
        assert!(says(vec![quote(&PAGE.repeat(5)), paragraph(COMMENT)]));
        // Some feeds do not mark what they quote.
        assert!(says(vec![paragraph(FIRST), paragraph(COMMENT)]));
        assert!(says(vec![paragraph(&format!("{FIRST} {COMMENT}"))]));
        // Common words that the page has too.
        assert!(says(vec![paragraph(
            "The lamp and the glass: on Monday the ferry will be dark for years."
        )]));
    }

    #[test]
    fn a_short_comment_is_a_sentence() {
        for (text, expected) in [
            ("Finally!", true),
            ("Lovely (and overdue.)", true),
            ("やった。", true),
            ("¡Por fin!", true),
            ("Comments", false),
            ("Read more…", false),
            ("Keep reading...", false),
            ("Points: 43", false),
            ("", false),
        ] {
            assert_eq!(
                says(vec![quote(FIRST), paragraph(text)]),
                expected,
                "{text}"
            );
        }
        let only_links = vec![
            link("The discussion of this story on another site!"),
            link("2."),
        ];
        assert!(!says(vec![BlockKind::Paragraph { text: only_links }]));
    }

    #[test]
    fn what_the_page_says_too_is_no_comment() {
        let copy: Vec<_> = PAGE.lines().map(paragraph).collect();
        assert!(!says(copy.clone()), "a copy");
        assert!(!says(vec![quote(PAGE)]), "a quote");
        assert!(!says(vec![quote("What another page says about the pier.")]));
        for excerpt in [
            FIRST,
            "For ten years the keepers climbed the stairs every evening and fil…",
            "FOR TEN YEARS the keepers climbed the stairs every evening […]",
            // Other signs, and lines in other places.
            "\"We never stopped cleaning the glass\", said Ana Mar - who kept the key all this time. The \
             first boat to see it\nwill be the ferry at nine.",
            "The lighthouse returns",
        ] {
            assert!(!says(vec![paragraph(excerpt)]), "{excerpt}");
        }
    }

    /// As when the feed is of the site itself, but answers from another host.
    #[test]
    fn a_copy_with_other_words_here_and_there_is_no_comment() {
        let edited = PAGE.replace("Monday", "Tuesday").replace("nine", "ten");
        assert!(!says(edited.lines().map(paragraph).collect()));
        let mut longer: Vec<_> = PAGE.lines().map(paragraph).collect();
        longer.push(paragraph("Photo by Rui Tavares for the harbour office."));
        assert!(!says(longer));
    }

    #[test]
    fn languages_without_spaces_are_compared_too() {
        let page = "灯台の光が十年ぶりに港に戻ることになった。町の議会が月曜日に決めた。";
        let says = |text: &str| has_own_words(&blocks(vec![paragraph(text)]), page);
        assert!(!says("灯台の光が十年ぶりに港に戻ることになった。"));
        assert!(says("子供のころ、あの船に何度も乗ったのを思い出した。"));
    }

    /// Whoever writes the feed or the page must not make opening it slow.
    #[test]
    fn huge_texts_take_little_time() {
        let start = std::time::Instant::now();
        let words = |word: &str| format!("{word} ").repeat(400_000 / (word.len() + 1));
        for (feed, page) in [
            (words("a"), words("a")),
            (words("a\n"), words("a\n")),
            (words("a. b.\n"), words("a. c.\n")),
            ("灯".repeat(100_000), "灯".repeat(100_000)),
        ] {
            let blocks = blocks(feed.lines().map(paragraph).collect());
            has_own_words(&blocks, &page);
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            start.elapsed()
        );
    }
}
