//! What the user searches for, and how it is compared with text. The queries are in `store`.

use std::collections::BTreeSet;

use unicode_normalization::char::is_combining_mark;

use crate::extract::metadata::is_hidden;
use crate::extract::tags;

/// How much of a query counts, in characters.
const MAX_LENGTH: usize = 200;
const MAX_TERMS: usize = 10;
/// How many characters each entry of the index has. Shorter terms have to be whole words.
const TRIGRAM: usize = 3;
/// Fills up the entry of a short word. No folded text has it.
const FILLER: &str = "\u{1}";

/// A search that was read from text, and has something to find.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    /// Folded, and never empty. An article has to have all of them.
    terms: Vec<String>,
}

impl Query {
    /// Splits the text at spaces. Words in quotes are one term, also before the second quote is
    /// written. `None` when nothing is left to search.
    pub fn parse(text: &str) -> Option<Query> {
        let text = fold(&text.chars().take(MAX_LENGTH).collect::<String>());
        let mut terms = Vec::new();
        let mut rest = text.as_str();
        while !rest.is_empty() && terms.len() < MAX_TERMS {
            let (term, after) = match rest.strip_prefix('"') {
                Some(phrase) => phrase.split_once('"').unwrap_or((phrase, "")),
                None => rest.split_once(' ').unwrap_or((rest, "")),
            };
            let term = term.trim();
            if !term.is_empty() {
                terms.push(term.to_owned());
            }
            rest = after.trim_start();
        }
        (!terms.is_empty()).then_some(Query { terms })
    }

    /// Whether a text made by `fold_fields` has every term.
    pub(crate) fn matches(&self, fields: &str) -> bool {
        self.terms.iter().all(|term| match is_short(term) {
            true => has_word(fields, term),
            false => fields.contains(term),
        })
    }

    /// The entries of the index that every article with a match has. None when the index cannot help,
    /// as with two characters of a script that joins its words.
    pub(crate) fn entries(&self) -> BTreeSet<String> {
        let mut entries = BTreeSet::new();
        for term in &self.terms {
            if is_short(term) {
                entries.extend(short_entries(term));
            } else {
                let chars: Vec<_> = term.chars().collect();
                entries.extend(chars.windows(TRIGRAM).map(String::from_iter));
            }
        }
        entries
    }
}

/// What the index gets of a text made by `fold_fields`. It cuts all of it into pieces of three
/// characters, so each short word is added once more, filled up to be a piece of its own. Otherwise
/// "UE" could only be looked for in every article with "que".
pub(crate) fn index_text(mut fields: String) -> String {
    let words = short_entries(&fields);
    fields.push('\n');
    fields.extend(words);
    fields
}

/// The entries of the whole words that are shorter than one, each filled up. A short term that is
/// somewhere in a text as a whole word has none that the text does not have.
fn short_entries(text: &str) -> Vec<String> {
    let words = text.split(|c| !is_in_word(c));
    // Each once before anything is copied: a huge article may repeat one all the time.
    let words: BTreeSet<_> = words
        .filter(|word| !word.is_empty() && is_short(word))
        .collect();
    let fill_up = |word: &str| FILLER.repeat(TRIGRAM - word.chars().count()) + word;
    words.into_iter().map(fill_up).collect()
}

/// Text as it is compared: lower case without accents or characters that show nothing, with one space
/// between words, and with one shape for each kind of quote and dash.
pub fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for word in text.split(is_gap) {
        let before = folded.len();
        if before > 0 {
            folded.push(' ');
        }
        let start = folded.len();
        if word.is_ascii() {
            folded.push_str(word);
            folded[start..].make_ascii_lowercase();
        } else {
            // Before the accents, which may stand behind one of them.
            let shown: String = word.chars().filter(|c| !is_hidden(*c)).collect();
            for c in tags::key(&shown).chars() {
                match plain_letters(c) {
                    Some(letters) => folded.push_str(letters),
                    None => folded.push(plain_sign(c)),
                }
            }
        }
        if folded.len() == start {
            folded.truncate(before);
        }
    }
    folded
}

/// Folds the fields of an article into one text. No term matches across two of them, because a term
/// never has a line break.
pub(crate) fn fold_fields<'a>(fields: impl IntoIterator<Item = &'a str>) -> String {
    let fields: Vec<_> = fields.into_iter().map(fold).collect();
    fields.join("\n")
}

/// What people type for a letter that their keyboard lacks, or that has two forms. These are letters
/// of their own, so they do not lose an accent like others.
fn plain_letters(c: char) -> Option<&'static str> {
    Some(match c {
        'ł' => "l",
        'ø' => "o",
        'đ' | 'ð' => "d",
        'ı' => "i",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'þ' => "th",
        'ς' => "σ",
        _ => return None,
    })
}

/// The sign on a keyboard for one that writing programs put in its place.
fn plain_sign(c: char) -> char {
    match c {
        '\u{2018}'..='\u{201b}' | '\u{2032}' | '\u{2bc}' | '\u{b4}' | '\u{ff07}' => '\'',
        '\u{201c}'..='\u{201f}' | '\u{2033}' | '«' | '»' | '\u{ff02}' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{fe58}' | '\u{fe63}' | '\u{ff0d}' => '-',
        c => c,
    }
}

/// Control characters too: SQLite would end a query at a zero.
fn is_gap(c: char) -> bool {
    c.is_whitespace() || c.is_control()
}

fn is_short(term: &str) -> bool {
    term.chars().nth(TRIGRAM - 1).is_none()
}

/// Whether `term` stands somewhere without a letter or number joined to it.
fn has_word(text: &str, term: &str) -> bool {
    let are_joined = |left: Option<char>, right: Option<char>| {
        left.is_some_and(is_in_word) && right.is_some_and(is_in_word)
    };
    text.match_indices(term).any(|(start, _)| {
        let (before, after) = (&text[..start], &text[start + term.len()..]);
        !are_joined(before.chars().next_back(), term.chars().next())
            && !are_joined(term.chars().next_back(), after.chars().next())
    })
}

/// Whether a character belongs to a word that ends at a space or a sign. Not in the scripts of East
/// and Southeast Asia, which write words without spaces, or in Korean join particles to them.
fn is_in_word(c: char) -> bool {
    let is_joined_script = matches!(c,
        '\u{e00}'..='\u{109f}' // Thai, Lao, Tibetan and Burmese
        | '\u{1100}'..='\u{11ff}' // Korean
        | '\u{1780}'..='\u{17ff}' // Khmer
        | '\u{3000}'..='\u{9fff}' // Japanese and Chinese
        | '\u{ac00}'..='\u{d7ff}' // Korean
        | '\u{f900}'..='\u{faff}' // Chinese
        | '\u{ff66}'..='\u{ffdc}' // Japanese and Korean in half width
        | '\u{20000}'..='\u{3ffff}' // Chinese
    );
    (c.is_alphanumeric() || is_combining_mark(c)) && !is_joined_script
}
