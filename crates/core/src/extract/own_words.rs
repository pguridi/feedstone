//! Tells the own words of a feed from what it took of the page that it links to.
//!
//! The comparison in `choose` asks whether a page has every line of a feed. That does not fit here: a
//! copy in which one line differs would count as a comment, and be shown above the same article.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization;

use super::choose::{MAX_COMPARED, text_of};
use super::words::{MIN_SENTENCE, count_words, is_unspaced};
use crate::blocks::{Block, BlockKind, Inline};
use crate::hash::fnv1a;

/// Words that follow each other on the page too are taken from there when they are as many.
const RUN: usize = 4;
/// A text with more than this many copied words for each of its own is a copy with small differences,
/// such as the name of a photographer.
const MAX_COPIED: u32 = 4;

/// How a sentence ends, also in Arabic, Urdu, Hindi, Japanese and Chinese.
pub(crate) const ENDS: [char; 11] = ['.', '!', '?', '。', '！', '？', '؟', '۔', '।', '｡', '．'];

/// What can stand around an address.
const BRACKETS: [(char, char); 4] = [('(', ')'), ('[', ']'), ('<', '>'), ('（', '）')];

/// Whether a block is a quote, or has nothing but links, such as "Comments".
fn is_quote_or_link(block: &Block) -> bool {
    match &block.kind {
        BlockKind::Quote { .. } => true,
        BlockKind::Paragraph { text } => text.iter().all(is_link),
        BlockKind::List { items, .. } => items.iter().flatten().all(is_quote_or_link),
        _ => false,
    }
}

/// Whether this has no words beside links.
fn is_link(inline: &Inline) -> bool {
    match inline {
        Inline::Link { .. } | Inline::LineBreak => true,
        Inline::Text(text) | Inline::Code(text) => !text.contains(char::is_alphanumeric),
        Inline::Strong(text) | Inline::Emphasis(text) | Inline::Sub(text) | Inline::Sup(text) => {
            text.iter().all(is_link)
        }
    }
}

/// Whether a line ends as a sentence does, and not as one that was cut or that leads to more.
fn ends_as_sentence(line: &str) -> bool {
    let end = line.trim_end_matches(|c: char| !c.is_alphanumeric());
    let end = &line[end.len()..];
    end.contains(ENDS) && !end.contains('…') && !end.contains("...")
}

/// The words of a page, to compare what several feeds say with them.
pub(crate) struct Page {
    /// Of its text, in bytes.
    length: usize,
    runs: HashSet<[u64; RUN]>,
    lines: HashSet<Vec<u64>>,
}

impl Page {
    /// `text` has all that the page says, also its title and description.
    pub(crate) fn new(text: &str) -> Page {
        let length = text.len();
        // Too long to be compared with anything.
        let text = if length > MAX_COMPARED { "" } else { text };
        let lines: Vec<_> = text
            .lines()
            .map(|line| hashes(&words(&without_addresses(line))))
            .collect();
        let all = lines.concat();
        Page {
            length,
            runs: all.array_windows().copied().collect(),
            lines: lines.into_iter().filter(|line| line.len() < RUN).collect(),
        }
    }

    /// Whether a feed says something that is not on the page: more than an excerpt, a copy, a quote or a
    /// link.
    pub(crate) fn is_commented_by(&self, feed: &[Block]) -> bool {
        // What is quoted is of somebody else.
        let said = feed.iter().filter(|block| !is_quote_or_link(block));
        let said: Vec<_> = said.map(text_of).collect();
        let length: usize = said.iter().map(String::len).sum();
        if length + self.length > MAX_COMPARED {
            return false;
        }
        let (mut own, mut copied) = (0, 0);
        for line in said.iter().flat_map(|text| text.lines()) {
            let line = without_addresses(line);
            let words = words(&line);
            let new = self.lacks(&words);
            let count = count_words(&new.join(" "));
            copied += count_words(&words.join(" ")) - count;
            if count >= MIN_SENTENCE || ends_as_sentence(&line) {
                own += count;
            }
        }
        own > 0 && own.saturating_mul(MAX_COPIED) >= copied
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
    let mut spaced = String::with_capacity(line.len());
    // An accent can be a character of its own.
    for c in line.chars().nfc() {
        if is_unspaced(c) {
            spaced.extend([' ', c, ' ']);
        } else if c.is_alphanumeric() {
            spaced.extend(c.to_lowercase());
        } else if !matches!(c, '\'' | '’') {
            // An apostrophe has several forms, and is inside a word.
            spaced.push(' ');
        }
    }
    spaced.split_whitespace().map(String::from).collect()
}

/// A line without the addresses in it, which are no words. How it ends is then how its last sentence does.
fn without_addresses(line: &str) -> String {
    let mut rest = String::with_capacity(line.len());
    for part in line.split_whitespace() {
        let (before, after) = around_address(part);
        rest.extend([before, " ", after, " "]);
    }
    rest
}

/// What stands before and after the address in a part of a line without spaces, or all of it and nothing.
fn around_address(part: &str) -> (&str, &str) {
    let start = match part.find("://") {
        Some(end) => part[..end]
            .trim_end_matches(|c: char| c.is_ascii_alphabetic())
            .len(),
        None => part.find(char::is_alphanumeric).unwrap_or_default(),
    };
    let (before, address) = part.split_at(start);
    if !address.contains("://") && !address.starts_with("www.") {
        return (part, "");
    }
    // What follows a bracket around it belongs to the sentence again.
    let closing = BRACKETS.iter().find(|(open, _)| before.ends_with(*open));
    if let Some((_, after)) = closing.and_then(|(_, close)| address.rsplit_once(*close)) {
        return (before, after);
    }
    // Japanese and Chinese have no space after it. Any sign there belongs to it, or tells that it was cut.
    let end = address.find(is_unspaced).unwrap_or(address.len());
    (before, &address[end..])
}

fn hashes(words: &[String]) -> Vec<u64> {
    words.iter().map(|word| fnv1a(word.as_bytes())).collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cpu_time::ThreadTime;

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

    fn paragraphs(text: &str) -> Vec<BlockKind> {
        text.lines().map(paragraph).collect()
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
        Page::new(PAGE).is_commented_by(&blocks(kinds))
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
            ("هل هذا صحيح؟", true),
            ("آخرکار یہ ہو گیا۔", true),
            ("आखिरकार यह हो गया।", true),
            ("ﾔｯﾀ｡", true),
            ("やった．", true),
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
        let bold = Inline::Strong(vec![Inline::Emphasis(only_links.clone())]);
        let item = |text| blocks(vec![BlockKind::Paragraph { text }]);
        let list = BlockKind::List {
            ordered: false,
            items: vec![item(only_links.clone()), item(vec![bold.clone()])],
        };
        assert!(!says(vec![list]));
        assert!(!says(vec![BlockKind::Paragraph { text: vec![bold] }]));
        assert!(!says(vec![BlockKind::Paragraph { text: only_links }]));
        let list = BlockKind::List {
            ordered: false,
            items: vec![blocks(vec![paragraph(COMMENT)])],
        };
        assert!(says(vec![list]));
    }

    #[test]
    fn what_the_page_says_too_is_no_comment() {
        assert!(!says(paragraphs(PAGE)), "a copy");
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

    /// What hnrss.org writes under each story.
    #[test]
    fn addresses_are_no_words() {
        let about = "Article URL: https://news.example/2026/12/28/the-light-returns-to-the-old-pier.html\n\
            Comments URL: https://talk.example/item?id=42\n\
            Points: 43\n\
            # Comments: 12";
        assert!(!says(paragraphs(about)));
        for text in [
            "(www.talk.example/one-two-three-four-five-six-seven-eight)",
            "HTTPS://talk.example/one-two-three-four-five-six-seven-eight",
            // Letters outside ASCII, also with accents that are characters of their own.
            "https://müller.example/größe-und-gewicht-der-neuen-lampe-für-den-alten-turm",
            "https://talk.example/cafe\u{301}-one-two-three-four-five-six-seven-eight",
            "https://talk.example/маяк-снова-светит-над-старым-портом-после-десяти-лет",
        ] {
            assert!(!says(vec![paragraph(text)]), "{text}");
        }
        // No space ends them in Japanese and Chinese.
        assert!(says(vec![paragraph("https://talk.example/1を見て。")]));
    }

    /// The end of the sentence is before the address, whatever stands after that.
    #[test]
    fn a_short_comment_can_have_an_address_after_it() {
        for (text, expected) in [
            ("Worth your time. https://news.example/story", true),
            ("Worth your time. https://news.example/story.", true),
            ("Worth your time. https://news.example/2026/the-li…", true),
            ("Worth your time. (https://news.example/story)", true),
            ("Worth your time (https://news.example/story).", true),
            ("Worth your time [https://news.example/a_(b)_c].", true),
            (
                "Finally! www.news.example/story https://news.example/2",
                true,
            ),
            ("これは必読。 https://news.example/story", true),
            ("これは必読（https://news.example/story）。", true),
            ("Worth your time: https://news.example/story", false),
            ("Worth your time… https://news.example/story", false),
            ("Link: https://news.example/story.", false),
            ("Link: https://news.example/story!", false),
            ("Link: https://news.example/story。", false),
            ("(https://news.example/story).", false),
        ] {
            assert_eq!(says(vec![paragraph(text)]), expected, "{text}");
            // The address is a link, as most feeds have it.
            let start = text.find("www.").or(text.find("https://")).unwrap();
            let (before, address) = text.split_at(start);
            let text = vec![Inline::Text(before.into()), link(address)];
            let linked = vec![BlockKind::Paragraph { text }];
            assert_eq!(says(linked), expected, "{before} and a link");
        }
    }

    /// An accent can be a character of its own.
    #[test]
    fn a_copy_with_accents_written_in_another_way_is_no_comment() {
        let page = "El año pasado la población pidió más luz también allí, según el último número.";
        let copy: String = page.nfd().collect();
        assert_ne!(page, copy);
        assert!(!Page::new(page).is_commented_by(&blocks(vec![paragraph(&copy)])));
        assert!(!Page::new(&copy).is_commented_by(&blocks(vec![paragraph(page)])));
    }

    /// As when the feed is of the site itself, but answers from another host.
    #[test]
    fn a_copy_with_other_words_here_and_there_is_no_comment() {
        let edited = PAGE.replace("Monday", "Tuesday").replace("nine", "ten");
        assert!(!says(paragraphs(&edited)));
        let mut longer = paragraphs(PAGE);
        longer.push(paragraph("Photo by Rui Tavares for the harbour office."));
        assert!(!says(longer));
    }

    #[test]
    fn languages_without_spaces_are_compared_too() {
        let page = "灯台の光が十年ぶりに港に戻ることになった。町の議会が月曜日に決めた。";
        let says = |text: &str| Page::new(page).is_commented_by(&blocks(vec![paragraph(text)]));
        assert!(!says("灯台の光が十年ぶりに港に戻ることになった。"));
        assert!(says("子供のころ、あの船に何度も乗ったのを思い出した。"));
    }

    /// Whoever writes the feed or the page must not make opening it slow. Processor time, and compared
    /// with that of the same texts in 16 pieces, so that neither other programs nor a slow computer
    /// change the result. With the square of the length, the whole would take 16 times as long.
    #[test]
    fn huge_texts_take_little_time() {
        const PIECES: usize = 16;
        let time = |feed: &str, page: &str, times: usize| {
            let feed = blocks(paragraphs(feed));
            let start = ThreadTime::now();
            for _ in 0..times {
                Page::new(page).is_commented_by(&feed);
            }
            start.elapsed()
        };
        let piece = |text: &str| {
            let length = text.chars().count().div_ceil(PIECES);
            text.chars().take(length).collect::<String>()
        };
        let words = |word: &str| format!("{word} ").repeat(100_000 / (word.len() + 1));
        for (feed, page) in [
            (words("a"), words("a")),
            (words("a\n"), words("a\n")),
            (words("a. b.\n"), words("a. c.\n")),
            ("灯".repeat(25_000), "灯".repeat(25_000)),
            ("http://a ".repeat(10_000), "a".into()),
            ("http://".repeat(12_000), "www.".repeat(12_000)),
            ("\u{301}".repeat(25_000), "a".into()),
        ] {
            let whole = time(&feed, &page, 1);
            let pieces = time(&piece(&feed), &piece(&page), PIECES);
            // The rest is for a clock that moves in steps, as on Windows.
            assert!(
                whole < pieces * 4 + Duration::from_millis(200),
                "{whole:?}, in pieces {pieces:?}: {}",
                piece(&feed).chars().take(20).collect::<String>()
            );
        }
    }
}
