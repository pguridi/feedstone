//! What tells a new version of an article from the same one with another counter, and what changed in it.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::mem::take;
use std::ops::Range;
use std::slice::from_ref;

use serde::Serialize;
use unicode_segmentation::UnicodeSegmentation;
use url::Url;

use crate::blocks::{Block, BlockKind, Inline, push_inlines};
use crate::extract::metadata::{is_hidden, is_joiner, same_site};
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
    let counting = |lines| <[Source]>::iter(lines).filter_map(Source::counting_words);
    let every = |lines| <[Source]>::iter(lines).filter_map(Source::words);
    if counting(old_rest).ne(counting(new_rest)) {
        return true;
    }
    let is_all_left_out = counting(&old).chain(counting(&new)).next().is_none();
    is_all_left_out && every(old_rest).ne(every(new_rest))
}

/// The most work of a comparison. A count and not a time, so that every computer gives the same answer.
/// To read both texts once costs none, because that only grows with their length.
pub const MAX_STEPS: u64 = 20_000_000;
/// The most pieces of a comparison.
pub const MAX_PIECES: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Comparison {
    Lines {
        lines: Vec<Line>,
        /// Whether any piece was removed or added. Otherwise at most lines were split or joined, or
        /// have an `OtherChange`.
        has_changed_words: bool,
    },
    /// One can only read each of the two by itself.
    TooDifferent,
}

/// One line of the two texts. A changed one has the words of both.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Line {
    pub kind: LineKind,
    pub pieces: Vec<Piece>,
    /// What else changed in the line.
    pub other: Option<OtherChange>,
}

/// A change that the words do not show. When there are several, the last one of these counts.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum OtherChange {
    /// A row of code begins further left or right. Only when its words are the same.
    Indent,
    /// Something became superscript or subscript, or no longer is: 10² and 102. Only when the words of the
    /// line are the same.
    Script,
    /// A link leads to another site or mail address, also when other words of the line changed. All words of
    /// the link before or after the change have to be among those that stayed, also when they are shown in
    /// a phrase that changed. Otherwise it can be another link, and one sees that. Not for a link that was
    /// only added or removed, and not for another page of the same site, because many addresses only count
    /// who comes.
    LinkSite,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LineKind {
    Title,
    Heading(u8),
    Paragraph,
    Item,
    Quote,
    /// One row of it.
    Code,
    Cell,
    Caption,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Piece {
    pub how: How,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum How {
    Same,
    Removed,
    Added,
}

/// What changed between two texts, by lines, and by words in the lines that are alike.
pub fn compare(old: Words, new: Words) -> Comparison {
    compare_within(old, new, &mut Steps(MAX_STEPS))
}

fn compare_within(old: Words, new: Words, steps: &mut Steps) -> Comparison {
    if [old, new].into_iter().any(has_too_many_signs) {
        return Comparison::TooDifferent;
    }
    let (old, new) = (shown_lines(old), shown_lines(new));
    if old.len().max(new.len()) > MAX_PIECES {
        return Comparison::TooDifferent;
    }
    let Some(hunks) = changed_lines(&old, &new, steps) else {
        return Comparison::TooDifferent;
    };
    let added: usize = hunks.iter().map(|hunk| hunk.new.len()).sum();
    // What is left when each changed line is one piece.
    let Some(mut spare) = MAX_PIECES.checked_sub(old.len() + added) else {
        return Comparison::TooDifferent;
    };

    let mut lines = vec![];
    let mut same = 0;
    let mut next = 0;
    let mut ids = WordIds::new();
    for hunk in hunks.iter().chain([&Hunk::end(old.len(), new.len())]) {
        let unchanged = &new[next..hunk.new.start];
        let weight = weight_of_lines(unchanged);
        same += weight;
        let first = lines.len();
        lines.extend(whole(unchanged, How::Same));
        let before = &old[hunk.old.start - unchanged.len()..hunk.old.start];
        set_other_changes(
            &mut lines[first..],
            &[(How::Same, weight)],
            before,
            unchanged,
        );
        next = hunk.new.end;
        let (old, new) = (&old[hunk.old.clone()], &new[hunk.new.clone()]);
        let (mut old_next, mut new_next) = (0, 0);
        for pair in pairs(old, new, &mut ids, steps) {
            // Lines of one piece become lines of several.
            let count: usize = pair.lines.iter().map(|line| line.pieces.len()).sum();
            let Some(left) = (spare + pair.old.len() + pair.new.len()).checked_sub(count) else {
                continue;
            };
            spare = left;
            same += pair.same;
            lines.extend(whole(&old[old_next..pair.old.start], How::Removed));
            lines.extend(whole(&new[new_next..pair.new.start], How::Added));
            lines.extend(pair.lines);
            (old_next, new_next) = (pair.old.end, pair.new.end);
        }
        lines.extend(whole(&old[old_next..], How::Removed));
        lines.extend(whole(&new[new_next..], How::Added));
    }

    // Of the shorter one, because a text that was cut or continued is still the same.
    match same * 10 < weight_of_lines(&old).min(weight_of_lines(&new)) {
        true => Comparison::TooDifferent,
        false => {
            let has_changed_words = has_changed_words(&lines);
            Comparison::Lines {
                lines,
                has_changed_words,
            }
        }
    }
}

fn has_changed_words(lines: &[Line]) -> bool {
    let mut pieces = lines.iter().flat_map(|line| &line.pieces);
    pieces.any(|piece| piece.how != How::Same)
}

/// The places where the lines differ. `None` without enough steps.
fn changed_lines(old: &[Shown], new: &[Shown], steps: &mut Steps) -> Option<Vec<Hunk>> {
    let mut ids = HashMap::new();
    let [old, new] = [old, new].map(|lines| {
        let ids = lines.iter().map(|line| id_of(&mut ids, line.key()));
        ids.collect::<Vec<_>>()
    });
    hunks(&old, &new, steps)
}

/// How many steps are left.
struct Steps(u64);

impl Steps {
    /// `None` when there are not so many, and then none are taken.
    fn take(&mut self, steps: u64) -> Option<()> {
        self.0 = self.0.checked_sub(steps)?;
        Some(())
    }
}

/// The steps for each byte of a line that is compared by words: to find them, to look them up, and
/// for the memory that they need.
const STEPS_FOR_BYTE: u64 = 8;

/// The longest text between two changes that can become part of them, in characters.
const MAX_BETWEEN: u64 = 12;

/// A line as it is shown, in plain text: see [`clean`].
struct Shown<'a> {
    kind: LineKind,
    text: String,
    /// What it was made of. Empty for a title and code, which have no links and no styles.
    inlines: &'a [Inline],
}

/// The lines of a text that show something, up to one more than can be compared.
fn shown_lines(words: Words) -> Vec<Shown> {
    let lines = lines(words).into_iter().filter_map(Source::shown);
    lines.take(MAX_PIECES + 1).collect()
}

/// The most signs of a text that are written as text, because each becomes eight characters.
const MAX_WRITTEN: usize = 10_000;

/// Leaves out what shows nothing or sets a direction. What [`is_new_version`] counts although nobody sees
/// it is written as text: control characters, and in code each such sign. Only code keeps its spaces.
/// Outside code, the parts of a text weigh as much as the whole: see [`Look`].
fn clean(text: &str, is_code: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for (c, is_written) in signs(text, is_code) {
        if is_written {
            out.push_str(&format!("<U+{:04X}>", u32::from(c)));
        } else if c == '\t' && is_code {
            out.push_str("    ");
        } else if c.is_whitespace() {
            if is_code || !(out.is_empty() || out.ends_with(' ')) {
                out.push(' ');
            }
        } else if !is_hidden(c) {
            out.push(c);
        }
    }
    let is_end = |c| c == ' ' || !is_code && is_joiner(c);
    out.truncate(out.trim_end_matches(is_end).len());
    out
}

/// The characters of a text, each with whether it is written as text.
fn signs(text: &str, is_code: bool) -> impl Iterator<Item = (char, bool)> {
    let mut before = None;
    text.chars().map(move |c| {
        // Emoji and Persian need joiners behind their letters.
        let is_no_letter =
            |c: char| c.is_ascii() || c.is_whitespace() || c.is_control() || shows_nothing(c);
        let is_unseen = is_hidden(c) || is_joiner(c) && before.is_none_or(is_no_letter);
        before = Some(c);
        let is_written = c.is_control() && !c.is_whitespace() || is_code && is_unseen;
        (c, is_written)
    })
}

fn has_too_many_signs(words: Words) -> bool {
    let mut count = 0;
    lines(words).into_iter().any(|line| {
        let (text, is_code) = line.plain();
        let written = signs(&text, is_code).filter(|(_, is_written)| *is_written);
        count += written.take(MAX_WRITTEN + 1).count();
        count > MAX_WRITTEN
    })
}

impl<'a> Shown<'a> {
    /// Only code has one.
    fn indent(&self) -> usize {
        self.text.len() - self.text.trim_start().len()
    }

    /// Two lines with the same key are the same. A heading that became a paragraph is no change. Capitals
    /// and marks are one, unlike in [`is_new_version`]: they are no reason to keep a text, but one can see them.
    fn key(&self) -> Cow<'_, str> {
        match self.kind {
            LineKind::Code => spaced_once(&self.text).into(),
            _ => plain_quotes(&self.text),
        }
    }
}

/// A part of a line with one look.
#[derive(Clone, Copy, Default)]
struct Run {
    weight: u64,
    /// Its place in the links of the look.
    link: Option<usize>,
    script: Script,
    /// The place of its line.
    line: usize,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Script {
    #[default]
    Normal,
    Above,
    Below,
}

struct Link<'a> {
    url: &'a Url,
    /// Whether some of its words were removed or added.
    is_changed: bool,
}

/// How lines look, to walk along them. The same words weigh the same in both texts, so that tells which parts
/// belong together.
#[derive(Default)]
struct Look<'a> {
    runs: Vec<Run>,
    links: Vec<Link<'a>>,
    /// The run that is next.
    at: usize,
}

impl<'a> Look<'a> {
    fn of(lines: &[Shown<'a>]) -> Self {
        let mut look = Self::default();
        for (at, line) in lines.iter().enumerate() {
            let run = Run {
                line: at,
                ..Run::default()
            };
            look.push(line.inlines, run);
            if line.inlines.is_empty() {
                let weight = weight(&line.text);
                look.runs.push(Run { weight, ..run });
            }
        }
        look
    }

    /// Adds the runs of a text that looks like `run`.
    fn push(&mut self, text: &'a [Inline], run: Run) {
        let with = |script| Run { script, ..run };
        for inline in text {
            match inline {
                Inline::Text(text) | Inline::Code(text) => {
                    let weight = weight(&clean(text, false));
                    if weight > 0 {
                        self.runs.push(Run { weight, ..run });
                    }
                }
                Inline::LineBreak => {}
                Inline::Strong(text) | Inline::Emphasis(text) => self.push(text, run),
                Inline::Sup(text) => self.push(text, with(Script::Above)),
                Inline::Sub(text) => self.push(text, with(Script::Below)),
                Inline::Link { url, text } => {
                    let link = Some(self.links.len());
                    self.links.push(Link {
                        url,
                        is_changed: false,
                    });
                    self.push(text, Run { link, ..run });
                }
            }
        }
    }

    /// The weight of the run that is next, and 0 at the end.
    fn next_weight(&self) -> u64 {
        self.runs.get(self.at).map_or(0, |run| run.weight)
    }

    /// Goes on by a part of the run that is next.
    fn take(&mut self, weight: u64) -> Run {
        let run = &mut self.runs[self.at];
        run.weight -= weight;
        self.at += usize::from(run.weight == 0);
        *run
    }

    /// The same, for words that were removed or added.
    fn take_changed(&mut self, weight: u64) {
        if let Some(link) = self.take(weight).link {
            self.links[link].is_changed = true;
        }
    }
}

/// How much stayed, was removed or was added, one after the other.
type Parts = Vec<(How, u64)>;

/// Says in each of the lines what else changed. They were made from all of `old` and `new`, and each has the
/// words of one line of `new`. `parts` tells which words stayed, also where a line shows them in a phrase
/// that changed.
fn set_other_changes(lines: &mut [Line], parts: &[(How, u64)], old: &[Shown], new: &[Shown]) {
    for (line, (old, new)) in lines.iter_mut().zip(old.iter().zip(new)) {
        line.other = (old.indent() != new.indent()).then_some(OtherChange::Indent);
    }
    let (mut old_look, mut new_look) = (Look::of(old), Look::of(new));
    // Links that have words in common, and the line of the new one.
    let mut links = vec![];
    for &(how, mut left) in parts {
        while left > 0 {
            let part = left.min(match how {
                How::Same => old_look.next_weight().min(new_look.next_weight()),
                How::Removed => old_look.next_weight(),
                How::Added => new_look.next_weight(),
            });
            debug_assert!(part > 0, "words weigh more than their lines");
            if part == 0 {
                break;
            }
            left -= part;
            match how {
                How::Removed => old_look.take_changed(part),
                How::Added => new_look.take_changed(part),
                How::Same => {
                    let (old, new) = (old_look.take(part), new_look.take(part));
                    if old.script != new.script {
                        lines[new.line].other = Some(OtherChange::Script);
                    }
                    links.extend(old.link.zip(new.link).map(|link| (link, new.line)));
                }
            }
        }
    }
    debug_assert!(old_look.next_weight() == 0 && new_look.next_weight() == 0);
    for line in &mut *lines {
        if has_changed_words(from_ref(line)) {
            line.other = None;
        }
    }
    // Many runs can be in one link, whose host can be as long as a page.
    links.dedup();
    // Only now, because the words of a link can go on in the next line.
    for ((old, new), at) in links {
        let (old, new) = (&old_look.links[old], &new_look.links[new]);
        if !(old.is_changed && new.is_changed) && leads_elsewhere(old.url, new.url) {
            lines[at].other = Some(OtherChange::LinkSite);
        }
    }
}

fn leads_elsewhere(old: &Url, new: &Url) -> bool {
    // Mail addresses have no site.
    let is_mail = old.scheme() == "mailto";
    !same_site(old, new) || is_mail && !old.path().eq_ignore_ascii_case(new.path())
}

fn whole(lines: &[Shown], how: How) -> impl Iterator<Item = Line> {
    lines.iter().map(move |line| {
        let text = line.text.clone();
        Line {
            kind: line.kind,
            pieces: vec![Piece { how, text }],
            other: None,
        }
    })
}

/// A row of code with one space where it has any.
fn spaced_once(row: &str) -> String {
    row.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A text with one kind of quotes, and without joiners.
fn plain_quotes(text: &str) -> Cow<'_, str> {
    if text.contains(|c| is_joiner(c) || quote(c) != c) {
        let seen = text.chars().filter(|c| !is_joiner(*c));
        seen.map(quote).collect::<String>().into()
    } else {
        text.into()
    }
}

/// How much a text says. By characters, or "the" would say as much as "harbour".
fn weight(text: &str) -> u64 {
    text.chars().map(|c| u64::from(!is_space(c))).sum()
}

/// Whether a character says nothing by itself.
fn is_space(c: char) -> bool {
    c.is_whitespace() || is_joiner(c)
}

fn weight_of_lines(lines: &[Shown]) -> u64 {
    lines.iter().map(|line| weight(&line.text)).sum()
}

/// A number for each text. In the order in which they come, so nothing depends on the table.
fn id_of<K: Eq + Hash>(ids: &mut HashMap<K, u32>, key: K) -> u32 {
    let next = u32::try_from(ids.len()).unwrap_or(u32::MAX);
    *ids.entry(key).or_insert(next)
}

/// The words of a line, each with whether a space before it counts.
type WordIds<'a> = HashMap<(bool, Cow<'a, str>), u32>;

/// A word, number or mark of a line.
#[derive(Clone)]
struct Word<'a> {
    /// With the space before it.
    text: &'a str,
    id: u32,
    weight: u64,
    /// Whether a space belongs before it when it does not begin the line.
    is_spaced: bool,
    /// Whether it is only a sign of a language that puts no spaces between words.
    is_sign: bool,
}

/// The words of a line. Languages without spaces have no known words, so there it is each character with
/// its marks.
fn words<'a>(line: &'a Shown<'_>, ids: &mut WordIds<'a>) -> Vec<Word<'a>> {
    let mut words = vec![];
    let (mut start, mut end) = (0, 0);
    for word in line.text.split_word_bounds() {
        end += word.len();
        // A mark that sits on a space comes as one with it.
        let word = word.trim_start();
        let Some(first) = word.chars().find(|c| !is_space(*c)) else {
            continue;
        };
        let is_sign = is_sign(first);
        let is_spaced = match words.is_empty() {
            // It would have one if something stood before it.
            true => !is_sign,
            // Where `is_new_version` also counts it.
            false => {
                let before = line.text[..start].chars().next_back();
                let is_ignored = is_unspaced(first) || before.is_some_and(is_unspaced);
                end - word.len() > start && (line.kind == LineKind::Code || !is_ignored)
            }
        };
        let key = match line.kind {
            LineKind::Code => word.into(),
            _ => plain_quotes(word),
        };
        words.push(Word {
            text: &line.text[start..end],
            id: id_of(ids, (is_spaced, key)),
            weight: weight(word),
            is_spaced,
            is_sign,
        });
        start = end;
    }
    words
}

/// Whether a character belongs to a language without spaces between words: Japanese and Chinese with their
/// marks, Thai, Lao, Burmese and Khmer.
fn is_sign(c: char) -> bool {
    let is_wide_mark = matches!(c, '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}');
    is_unspaced(c)
        // Wide letters and numbers are words.
        || is_wide_mark && !c.is_alphanumeric()
        || matches!(c, '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}')
}

impl Word<'_> {
    /// The space that is missing when this word began its line and now follows another one.
    fn missing_space(&self) -> &'static str {
        if self.is_spaced && !self.text.starts_with(' ') {
            " "
        } else {
            ""
        }
    }
}

fn weight_of(words: &[Word]) -> u64 {
    words.iter().map(|word| word.weight).sum()
}

/// Whether at least a third is common, of the weight of both together.
fn is_alike(same: u64, both: u64) -> bool {
    same * 6 >= both
}

/// Removed and added lines that are one line which changed. There are several when it was split or joined.
struct Pair {
    old: Range<usize>,
    new: Range<usize>,
    /// The new lines, with the words of both.
    lines: Vec<Line>,
    /// The weight of what stayed.
    same: u64,
}

/// Finds the lines that only changed, in their order, so that they have the most in common. None when
/// that would take too many steps. One after the other, because most can be too much to keep.
fn pairs<'a>(
    old: &'a [Shown<'_>],
    new: &'a [Shown<'_>],
    ids: &mut WordIds<'a>,
    steps: &mut Steps,
) -> impl Iterator<Item = Pair> {
    let bytes: usize = old.iter().chain(new).map(|line| line.text.len()).sum();
    let is_possible =
        !old.is_empty() && !new.is_empty() && steps.take(count(bytes) * STEPS_FOR_BYTE).is_some();
    let [old_words, new_words] = [old, new].map(|lines| {
        let lines = if is_possible { lines } else { &[] };
        let words = lines.iter().map(|line| words(line, ids));
        words.collect::<Vec<_>>()
    });
    let matches = match is_possible {
        true => matches((old, &old_words), (new, &new_words), steps).unwrap_or_default(),
        false => vec![],
    };
    let mut free = (0, 0);
    (0..matches.len()).filter_map(move |at| {
        let (old_at, new_at) = matches[at];
        let next = matches
            .get(at + 1)
            .copied()
            .unwrap_or((old.len(), new.len()));
        let (old_line, new_line) = (&old_words[old_at], &new_words[new_at]);
        let new_lines = split_lines(old_line, (new, &new_words), new_at, free.1..next.1, steps);
        let old_lines = match new_lines.len() {
            1 => split_lines(new_line, (old, &old_words), old_at, free.0..next.0, steps),
            _ => old_at..old_at + 1,
        };
        let (old_both, new_both) = (&old_words[old_lines.clone()], &new_words[new_lines.clone()]);
        let (pieces, parts, same) = pieces(old_both, new_both, steps)?;
        free = (old_lines.end, new_lines.end);
        let kind = new[new_at].kind;
        let lines = pieces.into_iter().map(|pieces| Line {
            kind,
            pieces,
            other: None,
        });
        let mut lines: Vec<_> = lines.collect();
        let (old, new) = (&old[old_lines.clone()], &new[new_lines.clone()]);
        set_other_changes(&mut lines, &parts, old, new);
        Some(Pair {
            old: old_lines,
            new: new_lines,
            lines,
            same,
        })
    })
}

fn joined<'b, 'a>(lines: &'b [Vec<Word<'a>>]) -> Cow<'b, [Word<'a>]> {
    match lines {
        [line] => line.into(),
        lines => lines.concat().into(),
    }
}

/// The lines around `at` that `one` was split into: those beside it that are mostly in what is left of
/// `one`. Only `at` for a title, a heading, a cell and code, where each line stands for itself.
fn split_lines(
    one: &[Word],
    (lines, words): Texts,
    at: usize,
    free: Range<usize>,
    steps: &mut Steps,
) -> Range<usize> {
    let (mut start, mut end) = (at, at + 1);
    let kind = lines[at].kind;
    let can_split = matches!(kind, LineKind::Paragraph | LineKind::Item | LineKind::Quote);
    let has_beside = start > free.start || end < free.end;
    if !(can_split && has_beside && steps.take(count(one.len() + words[at].len())).is_some()) {
        return start..end;
    }
    // How often each word is left. Below zero when the lines have it more often than `one`.
    let mut rest: HashMap<u32, i64> = HashMap::new();
    for word in one {
        *rest.entry(word.id).or_default() += 1;
    }
    for word in &words[at] {
        *rest.entry(word.id).or_default() -= 1;
    }
    let mut is_part = |at: usize| {
        let words = &words[at];
        if lines[at].kind != kind || steps.take(count(words.len())).is_none() {
            return false;
        }
        let mut same = 0;
        for word in words {
            let left = rest.entry(word.id).or_default();
            *left -= 1;
            same += if *left >= 0 { word.weight } else { 0 };
        }
        let is_part = same * 2 > weight_of(words);
        if !is_part {
            for word in words {
                *rest.entry(word.id).or_default() += 1;
            }
        }
        is_part
    };
    while end < free.end && is_part(end) {
        end += 1;
    }
    while start > free.start && is_part(start - 1) {
        start -= 1;
    }
    start..end
}

/// Lines and the words of each.
type Texts<'a> = (&'a [Shown<'a>], &'a [Vec<Word<'a>>]);

/// Which lines have the most in common, both in their order. `None` without enough steps.
fn matches(
    (old, old_words): Texts,
    (new, new_words): Texts,
    steps: &mut Steps,
) -> Option<Vec<(usize, usize)>> {
    let [old_bags, new_bags] = [old_words, new_words].map(|lines| {
        let bags = lines.iter().map(|words| bag(words));
        bags.collect::<Vec<_>>()
    });
    // Known before, so that nothing is spent on what cannot be finished.
    let size = |bags: &[Vec<_>]| bags.iter().map(|bag| count(bag.len()) + 1).sum::<u64>();
    let by_old = size(&old_bags).saturating_mul(count(new.len()));
    let by_new = size(&new_bags).saturating_mul(count(old.len()));
    steps.take(by_old.saturating_add(by_new))?;

    // The most that the lines before two places can have in common, and how it came to that.
    let mut best = vec![0; new.len() + 1];
    let mut ways = Vec::with_capacity(old.len() * new.len());
    for (line, bag) in old.iter().zip(&old_bags) {
        let mut before = 0;
        for (at, (other, other_bag)) in new.iter().zip(&new_bags).enumerate() {
            let is_same_kind = line.kind == other.kind;
            let common = if is_same_kind {
                common(bag, other_bag)
            } else {
                0
            };
            let above = best[at + 1];
            let paired = before + common;
            before = above;
            let (way, most) = if common > 0 && paired >= above.max(best[at]) {
                (Way::Paired, paired)
            } else if above >= best[at] {
                (Way::OldAlone, above)
            } else {
                (Way::NewAlone, best[at])
            };
            best[at + 1] = most;
            ways.push(way);
        }
    }
    let (mut old_at, mut new_at) = (old.len(), new.len());
    let mut matches = vec![];
    while old_at > 0 && new_at > 0 {
        let way = ways[(old_at - 1) * new.len() + new_at - 1];
        old_at -= usize::from(way != Way::NewAlone);
        new_at -= usize::from(way != Way::OldAlone);
        if way == Way::Paired {
            matches.push((old_at, new_at));
        }
    }
    matches.reverse();
    Some(matches)
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Paired,
    OldAlone,
    NewAlone,
}

fn count(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}

/// The words of a line without their order, each with its weight. Signs count in twos, because any two
/// texts share most of them.
fn bag(words: &[Word]) -> Vec<(u64, u64)> {
    let mut before = None;
    let mut bag: Vec<_> = words
        .iter()
        .map(|word| {
            let id = u64::from(word.id);
            let sign = word.is_sign.then_some(id + 1);
            let pair = sign.and(before).unwrap_or(0);
            before = sign;
            (pair << 32 | id, word.weight)
        })
        .collect();
    bag.sort_unstable();
    bag
}

/// The weight of what two bags share, or 0 when that is less than a third.
fn common(old: &[(u64, u64)], new: &[(u64, u64)]) -> u64 {
    let all: u64 = old.iter().chain(new).map(|(_, weight)| weight).sum();
    let (mut old_at, mut new_at, mut same) = (0, 0, 0);
    while let (Some(old), Some(new)) = (old.get(old_at), new.get(new_at)) {
        let order = old.cmp(new);
        old_at += usize::from(order.is_le());
        new_at += usize::from(order.is_ge());
        if order.is_eq() {
            same += old.1;
        }
    }
    if is_alike(same, all) { same } else { 0 }
}

/// The new lines with the words of both, the parts they are made of, and the weight of what they share. `None`
/// without enough steps, or when only some small words here and there are common.
fn pieces(
    old: &[Vec<Word>],
    new: &[Vec<Word>],
    steps: &mut Steps,
) -> Option<(Vec<Vec<Piece>>, Parts, u64)> {
    let ends = new.iter().scan(0, |end, line| {
        *end += line.len();
        Some(*end)
    });
    // Where the second line begins, and those after it.
    let mut starts = ends.take(new.len() - 1).peekable();
    let (old, new) = (&*joined(old), &*joined(new));
    let [old_ids, new_ids] =
        [old, new].map(|words| words.iter().map(|word| word.id).collect::<Vec<_>>());
    let mut hunks = hunks(&old_ids, &new_ids, steps)?;
    begin_at_sentences(&mut hunks, old, new);
    // Before phrases are joined, or a link between two changes would count as changed.
    let parts = parts(&hunks, old, new);
    let hunks = join_phrases(hunks, old, new);

    let mut lines = vec![];
    let mut pieces: Vec<Piece> = vec![];
    let mut place = 0;
    let mut push = |how, words: &[Word]| {
        for word in words {
            if how != How::Removed {
                if starts.next_if_eq(&place).is_some() {
                    lines.push(take(&mut pieces));
                }
                place += 1;
            }
            let space = if pieces.is_empty() {
                ""
            } else {
                word.missing_space()
            };
            match pieces.last_mut() {
                Some(last) if last.how == how => last.text.extend([space, word.text]),
                _ => pieces.push(Piece {
                    how,
                    text: [space, word.text].concat(),
                }),
            }
        }
    };
    let mut same = 0;
    let mut next = 0;
    for hunk in hunks.iter().chain([&Hunk::end(old.len(), new.len())]) {
        let unchanged = &new[next..hunk.new.start];
        same += weight_of(unchanged);
        push(How::Same, unchanged);
        push(How::Removed, &old[hunk.old.clone()]);
        push(How::Added, &new[hunk.new.clone()]);
        next = hunk.new.end;
    }
    lines.push(pieces);
    is_alike(same, weight_of(old) + weight_of(new)).then_some((lines, parts, same))
}

fn parts(hunks: &[Hunk], old: &[Word], new: &[Word]) -> Parts {
    let mut parts = vec![];
    let mut next = 0;
    for hunk in hunks.iter().chain([&Hunk::end(old.len(), new.len())]) {
        parts.extend([
            (How::Same, weight_of(&new[next..hunk.new.start])),
            (How::Removed, weight_of(&old[hunk.old.clone()])),
            (How::Added, weight_of(&new[hunk.new.clone()])),
        ]);
        next = hunk.new.end;
    }
    parts
}

/// A new sentence often begins as the next one does. Then "The mayor left. The" could be shown as new just
/// as well as the whole sentence, so this moves such a change to where a sentence begins.
fn begin_at_sentences(hunks: &mut [Hunk], old: &[Word], new: &[Word]) {
    let mut old_before = 0;
    for at in 0..hunks.len() {
        let after = hunks.get(at + 1).map_or(old.len(), |next| next.old.start);
        let hunk = &mut hunks[at];
        let is_added = hunk.old.is_empty();
        if is_added || hunk.new.is_empty() {
            let (words, range) = if is_added {
                (new, &hunk.new)
            } else {
                (old, &hunk.old)
            };
            let (start, end) = (range.start, range.end);
            let most_back = hunk.old.start - old_before;
            let most_on = after - hunk.old.end;
            let back =
                (0..most_back).take_while(|by| words[start - 1 - by].id == words[end - 1 - by].id);
            let on = (0..most_on).take_while(|by| words[start + by].id == words[end + by].id);
            let (first, last) = (start - back.count(), start + on.count());
            let is_begin = |at: &usize| *at == 0 || ends_sentence(&words[..*at]);
            if let Some(to) = (first..=last).find(is_begin) {
                let shift = |at: usize| at + to - start;
                *hunk = Hunk {
                    old: shift(hunk.old.start)..shift(hunk.old.end),
                    new: shift(hunk.new.start)..shift(hunk.new.end),
                };
            }
        }
        old_before = hunk.old.end;
    }
}

/// Whether a sentence ends after these words, also with a quote or a bracket behind its last mark. Only
/// a few marks are looked at, because a text can have a million of them.
fn ends_sentence(words: &[Word]) -> bool {
    let marks = words.iter().rev().take(3);
    let mut marks = marks.take_while(|word| !word.text.contains(char::is_alphanumeric));
    marks.any(|word| word.text.ends_with(is_end))
}

/// Makes one change of two in a sentence with only a small word between them, so that a phrase reads as one.
fn join_phrases(hunks: Vec<Hunk>, old: &[Word], new: &[Word]) -> Vec<Hunk> {
    let size =
        |hunk: &Hunk| weight_of(&old[hunk.old.clone()]).max(weight_of(&new[hunk.new.clone()]));
    let mut joined: Vec<(Hunk, u64)> = vec![];
    for hunk in hunks {
        let hunk_size = size(&hunk);
        if let Some((last, last_size)) = joined.last_mut() {
            let between = &new[last.new.end..hunk.new.start];
            let is_phrase = !between.iter().any(|word| word.text.ends_with(is_end));
            let between = weight_of(between);
            if is_phrase && between <= hunk_size.min(*last_size).min(MAX_BETWEEN) {
                last.old.end = hunk.old.end;
                last.new.end = hunk.new.end;
                *last_size += between + hunk_size;
                continue;
            }
        }
        joined.push((hunk, hunk_size));
    }
    joined.into_iter().map(|(hunk, _)| hunk).collect()
}

/// A place where two rows differ. Between two of them, both are the same.
struct Hunk {
    old: Range<usize>,
    new: Range<usize>,
}

impl Hunk {
    /// An empty one after two rows of these lengths.
    fn end(old: usize, new: usize) -> Self {
        Self {
            old: old..old,
            new: new..new,
        }
    }
}

/// Where two rows differ, with as much in common as possible. `None` without enough steps.
fn hunks(old: &[u32], new: &[u32], steps: &mut Steps) -> Option<Vec<Hunk>> {
    // What only one of them has cannot be common.
    let known = |row: &[u32], other: &[u32]| {
        let other: HashSet<_> = other.iter().copied().collect();
        let known = (0..row.len()).filter(|at| other.contains(&row[*at]));
        known.collect::<Vec<_>>()
    };
    let (old_known, new_known) = (known(old, new), known(new, old));
    let pick = |row: &[u32], known: &[usize]| known.iter().map(|at| row[*at]).collect::<Vec<_>>();
    let (old_ids, new_ids) = (pick(old, &old_known), pick(new, &new_known));
    let mut search = Search {
        old: &old_ids,
        new: &new_ids,
        steps,
        forward: Reached::default(),
        backward: Reached::default(),
        common: vec![],
    };
    search.run(0..old_ids.len(), 0..new_ids.len())?;

    let mut hunks = vec![];
    let (mut old_next, mut new_next) = (0, 0);
    let places = search
        .common
        .iter()
        .map(|(at, other)| (old_known[*at], new_known[*other]));
    for (old_at, new_at) in places.chain([(old.len(), new.len())]) {
        if old_at > old_next || new_at > new_next {
            hunks.push(Hunk {
                old: old_next..old_at,
                new: new_next..new_at,
            });
        }
        (old_next, new_next) = (old_at + 1, new_at + 1);
    }
    Some(hunks)
}

/// The method of Myers, "An O(ND) Difference Algorithm and Its Variations" (1986), in the form that needs
/// little memory: it searches from both ends, and does the same with the two parts around the middle.
struct Search<'a> {
    old: &'a [u32],
    new: &'a [u32],
    steps: &'a mut Steps,
    forward: Reached,
    backward: Reached,
    /// The places in both rows that are common, in order.
    common: Vec<(usize, usize)>,
}

/// How far in the old row one gets with a number of changes, for each difference between the places in the
/// new and the old one. As large as the search went, which the steps limit.
#[derive(Default)]
struct Reached {
    /// For 0, 1, 2 and so on.
    up: Vec<Option<usize>>,
    /// For -1, -2 and so on.
    down: Vec<Option<usize>>,
}

impl Reached {
    fn at(&mut self, diagonal: isize) -> &mut Option<usize> {
        let (row, at) = match usize::try_from(diagonal) {
            Ok(at) => (&mut self.up, at),
            Err(_) => (&mut self.down, diagonal.unsigned_abs() - 1),
        };
        if row.len() <= at {
            row.resize(at + 1, None);
        }
        &mut row[at]
    }

    fn clear(&mut self) {
        self.up.clear();
        self.down.clear();
    }
}

impl Search<'_> {
    /// Finds what is common to two parts. It calls itself for halves of the changes, so never deeply.
    fn run(&mut self, mut old: Range<usize>, mut new: Range<usize>) -> Option<()> {
        while !old.is_empty() && !new.is_empty() && self.old[old.start] == self.new[new.start] {
            self.common.push((old.start, new.start));
            (old.start, new.start) = (old.start + 1, new.start + 1);
        }
        let mut end = 0;
        while end < old.len().min(new.len())
            && self.old[old.end - 1 - end] == self.new[new.end - 1 - end]
        {
            end += 1;
        }
        self.steps.take(count(end) + 1)?;
        (old.end, new.end) = (old.end - end, new.end - end);
        if !old.is_empty() && !new.is_empty() {
            let (middle_old, middle_new) = self.middle(&old, &new)?;
            self.run(old.start..middle_old.start, new.start..middle_new.start)?;
            self.common
                .extend(middle_old.clone().zip(middle_new.clone()));
            self.run(middle_old.end..old.end, middle_new.end..new.end)?;
        }
        self.common.extend((old.end..old.end + end).zip(new.end..));
        Some(())
    }

    /// The common part, perhaps an empty one, in the middle of a shortest way through both.
    fn middle(
        &mut self,
        old: &Range<usize>,
        new: &Range<usize>,
    ) -> Option<(Range<usize>, Range<usize>)> {
        let (old_len, new_len) = (old.len().cast_signed(), new.len().cast_signed());
        let delta = old_len - new_len;
        let is_odd = delta % 2 != 0;
        self.forward.clear();
        self.backward.clear();
        *self.forward.at(1) = Some(0);
        *self.backward.at(1) = Some(0);
        for changes in 0.. {
            // Beyond these, one of the rows has ended.
            let lowest = -changes + 2 * (changes - new_len).max(0);
            let highest = changes - 2 * (changes - old_len).max(0);
            for is_forward in [true, false] {
                for diagonal in (lowest..=highest).step_by(2) {
                    self.steps.take(1)?;
                    let (this, other) = match is_forward {
                        true => (&mut self.forward, &mut self.backward),
                        false => (&mut self.backward, &mut self.forward),
                    };
                    let place = |at: usize| usize::try_from(at.cast_signed() - diagonal).ok();
                    let removed = this
                        .at(diagonal - 1)
                        .map(|at| at + 1)
                        .filter(|at| *at <= old.len());
                    let added = this
                        .at(diagonal + 1)
                        .filter(|at| place(*at).is_some_and(|at| at <= new.len()));
                    let Some(start) = removed.max(added) else {
                        *this.at(diagonal) = None;
                        continue;
                    };
                    let new_start = place(start)?;
                    let is_same = |by: &usize| match is_forward {
                        true => {
                            self.old[old.start + start + by] == self.new[new.start + new_start + by]
                        }
                        false => {
                            self.old[old.end - 1 - start - by]
                                == self.new[new.end - 1 - new_start - by]
                        }
                    };
                    let room = (old.len() - start).min(new.len() - new_start);
                    let same = (0..room).take_while(is_same).count();
                    self.steps.take(count(same))?;
                    *this.at(diagonal) = Some(start + same);

                    let across = delta - diagonal;
                    let reach = changes - isize::from(is_forward);
                    let meets = is_odd == is_forward
                        && across.abs() <= reach
                        && other
                            .at(across)
                            .is_some_and(|at| at + start + same >= old.len());
                    if meets {
                        let part = |row: &Range<usize>, start: usize| match is_forward {
                            true => row.start + start..row.start + start + same,
                            false => row.end - start - same..row.end - start,
                        };
                        return Some((part(old, start), part(new, new_start)));
                    }
                }
            }
        }
        None
    }
}

/// One line of an article: a title, paragraph, heading, list item, caption, cell or row of code.
#[derive(PartialEq)]
struct Source<'a> {
    text: Text<'a>,
    kind: LineKind,
    /// Whether it is a paragraph or caption by itself, which a site also uses for dates and counters.
    can_count: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Text<'a> {
    Title(&'a str),
    Inlines(&'a [Inline]),
    Code(&'a str),
}

fn lines<'a>(words: Words<'a>) -> Vec<Source<'a>> {
    let mut lines = vec![];
    lines.extend(words.title.map(|title| Source {
        text: Text::Title(title),
        kind: LineKind::Title,
        can_count: false,
    }));
    push_lines(words.blocks, LineKind::Paragraph, &mut lines);
    lines
}

/// `kind` is that of the paragraphs, which a list or a quote around them gives.
fn push_lines<'a>(blocks: &'a [Block], kind: LineKind, lines: &mut Vec<Source<'a>>) {
    for block in blocks {
        let mut push = |text, kind, can_count| {
            let text = Text::Inlines(text);
            lines.push(Source {
                text,
                kind,
                can_count,
            });
        };
        match &block.kind {
            BlockKind::Paragraph { text } => push(text, kind, kind == LineKind::Paragraph),
            BlockKind::Image { caption, .. } => push(caption, LineKind::Caption, true),
            BlockKind::Heading { level, text } => push(text, LineKind::Heading(*level), false),
            BlockKind::Table { rows } => {
                rows.iter()
                    .flatten()
                    .for_each(|cell| push(&cell.text, LineKind::Cell, false));
            }
            BlockKind::Code { text, .. } => lines.extend(
                text.lines()
                    .filter(|row| !row.trim().is_empty())
                    .map(|row| Source {
                        text: Text::Code(row),
                        kind: LineKind::Code,
                        can_count: false,
                    }),
            ),
            BlockKind::List { items, .. } => {
                items
                    .iter()
                    .for_each(|item| push_lines(item, LineKind::Item, lines));
            }
            BlockKind::Quote { blocks } => push_lines(blocks, LineKind::Quote, lines),
            BlockKind::Collapsible { summary, blocks } => {
                push(summary, kind, false);
                push_lines(blocks, kind, lines);
            }
            BlockKind::Divider | BlockKind::Video { .. } | BlockKind::Audio { .. } => {}
        }
    }
}

impl<'a> Source<'a> {
    /// As it is shown in a comparison. `None` without anything to see.
    fn shown(self) -> Option<Shown<'a>> {
        let (text, is_code) = self.plain();
        let text = clean(&text, is_code);
        let inlines = match self.text {
            Text::Inlines(text) => text,
            Text::Title(_) | Text::Code(_) => &[],
        };
        let kind = self.kind;
        text.contains(|c| !is_space(c)).then_some(Shown {
            kind,
            text,
            inlines,
        })
    }

    /// Its text as it came, and whether it is code.
    fn plain(&self) -> (Cow<'a, str>, bool) {
        match self.text {
            Text::Title(title) => (title.into(), false),
            Text::Inlines(text) => (readable(text).into(), false),
            Text::Code(row) => (row.into(), true),
        }
    }

    /// Its words as they are compared, with a space between them. `None` without any.
    fn words(&self) -> Option<String> {
        let words = match self.text {
            Text::Title(title) => normal(title),
            Text::Inlines(text) => normal(&readable(text)),
            // Each mark can matter there.
            Text::Code(row) => spaced_once(row),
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
    let end = line.trim_end_matches(|c: char| !c.is_alphanumeric()).len();
    line.trim().chars().nth(MAX_COUNTER).is_none()
        && line.contains(char::is_numeric)
        && !line.contains(has_no_ends)
        && !line[end..].contains(is_end)
}

/// Whether a character ends a sentence, also in Armenian, Ethiopic, Khmer and Burmese.
fn is_end(c: char) -> bool {
    ENDS.contains(&c) || matches!(c, '…' | '։' | '።' | '។' | '။')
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
    // The signs that show nothing do not come between a minus and its number.
    let shown = |c: &char| c.is_ascii() || !shows_nothing(*c);
    let mut letters = text.chars().filter(shown).peekable();
    while let Some(c) = letters.next() {
        // Most of a text, and the rest takes longer.
        if c.is_ascii_alphanumeric() {
            words.push(c.to_ascii_lowercase());
        } else if c.is_whitespace() || matches!(c, '—' | '–' | '…') {
            end_word(&mut words, &mut start);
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

fn shows_nothing(c: char) -> bool {
    is_hidden(c) || is_joiner(c)
}

/// Whether a character is part of a word, or shows something as an emoji does.
fn is_of_word(c: char) -> bool {
    !(c.is_whitespace() || is_mark(c) || shows_nothing(c))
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

    fn styled(text: Vec<Inline>) -> Block {
        block(BlockKind::Paragraph { text })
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
    fn heavy_a_huge_text_is_read_once() {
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

    fn untitled(blocks: &[Block]) -> Words<'_> {
        Words {
            title: None,
            blocks,
        }
    }

    fn compared(old: &[Block], new: &[Block]) -> Comparison {
        compare(untitled(old), untitled(new))
    }

    /// A comparison as one can read it: `[-removed-]`, `{+added+}`, and a sign for the kind of line.
    fn read(comparison: &Comparison) -> Vec<String> {
        let Comparison::Lines { lines, .. } = comparison else {
            return vec!["too different".into()];
        };
        let line = |line: &Line| {
            let mut text = match line.kind {
                LineKind::Title => "= ".to_string(),
                LineKind::Heading(level) => "#".repeat(level.into()) + " ",
                LineKind::Paragraph => String::new(),
                LineKind::Item => "* ".into(),
                LineKind::Quote => "> ".into(),
                LineKind::Code => "` ".into(),
                LineKind::Cell => "| ".into(),
                LineKind::Caption => "~ ".into(),
            };
            for piece in &line.pieces {
                text += &match piece.how {
                    How::Same => piece.text.clone(),
                    How::Removed => format!("[-{}-]", piece.text),
                    How::Added => format!("{{+{}+}}", piece.text),
                };
            }
            if let Some(other) = line.other {
                text += &format!(" ({other:?})");
            }
            text
        };
        lines.iter().map(line).collect()
    }

    #[track_caller]
    fn check_read(old: &[Block], new: &[Block], expected: &[&str]) {
        assert_eq!(read(&compared(old, new)), expected);
    }

    /// The text of one side: of all pieces but those that are `without`.
    fn side(comparison: &Comparison, without: How) -> Vec<String> {
        let Comparison::Lines { lines, .. } = comparison else {
            panic!("too different");
        };
        let text = |line: &Line| {
            let pieces = line.pieces.iter().filter(|piece| piece.how != without);
            let text: String = pieces.map(|piece| piece.text.as_str()).collect();
            text.trim_start().to_string()
        };
        lines
            .iter()
            .map(text)
            .filter(|text| !text.is_empty())
            .collect()
    }

    /// Numbers that look random and are the same on each run.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(self.0 >> 33).unwrap() % sides
        }

        fn shuffle<T>(&mut self, all: &mut [T]) {
            for at in (1..all.len()).rev() {
                all.swap(at, self.roll(at + 1));
            }
        }
    }

    /// The most that two rows have in common, in the slow way that is surely right.
    fn longest_common(a: &[u32], b: &[u32]) -> usize {
        let mut row = vec![0; b.len() + 1];
        for x in a {
            let mut before = 0;
            for (at, y) in b.iter().enumerate() {
                let above = row[at + 1];
                row[at + 1] = if x == y {
                    before + 1
                } else {
                    above.max(row[at])
                };
                before = above;
            }
        }
        row[b.len()]
    }

    #[test]
    fn equals_the_exact_method() {
        let mut dice = Dice(7);
        for _ in 0..3_000 {
            let letters = 1 + dice.roll(12);
            let [a, b] = [(); 2].map(|()| {
                let length = dice.roll(40);
                let row = (0..length).map(|_| u32::try_from(dice.roll(letters)).unwrap());
                row.collect::<Vec<_>>()
            });
            let hunks = hunks(&a, &b, &mut Steps(MAX_STEPS)).expect("enough steps");
            let (mut old, mut new, mut common) = (0, 0, 0);
            for hunk in hunks.iter().chain([&Hunk {
                old: a.len()..a.len(),
                new: b.len()..b.len(),
            }]) {
                assert_eq!(
                    a[old..hunk.old.start],
                    b[new..hunk.new.start],
                    "{a:?} {b:?}"
                );
                common += hunk.old.start - old;
                (old, new) = (hunk.old.end, hunk.new.end);
            }
            assert_eq!(common, longest_common(&a, &b), "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_changed_word_is_found_in_its_paragraph() {
        let same = || paragraph("The keeper was not asked.");
        check_read(
            &[
                same(),
                paragraph("The fire killed 12 people in Valparaíso, officials said."),
                same(),
            ],
            &[
                same(),
                paragraph("The fire killed 15 people in Valparaíso, officials said."),
                same(),
            ],
            &[
                "The keeper was not asked.",
                "The fire killed[- 12-]{+ 15+} people in Valparaíso, officials said.",
                "The keeper was not asked.",
            ],
        );
    }

    #[test]
    fn a_softened_sentence_shows_the_new_words() {
        for (old, new, expected) in [
            (
                "El ministro mintió al Congreso sobre el contrato.",
                "El ministro habría dado datos inexactos al Congreso sobre el contrato.",
                "El ministro[- mintió-]{+ habría dado datos inexactos+} al Congreso sobre el contrato.",
            ),
            (
                "O governo vai fechar a escola da vila em março.",
                "O governo pode fechar a escola da vila em abril, segundo fontes.",
                "O governo[- vai-]{+ pode+} fechar a escola da vila em[- março-]{+ abril, segundo fontes+}.",
            ),
            (
                "¿Volverá la luz al faro? ¡Nadie lo sabe!",
                "¿Volverá la luz al puerto? ¡Nadie lo sabe!",
                "¿Volverá la luz al[- faro-]{+ puerto+}? ¡Nadie lo sabe!",
            ),
            // Without its first word, the rest keeps its space.
            (
                "At least 12 people died there.",
                "12 people died there.",
                "[-At least-] 12 people died there.",
            ),
            (
                "Two people died there.",
                "Ten people died there.",
                "[-Two-]{+ Ten+} people died there.",
            ),
        ] {
            check_read(&[paragraph(old)], &[paragraph(new)], &[expected]);
        }
    }

    /// The new sentence begins as the next one does.
    #[test]
    fn a_new_sentence_is_shown_as_one() {
        check_read(
            &[paragraph("The council voted. The keeper was not asked.")],
            &[paragraph(
                "The council voted. The mayor stayed away. The keeper was not asked.",
            )],
            &["The council voted.{+ The mayor stayed away.+} The keeper was not asked."],
        );
    }

    #[test]
    fn a_sentence_can_end_in_quotes() {
        check_read(
            &[paragraph("The mayor said “no.” The keeper was not asked.")],
            &[paragraph(
                "The mayor said “no.” The council left. The keeper was not asked.",
            )],
            &["The mayor said “no.”{+ The council left.+} The keeper was not asked."],
        );
    }

    #[test]
    fn a_changed_phrase_reads_as_one() {
        check_read(
            &[paragraph(
                "The mayor praised the big lamp of the old harbour on Monday.",
            )],
            &[paragraph(
                "The mayor praised the red boat of the new bridge on Monday.",
            )],
            &[
                "The mayor praised the[- big lamp of the old harbour-]{+ red boat of the new bridge+} on Monday.",
            ],
        );
    }

    /// Two sentences that changed stay two changes.
    #[test]
    fn a_phrase_ends_with_its_sentence() {
        check_read(
            &[paragraph(
                "Vão fechar a escola da vila em março. Os pais não foram ouvidos.",
            )],
            &[paragraph(
                "Vão fechar a escola da vila até abril. Os pais serão ouvidos em janeiro.",
            )],
            &[
                "Vão fechar a escola da vila[- em março-]{+ até abril+}. Os pais[- não foram ouvidos-]{+ serão ouvidos em janeiro+}.",
            ],
        );
    }

    #[test]
    fn a_removed_paragraph_and_a_renamed_heading_are_shown_whole() {
        let [one, two, three] = [
            "The council voted.",
            "The mayor owns shares in the firm.",
            "The keeper was not asked.",
        ]
        .map(paragraph);
        check_read(
            &[heading("Who is to blame"), one.clone(), two, three.clone()],
            &[heading("What we know"), one, three],
            &[
                "## [-Who is to blame-]",
                "## {+What we know+}",
                "The council voted.",
                "[-The mayor owns shares in the firm.-]",
                "The keeper was not asked.",
            ],
        );
    }

    #[test]
    fn a_moved_paragraph_is_removed_and_added() {
        let [one, two, three] = ["Flour, 500 g", "Water, 350 ml", "Salt, 10 g"];
        check_read(
            &[list(&[one, two, three])],
            &[list(&[three, one, two])],
            &[
                "* {+Salt, 10 g+}",
                "* Flour, 500 g",
                "* Water, 350 ml",
                "* [-Salt, 10 g-]",
            ],
        );
    }

    #[test]
    fn lines_of_other_kinds_are_not_paired() {
        let same = || paragraph("The keeper was not asked.");
        check_read(
            &[same(), quote("The lamp of the harbour is old.")],
            &[same(), paragraph("The lamp of the harbour is new.")],
            &[
                "The keeper was not asked.",
                "> [-The lamp of the harbour is old.-]",
                "{+The lamp of the harbour is new.+}",
            ],
        );
        // Without a change of words, only the look changed.
        check_read(
            &[heading("The vote")],
            &[paragraph("The vote")],
            &["The vote"],
        );
    }

    #[test]
    fn each_line_has_its_kind() {
        let blocks = [
            heading("Heading"),
            paragraph("Paragraph"),
            list(&["Item"]),
            quote("Quote"),
            code("if a {\n\tb();\n}"),
            table(&["Cell"]),
            image("https://a.example/x.png", "Caption"),
        ];
        let words = Words {
            title: Some("Title"),
            blocks: &blocks,
        };
        assert_eq!(
            read(&compare(words, words)),
            [
                "= Title",
                "## Heading",
                "Paragraph",
                "* Item",
                "> Quote",
                "` if a {",
                "`     b();",
                "` }",
                "| Cell",
                "~ Caption",
            ]
        );
    }

    #[test]
    fn code_shows_each_sign() {
        check_read(
            &[code("let limit = 10;\nif ready {\n    go(limit);\n}")],
            &[code("let limit = 100;\nif !ready {\n\tgo(limit);\n}")],
            &[
                "` let limit =[- 10-]{+ 100+};",
                "` if[- ready-]{+ !ready+} {",
                "`     go(limit);",
                "` }",
            ],
        );
    }

    #[test]
    fn languages_without_spaces_and_from_the_right_can_be_read() {
        for (old, new, expected) in [
            (
                "地震による死者は12人です。",
                "地震による死者は15人です。",
                "地震による死者は[-12-]{+15+}人です。",
            ),
            (
                "市长昨天承认收了钱。",
                "市长昨天否认收了钱。",
                "市长昨天[-承-]{+否+}认收了钱。",
            ),
            (
                "死者は12人です。",
                "昨日、死者は12人です。",
                "{+昨日、+}死者は12人です。",
            ),
            (
                "قال الوزير إن 12 شخصا قتلوا في الحريق.",
                "قال الوزير إن 15 شخصا قتلوا في الحريق.",
                "قال الوزير إن[- 12-]{+ 15+} شخصا قتلوا في الحريق.",
            ),
            (
                "มีผู้เสียชีวิต 12 คนในเหตุไฟไหม้",
                "มีผู้เสียชีวิต 15 คนในเหตุไฟไหม้",
                "มีผู้เสียชีวิต[- 12-]{+ 15+} คนในเหตุไฟไหม้",
            ),
        ] {
            check_read(&[paragraph(old)], &[paragraph(new)], &[expected]);
        }
        // Texts about something else share many letters. They are not cut into them.
        for (old, new) in [
            (
                "ประภาคารกลับมาส่องแสงอีกครั้ง",
                "นายกเทศมนตรีไม่ยอมตอบคำถามของนักข่าว",
            ),
            (
                "灯台の光が港に戻ると市は言った。",
                "この本は子供のために書かれたものです。",
            ),
        ] {
            let same = || paragraph("The keeper was not asked.");
            check_read(
                &[same(), paragraph(old)],
                &[same(), paragraph(new)],
                &[
                    "The keeper was not asked.",
                    &format!("[-{old}-]"),
                    &format!("{{+{new}+}}"),
                ],
            );
        }
    }

    /// As for `is_new_version`: they would hide what the site really changed.
    #[test]
    fn other_quotes_and_spaces_are_no_change_of_words() {
        check_read(
            &[paragraph("The \"keeper's\"  lamp cost $5.")],
            &[paragraph("The “keeper’s” lamp cost\n$7.")],
            &["The “keeper’s” lamp cost $[-5-]{+7+}."],
        );
    }

    #[test]
    fn both_texts_can_be_put_together_again() {
        let words = [
            "The",
            "keeper",
            "said",
            "no",
            "lamp",
            "12",
            "¿qué?",
            "灯台",
            "ไฟ",
            "well-known",
            "(old)",
            "a.b",
            "é",
            "🙂",
        ];
        let mut dice = Dice(11);
        for _ in 0..500 {
            let old: Vec<Vec<&str>> = (0..1 + dice.roll(6))
                .map(|_| {
                    (0..1 + dice.roll(12))
                        .map(|_| words[dice.roll(words.len())])
                        .collect()
                })
                .collect();
            let mut new = old.clone();
            for _ in 0..dice.roll(4) {
                let line = dice.roll(new.len());
                let at = dice.roll(new[line].len());
                match dice.roll(4) {
                    0 => new[line][at] = words[dice.roll(words.len())],
                    1 => new[line].insert(at, words[dice.roll(words.len())]),
                    2 if new[line].len() > 1 => drop(new[line].remove(at)),
                    _ => new.push(vec!["Another", "line"]),
                }
            }
            let [old, new] =
                [old, new].map(|lines| lines.iter().map(|line| line.join(" ")).collect::<Vec<_>>());
            let blocks =
                |lines: &[String]| lines.iter().map(|line| paragraph(line)).collect::<Vec<_>>();
            let (before, after) = (blocks(&old), blocks(&new));
            let comparison = compared(&before, &after);
            if comparison == Comparison::TooDifferent {
                continue;
            }
            let is_shown = !side(&comparison, How::Same).is_empty();
            let is_new = is_new_version(untitled(&before), untitled(&after));
            assert!(is_shown || !is_new, "{old:?} {new:?}");
            // A space between Chinese or Japanese signs says nothing.
            let plain = |lines: Vec<String>| {
                lines
                    .iter()
                    .map(|line| line.replace(" 灯台", "灯台"))
                    .collect::<Vec<_>>()
            };
            assert_eq!(plain(side(&comparison, How::Added)), plain(old));
            assert_eq!(plain(side(&comparison, How::Removed)), plain(new));
        }
    }

    #[test]
    fn little_in_common_is_said() {
        let story = |words: &str| {
            let line = |at| paragraph(&format!("{words} {at} {words}."));
            let mut lines = vec![paragraph("Read more")];
            lines.extend((0..20).map(line));
            lines
        };
        let (old, new) = (story("harbour lamp keeper"), story("recipe bread oven"));
        assert_eq!(compared(&old, &new), Comparison::TooDifferent);
        // A cut or longer text is not another one.
        for (old, new) in [
            (&old[..], &old[..2]),
            (&old[..2], &old[..]),
            (&old[..], &[][..]),
        ] {
            assert_ne!(compared(old, new), Comparison::TooDifferent);
        }
    }

    #[test]
    fn pieces_are_plain_text() {
        let old =
            "<b>The</b> \u{202e}lamp\u{0} of\u{7} the \u{2066}harbour\u{2069} cost\u{1b}[31m $5.";
        let new =
            "<b>The</b> \u{202d}lamp\u{0} of\u{7} the \u{200f}harbour cost\u{1b}[31m $7\u{202e}.";
        let rows = |sign: &str| code(&format!("a\t=\u{202e} 1{sign}\r\n\u{2067}\n"));
        let title = |words| Words {
            title: Some(words),
            blocks: &[],
        };
        let texts = [
            compared(&[paragraph(old), rows("")], &[paragraph(new), rows("0")]),
            compare(title(old), title(new)),
        ];
        assert_eq!(
            read(&texts[0]),
            [
                "<b>The</b> lamp<U+0000> of<U+0007> the harbour cost<U+001B>[31m $[-5-]{+7+}.",
                "` a    =<U+202E>[- 1-]{+ 10+}",
                "` <U+2067>",
            ]
        );
        for text in texts.iter().flat_map(read) {
            assert!(
                !text.contains(|c: char| c.is_control() || is_hidden(c)),
                "{text:?}"
            );
        }
        // Persian and some emoji need this one.
        check_read(
            &[paragraph("می\u{200c}خواهم")],
            &[paragraph("می\u{200c}خواهم")],
            &["می\u{200c}خواهم"],
        );
    }

    /// Compares, and gives the steps that it took. Fails when it takes far too long.
    fn measured(old: &[Block], new: &[Block]) -> (Comparison, u64) {
        let mut steps = Steps(MAX_STEPS);
        let start = ThreadTime::now();
        let comparison = compare_within(untitled(old), untitled(new), &mut steps);
        let took = start.elapsed();
        // About a second here. Without a limit, some of these would take minutes.
        assert!(took < Duration::from_secs(30), "{took:?}");
        (comparison, MAX_STEPS - steps.0)
    }

    /// Lines of words from `from` on, each of them another one.
    fn numbered(lines: usize, words: usize, from: usize) -> Vec<Block> {
        let line = |line| {
            let words = (0..words).map(|word| format!("w{}", from + line * words + word));
            paragraph(&words.collect::<Vec<_>>().join(" "))
        };
        (0..lines).map(line).collect()
    }

    /// The four pairs of the plan.
    #[test]
    fn heavy_hostile_pairs_with_other_words_take_few_steps() {
        for (lines, words) in [(2_000, 400), (50_000, 12), (400, 2_000), (1, 800_000)] {
            let (old, new) = (
                numbered(lines, words, 0),
                numbered(lines, words, 10_000_000),
            );
            let (comparison, steps) = measured(&old, &new);
            assert_eq!(comparison, Comparison::TooDifferent, "{lines} of {words}");
            // To compare any two of them is seen to be too much before it begins.
            assert!(steps < 100_000, "{lines} of {words}: {steps}");
        }
    }

    /// The words are the same, so each line looks like the others.
    #[test]
    fn heavy_hostile_pairs_with_the_same_words_end() {
        let mut dice = Dice(3);
        for (lines, words) in [(19_999, 12), (40, 2_000), (1, 100_000)] {
            let mut shuffled = |lines, words| {
                let line = |_| {
                    let mut line: Vec<_> = (0..words).map(|word| format!("w{word}")).collect();
                    dice.shuffle(&mut line);
                    paragraph(&line.join(" "))
                };
                (0..lines).map(line).collect::<Vec<_>>()
            };
            let (old, new) = (shuffled(lines, words), shuffled(lines, words));
            measured(&old, &new);
        }
        // Lines in another order.
        let old = numbered(19_999, 3, 0);
        let mut new = old.clone();
        dice.shuffle(&mut new);
        let (comparison, _) = measured(&old, &new);
        assert_eq!(comparison, Comparison::TooDifferent);
    }

    #[test]
    fn heavy_without_steps_the_rest_is_shown_whole() {
        let mut dice = Dice(5);
        let mut words: Vec<_> = (0..20_000).map(|word| format!("w{word}")).collect();
        let before = paragraph(&words.join(" "));
        dice.shuffle(&mut words);
        let after = paragraph(&words.join(" "));
        let same = paragraph("The council voted. ".repeat(20_000).trim_end());
        let (old, new) = (
            paragraph("It cost 5 pesos then."),
            paragraph("It cost 7 pesos then."),
        );
        let (comparison, _) = measured(&[before, same.clone(), old], &[after, same, new]);
        let lines = read(&comparison);
        assert_eq!(lines.len(), 5);
        assert!(lines[0].starts_with("[-w0 w1 ") && lines[1].starts_with("{+w"));
        assert_eq!(
            lines[3..],
            ["[-It cost 5 pesos then.-]", "{+It cost 7 pesos then.+}"]
        );
    }

    #[test]
    fn a_real_article_takes_few_steps() {
        let article = |changed: bool| {
            let line = |line: usize| {
                let word = |word: usize| match changed && word == 20 {
                    true => "changed".to_string(),
                    false => format!("word{}", (line * 31 + word * 7) % 900),
                };
                paragraph(&(0..50).map(word).collect::<Vec<_>>().join(" "))
            };
            (0..40).map(line).collect::<Vec<_>>()
        };
        let (comparison, steps) = measured(&article(false), &article(true));
        let lines = read(&comparison);
        assert_eq!(lines.len(), 40);
        assert!(lines.iter().all(|line| line.contains("{+ changed+}")));
        assert!(steps < MAX_STEPS / 10, "{steps}");
    }

    #[test]
    fn at_most_20000_pieces() {
        let count = |comparison: &Comparison| match comparison {
            Comparison::Lines { lines, .. } => {
                lines.iter().map(|line| line.pieces.len()).sum::<usize>()
            }
            Comparison::TooDifferent => 0,
        };
        // Each line has four pieces and more, until there is no more room.
        let line = |line: usize, change: &str| {
            let words = (0..8).map(|word| format!("keeper{line}of{word} {change}{word}"));
            paragraph(&words.collect::<Vec<_>>().join(" "))
        };
        let text = |change| {
            (0..1_500)
                .flat_map(|at| [line(at, change), paragraph(&format!("Same {at}."))])
                .collect::<Vec<_>>()
        };
        let comparison = compared(&text("a"), &text("b"));
        let pieces = count(&comparison);
        assert!((MAX_PIECES - 30..=MAX_PIECES).contains(&pieces), "{pieces}");
        let lines = read(&comparison);
        assert!(lines[0].contains("[-") && lines[0].contains("{+"));
        assert!(
            lines[lines.len() - 3].starts_with("[-keeper1499of0 a0 keeper1499of1"),
            "{}",
            lines[lines.len() - 3]
        );
        // More lines than that cannot be shown at all.
        let rows = |rows: usize| [code(&"row\n".repeat(rows))];
        assert_eq!(
            count(&compared(&rows(MAX_PIECES), &rows(MAX_PIECES))),
            MAX_PIECES
        );
        assert_eq!(
            compared(&rows(MAX_PIECES + 1), &rows(1)),
            Comparison::TooDifferent
        );
        assert_eq!(
            compared(&rows(1), &rows(MAX_PIECES + 1)),
            Comparison::TooDifferent
        );
    }

    /// Whether the words are said to be the same.
    fn has_same_words(comparison: &Comparison) -> bool {
        matches!(
            comparison,
            Comparison::Lines {
                has_changed_words: false,
                ..
            }
        )
    }

    /// The prohibition sign after a space sits on it.
    #[test]
    fn a_mark_after_a_space_is_shown() {
        check_read(
            &[paragraph("Safe \u{20e0} to eat.")],
            &[paragraph("Safe to eat.")],
            &["Safe[- \u{20e0}-] to eat."],
        );
        check_read(
            &[paragraph("Recommended \u{20e0}")],
            &[paragraph("Recommended")],
            &["Recommended[- \u{20e0}-]"],
        );
        // It is the same one at the beginning of a line.
        check_read(
            &[paragraph("\u{20e0} eat this.")],
            &[paragraph("Never \u{20e0} eat this.")],
            &["{+Never+} \u{20e0} eat this."],
        );
        // A line of nothing else.
        let same = || paragraph("The council voted.");
        check_read(
            &[same(), paragraph("\u{20e0}")],
            &[same()],
            &["The council voted.", "[-\u{20e0}-]"],
        );
    }

    /// `is_new_version` counts it, and it can matter there.
    #[test]
    fn an_invisible_sign_in_code_is_written() {
        for (sign, shown) in [
            ("\u{200b}", "<U+200B>"),
            ("\u{202e}", "<U+202E>"),
            ("\u{200d}", "<U+200D>"),
            ("\u{7}", "<U+0007>"),
        ] {
            check_read(
                &[code("if user == \"admin\" {")],
                &[code(&format!("if user == \"ad{sign}min\" {{"))],
                &[&format!("` if user == \"[-admin-]{{+ad{shown}min+}}\" {{")],
            );
        }
        // These need it.
        check_read(
            &[code("say(\"👩\u{200d}🚀\")")],
            &[],
            &["` [-say(\"👩\u{200d}🚀\")-]"],
        );
    }

    #[test]
    fn empty_rows_of_code_take_no_memory() {
        let rows = [code(&"\n \t\r\n".repeat(1_000))];
        assert!(lines(untitled(&rows)).is_empty());
    }

    /// A sign that shows nothing does not hide the number from its minus.
    #[test]
    fn a_minus_belongs_to_its_number() {
        for sign in ["\u{200e}", "\u{200d}", "\u{202b}\u{200b}"] {
            let minus = |text: &str| text.replace('*', sign);
            check_text("It is -5 degrees.", &minus("It is -*5 degrees."), false);
            check_text("It is -5 degrees.", &minus("It is *-5 degrees."), false);
            for other in ["5", "*5", "- 5", "-* 5", "- *5"] {
                let other = minus(&format!("It is {other} degrees."));
                check_text("It is -5 degrees.", &other, true);
                check_text(&minus("It is -*5 degrees."), &other, true);
            }
            check(&[code("x = -5")], &[code(&minus("x = -*5"))], true);
        }
    }

    /// Texts full of signs that sit on others, join them, or show nothing.
    #[test]
    fn heavy_strange_signs_are_never_lost() {
        let signs = [
            "a",
            "b",
            "A",
            "5",
            "-",
            " ",
            " ",
            "\u{301}",
            "\u{20e0}",
            "\u{fe0f}",
            "\u{1f3fd}",
            "👩",
            "🇦",
            "\u{200d}",
            "\u{200c}",
            "\u{200b}",
            "\u{200e}",
            "\u{202b}",
            "\u{202e}",
            "\u{2067}",
            "\u{ad}",
            "\u{7}",
            "\u{2800}",
            "灯",
            "カ",
            "、",
            "「",
            "Ａ",
            "ไ",
            "ฟ",
            "่",
            "ا",
            "’",
            "'",
            "“",
            ".",
            ",",
            "<",
            "_",
            "\u{a0}",
            "\u{3000}",
            "\t",
        ];
        let mut dice = Dice(17);
        let no_spaces = |lines: &[String]| -> String {
            let plain = lines.iter().map(|line| plain_quotes(line).into_owned());
            plain.collect::<String>().split_whitespace().collect()
        };
        for round in 0..30_000 {
            let old: Vec<_> = (0..1 + dice.roll(14))
                .map(|_| signs[dice.roll(signs.len())])
                .collect();
            let mut new = old.clone();
            for _ in 0..1 + dice.roll(3) {
                let at = dice.roll(new.len() + 1);
                match dice.roll(2) {
                    0 if at < new.len() => drop(new.remove(at)),
                    _ => new.insert(at, signs[dice.roll(signs.len())]),
                }
            }
            let is_code = round % 2 == 0;
            let [old, new] = [old, new].map(|signs| signs.concat());
            let blocks = |text: &str| [if is_code { code(text) } else { paragraph(text) }];
            let (before, after) = (blocks(&old), blocks(&new));
            let comparison = compared(&before, &after);
            if comparison == Comparison::TooDifferent {
                continue;
            }
            assert!(
                !has_same_words(&comparison)
                    || !is_new_version(untitled(&before), untitled(&after)),
                "{old:?} {new:?}"
            );
            for (text, without) in [(&old, How::Added), (&new, How::Removed)] {
                let expected = [clean(text, is_code)];
                assert_eq!(
                    no_spaces(&side(&comparison, without)),
                    no_spaces(&expected),
                    "{old:?} {new:?}"
                );
            }
        }
    }

    #[test]
    fn a_paragraph_that_was_split_or_joined_is_no_change_of_words() {
        for parts in [
            &[
                "The bridge was closed on Sunday.",
                "Engineers found a crack in the arch.",
            ][..],
            &[
                "The bridge was closed.",
                "Engineers found a crack.",
                "It will stay shut.",
            ],
            &["橋は日曜日に閉鎖された。", "技術者がひび割れを見つけた。"],
        ] {
            let space = if parts[0].is_ascii() { " " } else { "" };
            let whole = [paragraph(&parts.join(space))];
            let split: Vec<_> = parts.iter().map(|part| paragraph(part)).collect();
            check_read(&whole, &split, parts);
            check_read(&split, &whole, &[&parts.join(space)]);
            assert!(has_same_words(&compared(&whole, &split)));
        }
    }

    #[test]
    fn a_change_in_a_split_paragraph_is_shown_alone() {
        let one = [paragraph(
            "The bridge was closed on Sunday. Engineers found two cracks in the arch.",
        )];
        check_read(
            &one,
            &[
                "The bridge was closed on Sunday.",
                "Engineers found three cracks in the arch.",
            ]
            .map(paragraph),
            &[
                "The bridge was closed on Sunday.",
                "Engineers found[- two-]{+ three+} cracks in the arch.",
            ],
        );
        // One beside it that says something else stays by itself.
        check_read(
            &one,
            &[
                "The mayor will speak at noon.",
                "The bridge was closed on Monday. Engineers found two cracks in the arch.",
            ]
            .map(paragraph),
            &[
                "{+The mayor will speak at noon.+}",
                "The bridge was closed on[- Sunday-]{+ Monday+}. Engineers found two cracks in the arch.",
            ],
        );
        // It has a word or two of what is gone, but not most of them.
        check_read(
            &one,
            &[
                "The bridge was closed on Sunday.",
                "Engineers from Lisbon will speak about their long careers this evening.",
            ]
            .map(paragraph),
            &[
                "The bridge was closed on Sunday.[- Engineers found two cracks in the arch.-]",
                "{+Engineers from Lisbon will speak about their long careers this evening.+}",
            ],
        );
        // Each row of code and each cell matters.
        for lines in [
            |rows: [&str; 2]| code(&rows.join("\n")),
            |cells: [&str; 2]| table(&cells),
        ] {
            let split = compared(
                &[lines(["go(one, two, three); stop(four)", ""])],
                &[lines(["go(one, two, three);", "stop(four)"])],
            );
            assert!(!has_same_words(&split), "{split:?}");
        }
    }

    #[test]
    fn a_link_to_another_site_is_told() {
        let pay = |to: &str, words: &str| [linked(&format!("Pay [{words}]({to})."))];
        let old = pay("https://bank.example/pay?from=1", "at the bank");
        let evil = pay("https://evil.example/pay?from=1", "at the bank");
        check_read(&old, &evil, &["Pay at the bank. (LinkSite)"]);
        assert!(has_same_words(&compared(&old, &evil)));
        // Another page, address of a counter, or no link at all.
        for new in [
            "https://www.bank.example/pay?from=2",
            "http://bank.example/",
        ] {
            check_read(&old, &pay(new, "at the bank"), &["Pay at the bank."]);
        }
        check_read(
            &old,
            &[paragraph("Pay at the bank.")],
            &["Pay at the bank."],
        );
        // Also when the link has other words of the same line, quotes or a space more.
        check_read(
            &old,
            &pay("https://evil.example/", "at  the \u{200b}bank"),
            &["Pay at the bank. (LinkSite)"],
        );
        // Also in a paragraph that was split.
        let mut split = vec![paragraph("The bank is open.")];
        split.extend(evil);
        let whole = [linked(
            "The bank is open. Pay [at the bank](https://bank.example/).",
        )];
        check_read(
            &whole,
            &split,
            &["The bank is open.", "Pay at the bank. (LinkSite)"],
        );
    }

    /// Each part of one link has the same host, which can be as long as a page.
    #[test]
    fn heavy_a_long_host_is_compared_once() {
        let text = |last: &str| {
            let parts = (0..150_000).flat_map(|_| {
                let styled = Inline::Sup(text("a"));
                [styled, Inline::Text("b ".into())]
            });
            let to = format!("https://{}.example/{last}", "a.".repeat(2_000_000));
            vec![
                paragraph("The council voted."),
                styled(vec![Inline::Link {
                    url: Url::parse(&to).unwrap(),
                    text: parts.collect(),
                }]),
            ]
        };
        let (comparison, _) = measured(&text("1"), &text("2"));
        assert!(has_same_words(&comparison));
    }

    #[test]
    fn a_raised_number_is_told() {
        let power = |style: fn(Vec<Inline>) -> Inline| {
            let words = vec![
                Inline::Text("It is 10".into()),
                style(text("2")),
                Inline::Text(" metres.".into()),
            ];
            [block(BlockKind::Paragraph { text: words })]
        };
        let styles = [Inline::Sup, Inline::Sub, Inline::Strong].map(power);
        check_read(&styles[0], &styles[2], &["It is 102 metres. (Script)"]);
        check_read(&styles[0], &styles[1], &["It is 102 metres. (Script)"]);
        check_read(
            &styles[2],
            &[paragraph("It is 102 metres.")],
            &["It is 102 metres."],
        );
    }

    #[test]
    fn another_indentation_of_code_is_told() {
        check_read(
            &[code("if ready:\n    check()\n    fire()")],
            &[code("if ready:\n\tcheck()\nfire()")],
            &["` if ready:", "`     check()", "` fire() (Indent)"],
        );
    }

    /// Two lines of twelve words of three characters. `same` of them are the same.
    fn sharing(same: usize) -> [Block; 2] {
        let line = |other: char| {
            let letters = (0..12).map(|at| if at < same { 'a' } else { other });
            // Each a word by itself.
            let words = letters
                .enumerate()
                .map(|(at, letter)| format!("{letter}{at:02}"));
            paragraph(&words.collect::<Vec<_>>().join(" "))
        };
        [line('x'), line('y')]
    }

    #[test]
    fn a_third_makes_two_lines_one() {
        let same = || paragraph("The council voted to sell the lighthouse in the harbour.");
        for (shared, count) in [(3, 3), (4, 2)] {
            let [old, new] = sharing(shared);
            let lines = read(&compared(&[same(), old], &[same(), new]));
            assert_eq!(lines.len(), count, "{shared}: {lines:?}");
        }
    }

    #[test]
    fn a_tenth_makes_two_texts_comparable() {
        // One line of 10 characters is the same, and others beside it.
        let text = |other: char, length: usize| {
            [
                paragraph("abcdefghij"),
                paragraph(&other.to_string().repeat(length)),
            ]
        };
        for (length, is_too_different) in [(90, false), (91, true)] {
            let comparison = compared(&text('x', length), &text('y', length));
            assert_eq!(
                comparison == Comparison::TooDifferent,
                is_too_different,
                "{length}"
            );
        }
    }

    /// A paragraph of text and links: `[words](address)`.
    fn linked(text: &str) -> Block {
        let mut words = vec![];
        let mut rest = text;
        while let Some((before, link_on)) = rest.split_once('[') {
            let (inside, on) = link_on.split_once("](").unwrap();
            let (to, after) = on.split_once(')').unwrap();
            words.extend([Inline::Text(before.into()), link(to, inside)]);
            rest = after;
        }
        words.push(Inline::Text(rest.into()));
        styled(words)
    }

    /// Any small change of words could hide it otherwise.
    #[test]
    fn a_link_to_another_site_is_told_beside_changed_words() {
        let bank = "https://bank.example/";
        let evil = "https://evil.example/";
        for (old, new, expected) in [
            // The words of the link stayed.
            (
                format!("Pay 5 euros [here]({bank}) today."),
                format!("Pay 6 euros [here]({evil}) today."),
                "Pay[- 5-]{+ 6+} euros here today. (LinkSite)",
            ),
            // Those of the old one, and those of the new one.
            (
                format!("Pay the five euros [here]({bank})."),
                format!("Pay the five euros [here now]({evil})."),
                "Pay the five euros here{+ now+}. (LinkSite)",
            ),
            (
                format!("Pay the five euros [here now]({bank})."),
                format!("Pay the five euros [here]({evil})."),
                "Pay the five euros here[- now-]. (LinkSite)",
            ),
            // Another link with a word or two of the old one, which one can see.
            (
                format!("We read all of [the first report]({bank}) of the town."),
                format!("We read all of [the second report]({evil}) of the town."),
                "We read all of the[- first-]{+ second+} report of the town.",
            ),
            // The same site, a link that is new, and one that is gone.
            (
                format!("Pay 5 euros [here]({bank}a) today."),
                format!("Pay 6 euros [here]({bank}b) today."),
                "Pay[- 5-]{+ 6+} euros here today.",
            ),
            (
                "Pay 5 euros here today.".into(),
                format!("Pay 6 euros [here]({evil}) today."),
                "Pay[- 5-]{+ 6+} euros here today.",
            ),
            (
                format!("Pay 5 euros [here]({bank}) today."),
                "Pay 6 euros here today.".into(),
                "Pay[- 5-]{+ 6+} euros here today.",
            ),
        ] {
            check_read(&[linked(&old)], &[linked(&new)], &[expected]);
        }
    }

    /// "here" is shown as a part of the phrase around it, but it stayed.
    #[test]
    fn a_link_between_two_changes_is_told() {
        let end = "The council voted to keep the harbour open.";
        let pay = |first: &str, words: &str, site: &str, last: &str| {
            [linked(&format!(
                "{end} Pay {first} [{words}](https://{site}.example/) {last}."
            ))]
        };
        let old = pay("500 euros", "here", "bank", "before Monday");
        let shown = "[- 500 euros here before Monday-]{+ 600 pesos here after Tuesday+}.";
        for (site, other) in [("evil", " (LinkSite)"), ("bank", "")] {
            check_read(
                &old,
                &pay("600 pesos", "here", site, "after Tuesday"),
                &[&format!("{end} Pay{shown}{other}")],
            );
        }
        // Its own words changed, and one sees that.
        check_read(
            &old,
            &pay("600 pesos", "there", "evil", "after Tuesday"),
            &[&format!(
                "{end} Pay{}",
                shown.replace("pesos here", "pesos there")
            )],
        );
        // In the second of two lines that were one.
        let desk = "at the desk of the town hall";
        check_read(
            &pay(
                "500 euros",
                "here",
                "bank",
                &format!("before Monday {desk}"),
            ),
            &[
                paragraph(end),
                linked(&format!(
                    "Pay 600 pesos [here](https://evil.example/) after Tuesday {desk}."
                )),
            ],
            &[
                end,
                &format!("Pay{} {desk}. (LinkSite)", shown.trim_end_matches('.')),
            ],
        );
    }

    /// Only the line with the link says it, also when one link became two.
    #[test]
    fn each_link_is_compared_with_the_one_before_it() {
        check_read(
            &[linked(
                "Read [this and that](https://a.example/) today. The mayor of the town pays 5 euros.",
            )],
            &[
                linked("Read [this](https://a.example/) [and that](https://b.example/) today."),
                linked("The mayor of the town pays 6 euros."),
            ],
            &[
                "Read this and that today. (LinkSite)",
                "The mayor of the town pays[- 5-]{+ 6+} euros.",
            ],
        );
        check_read(
            &[linked(
                "Read [this](https://a.example/) [and that](https://b.example/) today.",
            )],
            &[linked("Read [this and that](https://a.example/) today.")],
            &["Read this and that today. (LinkSite)"],
        );
    }

    #[test]
    fn another_mail_address_is_told() {
        let write = |to: &str| [linked(&format!("Write to [the editor]({to})."))];
        let old = write("mailto:editor@town.example?subject=1");
        for (to, expected) in [
            ("mailto:Editor@town.example", "Write to the editor."),
            (
                "mailto:other@town.example",
                "Write to the editor. (LinkSite)",
            ),
            ("https://town.example/", "Write to the editor. (LinkSite)"),
        ] {
            check_read(&old, &write(to), &[expected]);
        }
    }

    /// The other two are only told when the words are the same, and the link is the most important.
    #[test]
    fn what_else_changed_has_an_order() {
        let power = |number: &str, style: fn(Vec<Inline>) -> Inline, to: &str| {
            [styled(vec![
                Inline::Text(format!("All of the {number} rooms have 10")),
                style(text("2")),
                Inline::Text(" metres, ".into()),
                link(to, "they say"),
            ])]
        };
        let (here, there) = ("https://a.example/", "https://b.example/");
        let old = power("5", Inline::Sup, here);
        for (new, expected) in [
            (
                power("5", Inline::Strong, here),
                "All of the 5 rooms have 102 metres, they say (Script)",
            ),
            (
                power("5", Inline::Strong, there),
                "All of the 5 rooms have 102 metres, they say (LinkSite)",
            ),
            (
                power("6", Inline::Strong, here),
                "All of the[- 5-]{+ 6+} rooms have 102 metres, they say",
            ),
            (
                power("6", Inline::Strong, there),
                "All of the[- 5-]{+ 6+} rooms have 102 metres, they say (LinkSite)",
            ),
        ] {
            check_read(&old, &new, &[expected]);
        }
        check_read(
            &[code("    let limit = 10;")],
            &[code("let limit = 20;")],
            &["` let limit =[- 10-]{+ 20+};"],
        );
    }

    /// To find the links, the parts of a text have to weigh as much as the whole, whatever they are.
    #[test]
    fn heavy_random_links_are_found() {
        let signs = [
            "harbour", "a", "5", "-", " ", " ", ". ", "\u{301}", "\u{200d}", "\u{200b}",
            "\u{202e}", "\u{7}", "\u{2800}", "👩", "灯", "、", "“", "’", "ไ", "\u{a0}",
        ];
        let mut dice = Dice(23);
        let (mut told, mut told_between) = (0, 0);
        for _ in 0..10_000 {
            let mut parts: Vec<(usize, String)> = (0..2 + dice.roll(6))
                .map(|_| {
                    let look = dice.roll(5);
                    let words = (0..1 + dice.roll(4)).map(|_| signs[dice.roll(signs.len())]);
                    (look, words.collect())
                })
                .collect();
            let block = |parts: &[(usize, String)], site: &str| {
                let words = parts.iter().map(|(look, words)| match look {
                    0 => link(site, words),
                    1 => Inline::Sup(text(words)),
                    2 => Inline::Strong(vec![Inline::Sub(text(words))]),
                    _ => Inline::Text(words.clone()),
                });
                // It stays in the text and makes the two alike.
                let end = Inline::Text(" the council voted to keep the harbour open".into());
                styled(words.chain([end]).collect())
            };
            let between = |word: &str, site: &str| {
                let words = parts.iter().enumerate().flat_map(|(at, part)| {
                    let word = |side: &str| (3, format!(" {word}{side}{at} "));
                    [word("before"), part.clone(), word("after")]
                });
                [block(&words.collect::<Vec<_>>(), site)]
            };
            let old = [block(&parts, "https://a.example/")];
            let is_seen =
                |(look, words): &(usize, String)| *look == 0 && weight(&clean(words, false)) > 0;
            let has_link = parts.iter().any(is_seen);
            let has_site = |comparison| match comparison {
                Comparison::Lines { lines, .. } => lines
                    .iter()
                    .any(|line: &Line| line.other == Some(OtherChange::LinkSite)),
                Comparison::TooDifferent => panic!("{old:?}"),
            };
            let is_told = |new: &[Block]| has_site(compared(&old, new));
            // Words on both sides of each link change.
            let [here, there] = ["https://a.example/", "https://b.example/"];
            let compared_between = |site| compared(&between("x", here), &between("y", site));
            let comparison = compared_between(there);
            // Otherwise the whole line is another one.
            if comparison != Comparison::TooDifferent {
                assert!(!has_site(compared_between(here)), "{old:?}");
                assert_eq!(has_site(comparison), has_link, "{old:?}");
                told_between += usize::from(has_link);
            }
            assert_eq!(
                is_told(&[block(&parts, "https://b.example/")]),
                has_link,
                "{old:?}"
            );
            // Words beside the links change.
            let at = dice.roll(parts.len() + 1);
            parts.insert(at, (3, " pays ".into()));
            assert!(!is_told(&[block(&parts, "https://a.example/")]), "{old:?}");
            told += usize::from(is_told(&[block(&parts, "https://b.example/")]) && has_link);
        }
        assert!(told > 3_000, "{told}");
        assert!(told_between > 2_000, "{told_between}");
    }

    /// Each becomes eight characters.
    #[test]
    fn too_many_written_signs_are_not_compared() {
        let prose = |count: usize| [paragraph(&("\u{7}".repeat(count) + "a"))];
        let rows = |count: usize| [code(&("\u{200b}".repeat(count) + "a"))];
        for text in [prose as fn(usize) -> [Block; 1], rows] {
            let (most, too_many) = (text(MAX_WRITTEN), text(MAX_WRITTEN + 1));
            assert!(has_same_words(&compared(&most, &most)));
            assert_eq!(compared(&too_many, &most), Comparison::TooDifferent);
            assert_eq!(compared(&most, &too_many), Comparison::TooDifferent);
        }
        // Of all lines together.
        let many = vec![paragraph("\u{7}\u{7}a"); MAX_WRITTEN / 2 + 1];
        assert_eq!(compared(&many, &many), Comparison::TooDifferent);
        // Those that are left out do not count, and neither do joiners that an emoji needs.
        for block in [
            paragraph(&("\u{200b}".repeat(MAX_WRITTEN + 1) + "a")),
            code(&"👩\u{200d}🚀".repeat(MAX_WRITTEN + 1)),
            code(&"\t\n a".repeat(MAX_WRITTEN)),
        ] {
            let block = [block];
            assert!(has_same_words(&compared(&block, &block)));
        }
    }

    #[test]
    fn a_part_of_another_kind_stays_by_itself() {
        let parts = [
            "The bridge was closed on Sunday.",
            "Engineers found a crack in it.",
        ];
        check_read(
            &[paragraph(&parts.join(" "))],
            &[paragraph(parts[0]), quote(parts[1])],
            &[
                "The bridge was closed on Sunday.[- Engineers found a crack in it.-]",
                "> {+Engineers found a crack in it.+}",
            ],
        );
    }

    /// The last line has two words of the first one. They are still there for the first.
    #[test]
    fn a_line_that_is_no_part_takes_no_words() {
        let [first, second, other] = [
            "Engineers found cracks there.",
            "The bridge over the river was closed on Sunday by order of the mayor.",
            "Engineers found work for many hundreds of young people in neighbouring villages.",
        ];
        check_read(
            &[paragraph(&format!("{first} {second}"))],
            &[first, second, other].map(paragraph),
            &[first, second, &format!("{{+{other}+}}")],
        );
    }

    /// The one in the middle could be a part of both.
    #[test]
    fn a_line_is_a_part_of_one_line_only() {
        let [first, middle, last] = [
            "The bridge over the river was closed on Sunday by order of the mayor.",
            "Nobody was hurt.",
            "Schools in every village will open again after the long winter holidays.",
        ];
        let apart = [first, middle, last].map(paragraph);
        let joined =
            [format!("{first} {middle}"), format!("{middle} {last}")].map(|line| paragraph(&line));
        check_read(
            &joined,
            &apart,
            &[first, middle, &format!("[-{middle}-] {last}")],
        );
        check_read(
            &apart,
            &joined,
            &[
                &format!("{first} {middle}"),
                &format!("{{+{middle}+}} {last}"),
            ],
        );
    }

    #[test]
    fn the_most_alike_line_is_taken() {
        check_read(
            &[paragraph(
                "The council will sell the old lighthouse in March.",
            )],
            &[
                "The council will sell the library of the town and its park.",
                "The council will sell the old lighthouse in April.",
            ]
            .map(paragraph),
            &[
                "{+The council will sell the library of the town and its park.+}",
                "The council will sell the old lighthouse in[- March-]{+ April+}.",
            ],
        );
        // Also when it comes first.
        check_read(
            &[paragraph(
                "The council will sell the old lighthouse in March.",
            )],
            &[
                "The council will sell the old lighthouse in April.",
                "The council will sell the library of the town and its park.",
            ]
            .map(paragraph),
            &[
                "The council will sell the old lighthouse in[- March-]{+ April+}.",
                "{+The council will sell the library of the town and its park.+}",
            ],
        );
    }

    /// The same signs in another order are another text.
    #[test]
    fn signs_count_in_twos() {
        let (old, new) = ("山川田中木林森石火水", "水石森木田山火林中川");
        let lines = [old, new].map(|text| Shown {
            kind: LineKind::Paragraph,
            text: text.into(),
            inlines: &[],
        });
        let mut ids = WordIds::new();
        let [old_bag, new_bag] = lines.each_ref().map(|line| bag(&words(line, &mut ids)));
        assert_eq!(old_bag.len(), 10);
        assert_eq!(common(&old_bag, &old_bag), 10);
        assert_eq!(common(&old_bag, &new_bag), 0);
        let same = || paragraph("The council voted.");
        check_read(
            &[same(), paragraph(old)],
            &[same(), paragraph(new)],
            &[
                "The council voted.",
                &format!("[-{old}-]"),
                &format!("{{+{new}+}}"),
            ],
        );
    }

    #[test]
    fn a_long_part_between_two_changes_stays() {
        check_read(
            &[paragraph(
                "Yesterday in heavy morning fog the lighthouse keeper disappeared without any trace. The council voted to keep the harbour open.",
            )],
            &[paragraph(
                "Tomorrow at a quiet hour the lighthouse keeper returns and walks home. The council voted to keep the harbour open.",
            )],
            &[
                "[-Yesterday in heavy morning fog-]{+ Tomorrow at a quiet hour+} the lighthouse keeper[- disappeared without any trace-]{+ returns and walks home+}. The council voted to keep the harbour open.",
            ],
        );
    }

    /// In Thai a space ends a sentence. In Chinese it says nothing, and in code it always does.
    #[test]
    fn spaces_count_where_they_say_something() {
        let is_same = |old: Block, new: Block| has_same_words(&compared(&[old], &[new]));
        assert!(!is_same(paragraph("ไฟไหม้ บ้าน"), paragraph("ไฟไหม้บ้าน")));
        assert!(is_same(paragraph("灯台 の光"), paragraph("灯台の光")));
        assert!(is_same(
            paragraph("新しい iPhone"),
            paragraph("新しいiPhone")
        ));
        // What stood first in the line has no space now either.
        check_read(
            &[paragraph("ไฟไหม้บ้าน")],
            &[paragraph("เกิดไฟไหม้บ้าน")],
            &["{+เกิด+}ไฟไหม้บ้าน"],
        );
        assert!(!is_same(
            code("print(\"灯 台の光\")"),
            code("print(\"灯台の光\")")
        ));
        assert!(!is_same(code("let a =1;"), code("let a = 1;")));
        assert!(is_same(code("let  a = 1;"), code("let a = 1;")));
        assert!(!is_same(
            paragraph("New York、 Boston"),
            paragraph("New York 、Boston")
        ));
    }

    /// Nothing of a pairing that is too much is begun, so the steps are there for the next lines.
    #[test]
    fn a_pairing_costs_steps_before_it_begins() {
        // Each line shares words with each other one, but never a third.
        let lines = |other: &str| {
            let line = |line| {
                let words = (0..20).map(|word| format!("{other}{line}of{word}"));
                paragraph(&format!("the {}", words.collect::<Vec<_>>().join(" ")))
            };
            (0..1_000).map(line).collect::<Vec<_>>()
        };
        let same = paragraph(&"The council voted. ".repeat(10_000));
        let with = |other: &str, end: &str| {
            let mut lines = lines(other);
            lines.extend([same.clone(), paragraph(end)]);
            lines
        };
        let old = with("a", "It cost 5 pesos then.");
        let new = with("b", "It cost 7 pesos then.");
        let (comparison, steps) = measured(&old, &new);
        // The bytes, but not the million of pairs with 42 words each.
        assert!((2_000_000..5_000_000).contains(&steps), "{steps}");
        assert_eq!(
            read(&comparison).last().unwrap(),
            "It cost[- 5-]{+ 7+} pesos then."
        );
        // A smaller one is paid: 100 times 100 lines with 42 words, and as many places.
        let (_, steps) = measured(&lines("a")[..100], &lines("b")[..100]);
        assert!(steps > 100 * 100 * 42, "{steps}");
    }

    #[test]
    fn a_search_for_the_parts_costs_steps() {
        let lines = ["one two three four", "one two", "three four"].map(|text| Shown {
            kind: LineKind::Paragraph,
            text: text.into(),
            inlines: &[],
        });
        let mut ids = WordIds::new();
        let [whole, parts @ ..] = lines.each_ref().map(|line| words(line, &mut ids));
        let split = |steps| split_lines(&whole, (&lines[1..], &parts), 0, 0..2, &mut Steps(steps));
        // Four words, and two in each part.
        assert_eq!(split(8), 0..2);
        assert_eq!(split(7), 0..1);
    }

    /// To walk along equal words is work too.
    #[test]
    fn equal_runs_cost_steps() {
        let row = vec![1; 50_000];
        let mut in_middle = Steps(MAX_STEPS);
        let (mut a, mut b) = (vec![3, 1], vec![1, 3]);
        a.extend(&row);
        b.extend(&row);
        a.extend([3, 1]);
        b.extend([1, 3]);
        assert!(hunks(&a, &b, &mut in_middle).is_some());
        assert!(
            MAX_STEPS - in_middle.0 > 50_000,
            "{}",
            MAX_STEPS - in_middle.0
        );
        assert!(hunks(&a, &b, &mut Steps(10_000)).is_none());
    }
}
