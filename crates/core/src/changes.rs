//! What tells a new version of an article from the same one with another counter.

use crate::blocks::{Block, BlockKind, Inline, push_inlines};
use crate::extract::metadata::{is_hidden, is_joiner};
use crate::extract::own_words::ENDS;
use crate::extract::words::is_unspaced;

/// The most characters of a line that can be a counter. Some pages end no paragraph with a mark, and a
/// long one is never only a date or a number of points.
const MAX_COUNTER: usize = 100;

/// What is compared of an article.
#[derive(Clone, Copy)]
pub struct Words<'a> {
    pub title: Option<&'a str>,
    pub blocks: &'a [Block],
}

/// Whether a text says something else than before, so that the old one is worth keeping. Only the words
/// of each line count, without capitals, spaces, and the marks around them.
///
/// These say nothing: lines that are only links, short lines with a number that are no sentence, such as
/// a date or "93 points", and the addresses of links and pictures. But when two texts have no others, as a
/// post without a title, those lines are all that one could lose, so they count.
pub fn is_new_version(old: Words, new: Words) -> bool {
    let (old, new) = (lines(old), lines(new));
    // Most of two versions is the same.
    let same = old.iter().zip(&new).take_while(|(old, new)| old == new);
    let same = same.count();
    let (old_rest, new_rest) = (&old[same..], &new[same..]);
    let counting = |lines| <[Line]>::iter(lines).filter_map(Line::counting_words);
    let every = |lines| <[Line]>::iter(lines).filter_map(Line::words);
    if counting(old_rest).ne(counting(new_rest)) {
        return true;
    }
    let is_all_left_out = counting(&old).chain(counting(&new)).next().is_none();
    is_all_left_out && every(old_rest).ne(every(new_rest))
}

/// One line of an article: a title, paragraph, heading, list item, caption, cell or row of code.
#[derive(PartialEq)]
struct Line<'a> {
    text: Text<'a>,
    /// Whether it is a paragraph or caption by itself, which a site also uses for dates and counters.
    can_count: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Text<'a> {
    Title(&'a str),
    Inlines(&'a [Inline]),
    Code(&'a str),
}

fn lines<'a>(words: Words<'a>) -> Vec<Line<'a>> {
    let mut lines = vec![];
    lines.extend(words.title.map(|title| Line {
        text: Text::Title(title),
        can_count: false,
    }));
    push_lines(words.blocks, false, &mut lines);
    lines
}

fn push_lines<'a>(blocks: &'a [Block], is_inside: bool, lines: &mut Vec<Line<'a>>) {
    for block in blocks {
        let mut push = |text, can_count| {
            let text = Text::Inlines(text);
            lines.push(Line { text, can_count });
        };
        match &block.kind {
            BlockKind::Paragraph { text } => push(text, !is_inside),
            BlockKind::Image { caption, .. } => push(caption, true),
            BlockKind::Heading { text, .. } => push(text, false),
            BlockKind::Table { rows } => {
                rows.iter()
                    .flatten()
                    .for_each(|cell| push(&cell.text, false));
            }
            BlockKind::Code { text, .. } => lines.extend(text.lines().map(|row| Line {
                text: Text::Code(row),
                can_count: false,
            })),
            BlockKind::List { items, .. } => {
                items.iter().for_each(|item| push_lines(item, true, lines));
            }
            BlockKind::Quote { blocks } => push_lines(blocks, true, lines),
            BlockKind::Collapsible { summary, blocks } => {
                push(summary, false);
                push_lines(blocks, is_inside, lines);
            }
            BlockKind::Divider | BlockKind::Video { .. } | BlockKind::Audio { .. } => {}
        }
    }
}

impl Line<'_> {
    /// Its words as they are compared, with a space between them. `None` without any.
    fn words(&self) -> Option<String> {
        let words = match self.text {
            Text::Title(title) => normal(title),
            Text::Inlines(text) => normal(&readable(text)),
            // Each mark can matter there.
            Text::Code(row) => row.split_whitespace().collect::<Vec<_>>().join(" "),
        };
        (!words.is_empty()).then_some(words)
    }

    /// The same, and `None` for a line that says nothing.
    fn counting_words(&self) -> Option<String> {
        let says_nothing = match self.text {
            Text::Inlines(text) => {
                is_only_links(text) || (self.can_count && is_counter(&readable(text)))
            }
            Text::Title(_) | Text::Code(_) => false,
        };
        match says_nothing {
            true => None,
            false => self.words(),
        }
    }
}

fn readable(text: &[Inline]) -> String {
    let mut line = String::new();
    push_inlines(text, &mut line);
    line
}

/// Whether nothing but marks stands outside of links.
fn is_only_links(text: &[Inline]) -> bool {
    text.iter().all(|inline| match inline {
        Inline::Link { .. } | Inline::LineBreak => true,
        Inline::Text(text) | Inline::Code(text) => !text.contains(is_of_word),
        Inline::Strong(text) | Inline::Emphasis(text) | Inline::Sub(text) | Inline::Sup(text) => {
            is_only_links(text)
        }
    })
}

/// Whether a line is short, has a number, and does not end like a sentence.
fn is_counter(line: &str) -> bool {
    // Thai and Lao end no sentence with a mark.
    let has_no_ends = |c| matches!(c, '\u{e00}'..='\u{eff}');
    // Also of Armenian, Ethiopic, Khmer and Burmese.
    let is_end = |c| ENDS.contains(&c) || matches!(c, '…' | '։' | '።' | '។' | '။');
    let end = line.trim_end_matches(|c: char| !c.is_alphanumeric()).len();
    line.trim().chars().nth(MAX_COUNTER).is_none()
        && line.contains(char::is_numeric)
        && !line.contains(has_no_ends)
        && !line[end..].contains(is_end)
}

/// The words of a text in small letters, with one space between them. Japanese and Chinese have no
/// spaces, so there each character is a word.
fn normal(text: &str) -> String {
    let mut words = String::with_capacity(text.len());
    // Where the word begins that is being read, after its space.
    let mut start = 0;
    let end_word = |words: &mut String, start: &mut usize| {
        let word = words[*start..].trim_end_matches(is_mark).len();
        words.truncate(*start + word);
        if word > 0 {
            words.push(' ');
        }
        *start = words.len();
    };
    let mut letters = text.chars().peekable();
    while let Some(c) = letters.next() {
        // Most of a text, and the rest takes longer.
        if c.is_ascii_alphanumeric() {
            words.push(c.to_ascii_lowercase());
        } else if c.is_whitespace() || matches!(c, '—' | '–' | '…') {
            end_word(&mut words, &mut start);
        } else if !c.is_ascii() && (is_hidden(c) || is_joiner(c)) {
            // It shows nothing.
        } else if is_unspaced(c) {
            end_word(&mut words, &mut start);
            words.push(c);
            end_word(&mut words, &mut start);
        } else {
            let c = quote(c);
            let is_minus = c == '-' && letters.peek().is_some_and(|next| next.is_numeric());
            if words.len() > start || !is_mark(c) || is_minus {
                words.extend(c.to_lowercase());
            }
        }
    }
    end_word(&mut words, &mut start);
    words.truncate(words.trim_end().len());
    words
}

/// The plain form of a quote or a minus.
fn quote(c: char) -> char {
    match c {
        '‘' | '’' | '‚' | '‛' | '`' | '´' | 'ʼ' | '‹' | '›' => '\'',
        '“' | '”' | '„' | '‟' | '«' | '»' => '"',
        '−' | '‐' | '‑' => '-',
        c => c,
    }
}

/// Whether a character is part of a word, or shows something as an emoji does.
fn is_of_word(c: char) -> bool {
    !(c.is_whitespace() || is_mark(c) || is_hidden(c) || is_joiner(c))
}

/// Whether a character only separates or ends words. What is missing here counts as part of a word, so
/// that at worst a version too many is kept. Not the signs of money or `%`, which say something.
fn is_mark(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_punctuation()
            && !matches!(c, '$' | '%' | '+' | '<' | '=' | '>' | '#' | '&' | '@');
    }
    matches!(c,
        '¡' | '¿' | '·' | '§' | '¶' | '«' | '»' | '´' | 'ʼ'
        | '\u{2010}'..='\u{2027}'   // Dashes, quotes, dots
        | '\u{2032}'..='\u{205e}'
        | '\u{2212}'
        | '։' | '،' | '؛' | '؟' | '۔' | '।' | '॥' | '።' | '។' | '။'
        | '\u{3001}'..='\u{3003}'   // Of Japanese and Chinese
        | '\u{3008}'..='\u{3011}'
        | '\u{3014}'..='\u{301f}'
        | '・' | '｡' | '｢' | '｣' | '､' | '･'
        | '！' | '（' | '）' | '，' | '－' | '．' | '／' | '：' | '；' | '？' | '［' | '］' | '｛' | '｝' | '～'
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cpu_time::ThreadTime;
    use url::Url;

    use super::*;
    use crate::blocks::{BlockKind, Cell, Inline};

    fn block(kind: BlockKind) -> Block {
        Block { id: 0, kind }
    }

    fn text(text: &str) -> Vec<Inline> {
        vec![Inline::Text(text.into())]
    }

    fn link(to: &str, words: &str) -> Inline {
        Inline::Link {
            url: Url::parse(to).unwrap(),
            text: text(words),
        }
    }

    fn paragraph(words: &str) -> Block {
        block(BlockKind::Paragraph { text: text(words) })
    }

    fn heading(words: &str) -> Block {
        block(BlockKind::Heading {
            level: 2,
            text: text(words),
        })
    }

    fn list(items: &[&str]) -> Block {
        block(BlockKind::List {
            ordered: false,
            items: items.iter().map(|item| vec![paragraph(item)]).collect(),
        })
    }

    fn quote(words: &str) -> Block {
        block(BlockKind::Quote {
            blocks: vec![paragraph(words)],
        })
    }

    fn code(words: &str) -> Block {
        block(BlockKind::Code {
            language: None,
            text: words.into(),
        })
    }

    fn table(cells: &[&str]) -> Block {
        let cell = |words: &&str| Cell {
            header: false,
            text: text(words),
        };
        block(BlockKind::Table {
            rows: vec![cells.iter().map(cell).collect()],
        })
    }

    fn image(src: &str, caption: &str) -> Block {
        block(BlockKind::Image {
            src: Url::parse(src).unwrap(),
            alt: String::new(),
            caption: text(caption),
        })
    }

    /// In both directions, because a site can also take a change back.
    #[track_caller]
    fn check(old: &[Block], new: &[Block], expected: bool) {
        let words = |blocks| Words {
            title: Some("The lamp"),
            blocks,
        };
        assert_eq!(is_new_version(words(old), words(new)), expected);
        assert_eq!(is_new_version(words(new), words(old)), expected, "back");
        assert!(!is_new_version(words(old), words(old)));
    }

    #[track_caller]
    fn check_text(old: &str, new: &str, expected: bool) {
        check(&[paragraph(old)], &[paragraph(new)], expected);
    }

    fn titles(old: Option<&str>, new: Option<&str>) -> bool {
        let blocks = [paragraph("The council voted.")];
        let words = |title| Words {
            title,
            blocks: &blocks,
        };
        is_new_version(words(old), words(new))
    }

    #[test]
    fn spaces_and_quotes_are_no_change() {
        for (old, new) in [
            ("The keeper's lamp.", "The keeper’s  lamp ."),
            ("He said \"yes\".", "He said “yes”."),
            ("He said \"yes\".", "He said «\u{a0}yes\u{a0}»."),
            ("The council voted.", "THE Council\nvoted!"),
            ("The light\u{ad}house.", "The lighthouse."),
            ("The \u{200b}lamp.", "The lamp."),
            ("The lamp—an old one.", "The lamp — an old one."),
            ("¿Volverá?", "Volverá"),
        ] {
            check_text(old, new, false);
        }
        assert!(!titles(Some("The Lamp"), Some("the lamp ")));
    }

    #[test]
    fn a_word_is_a_change() {
        for (old, new) in [
            ("The council voted.", "The council did not vote."),
            ("It costs $5 now.", "It costs €5 now."),
            ("It is -5 degrees.", "It is 5 degrees."),
            ("It grew by 5% then.", "It grew by 5 then."),
            ("now here", "nowhere"),
            ("Año", "Ano"),
            ("🙂", "🙁"),
        ] {
            check_text(old, new, true);
        }
        assert!(titles(Some("The lamp"), Some("The lamps")));
        assert!(titles(None, Some("The lamp")));
        assert!(titles(Some("The lamp"), None));
    }

    /// A style that begins inside a word does not cut it.
    #[test]
    fn styles_are_no_change() {
        let styled = Inline::Strong(vec![Inline::Emphasis(text("Light"))]);
        let rest = Inline::Text("house keepers.".into());
        let styled = block(BlockKind::Paragraph {
            text: vec![styled, rest],
        });
        check(&[styled], &[paragraph("Lighthouse keepers.")], false);
        check(&[heading("The vote")], &[paragraph("The vote")], false);
    }

    #[test]
    fn a_counter_is_no_change() {
        for (old, new) in [
            ("93 points", "94 points"),
            ("Points: 93", "Points: 1,094"),
            (
                "5 min read · 27 December 2026",
                "6 min read · 28 December 2026",
            ),
            ("Updated 14:10", "Updated 15:20 (28/12)"),
        ] {
            check_text(old, new, false);
            let picture = |words| [image("https://a.example/x.png", words)];
            check(&picture(old), &picture(new), false);
        }
        let story = || paragraph("The council voted.");
        check(&[story(), paragraph("93 points")], &[story()], false);
    }

    /// Only a short line can be a counter: some pages never end a paragraph with a mark.
    #[test]
    fn a_long_line_with_a_number_is_no_counter() {
        let long = |n| {
            format!(
                "The council voted on {n} lamps for the old harbour, and the keeper said \
                 afterwards that the light would be back before the winter comes"
            )
        };
        check_text(&long(12), &long(15), true);
    }

    /// A short post may have nothing else.
    #[test]
    fn a_text_of_nothing_else_is_compared() {
        let is_new = |title, old: &[Block], new: &[Block]| {
            let [old, new] = [old, new].map(|blocks| Words { title, blocks });
            is_new_version(old, new)
        };
        let post = |words: &str| [paragraph(words)];
        let (old, new) = (
            post("12 dead in the harbour"),
            post("15 dead in the harbour"),
        );
        assert!(is_new(None, &old, &new));
        assert!(is_new(None, &old, &[]));
        assert!(!is_new(None, &old, &post("12 dead in the  Harbour")));
        assert!(!is_new(Some("The harbour"), &old, &new));
    }

    #[test]
    fn a_line_of_links_is_no_change() {
        let related = |to: &str, words: &str| {
            let text = vec![
                Inline::Strong(vec![link(to, words)]),
                Inline::Text(" | ".into()),
                link(to, "Read more"),
            ];
            block(BlockKind::Paragraph { text })
        };
        let story = || paragraph("The council voted.");
        let with = |line| [story(), line];
        let old = with(related("https://a.example/1", "Another story"));
        check(
            &old,
            &with(related("https://a.example/2", "A third")),
            false,
        );
        check(&old, &[story()], false);
        // With words of its own, the line counts, and a link in it is only its words.
        let sentence = |to: &str, words: &str| {
            let text = vec![Inline::Text("As we wrote in ".into()), link(to, words)];
            block(BlockKind::Paragraph { text })
        };
        let old = [sentence("https://a.example/1", "May")];
        check(&old, &[sentence("https://a.example/2", "May")], false);
        check(&old, &[sentence("https://a.example/1", "June")], true);
    }

    #[test]
    fn a_new_address_of_a_picture_is_no_change() {
        let picture = |src: &str, words: &str| [image(src, words)];
        let old = picture("https://a.example/1.png", "The lamp in May.");
        let moved = picture("https://b.example/2.png", "The lamp in May.");
        check(&old, &moved, false);
        let renamed = picture("https://a.example/1.png", "The lamp in June.");
        check(&old, &renamed, true);
    }

    #[test]
    fn a_number_in_the_title_is_a_change() {
        assert!(titles(Some("12 dead"), Some("15 dead")));
        check(&[heading("12 dead")], &[heading("15 dead")], true);
        check(&[list(&["12 dead"])], &[list(&["15 dead"])], true);
        check(&[table(&["12 dead"])], &[table(&["15 dead"])], true);
        check(&[quote("12 dead")], &[quote("15 dead")], true);
    }

    #[test]
    fn a_number_in_a_sentence_is_a_change() {
        for (old, new) in [
            ("There are 12 dead.", "There are 15 dead."),
            ("“There are 12 dead.”", "“There are 15 dead.”"),
            ("Are there 12?", "Are there 15?"),
            ("死者は12人です。", "死者は15人です。"),
            // Thai ends no sentence with a mark.
            ("มีผู้เสียชีวิต 12 คน", "มีผู้เสียชีวิต 15 คน"),
        ] {
            check_text(old, new, true);
        }
    }

    #[test]
    fn a_removed_paragraph_is_a_change() {
        let [one, two] = ["The council voted.", "The keeper was not asked."].map(paragraph);
        check(&[one.clone(), two.clone()], &[one], true);
        check(&[two], &[], true);
        check(&[list(&["one", "two"])], &[list(&["one"])], true);
        check(&[table(&["one", "two"])], &[table(&["one"])], true);
    }

    #[test]
    fn another_order_of_paragraphs_is_a_change() {
        let [one, two] = ["The council voted.", "The keeper was not asked."].map(paragraph);
        check(&[one.clone(), two.clone()], &[two, one], true);
    }

    #[test]
    fn text_without_spaces_between_words_is_compared() {
        for (text, same, other) in [
            (
                "灯台の光が港に戻る。",
                "灯台の光が 港に\n戻る",
                "灯台の光が港に戻らない。",
            ),
            (
                "港口的灯塔重新亮了起来！",
                "港口的灯塔 重新亮了起来",
                "港口的灯塔没有亮起来！",
            ),
            (
                "ประภาคารกลับมาส่องแสง",
                "ประภาคารกลับมาส่องแสง ",
                "ประภาคารไม่ส่องแสง",
            ),
        ] {
            check_text(text, same, false);
            check_text(text, other, true);
        }
    }

    /// Each mark can matter there.
    #[test]
    fn code_is_compared_with_its_marks() {
        check(
            &[code("if a {\n    b();\n}")],
            &[code("if a {\n\tb();\n}\n")],
            false,
        );
        for other in ["if !a {\n    b();\n}", "if A {\n    b();\n}"] {
            check(&[code("if a {\n    b();\n}")], &[code(other)], true);
        }
    }

    #[test]
    fn a_huge_text_is_read_once() {
        let line = "word ".repeat(1_000_000);
        let long = |end: &str| vec![paragraph(&format!("{line}{end}"))];
        let many = |end: &str| {
            let mut lines = vec![paragraph("words here"); 499_999];
            lines.push(paragraph(end));
            lines
        };
        let rows = |end: &str| vec![code(&format!("{}{end}", "words row\n".repeat(499_999)))];
        for (old, new) in [
            (long("one"), long("two")),
            (many("one"), many("two")),
            (rows("one"), rows("two")),
        ] {
            let words = |blocks| Words {
                title: None,
                blocks,
            };
            let start = ThreadTime::now();
            assert!(is_new_version(words(&old), words(&new)));
            let took = start.elapsed();
            // Less than a second here. Reading it again for each word or line would take hours.
            assert!(took < Duration::from_secs(10), "{took:?}");
        }
    }
}
