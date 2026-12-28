//! What the user searches for, and how it is compared with text. The queries are in `store`.

use unicode_normalization::char::is_combining_mark;

use crate::extract::tags;

/// How much of a query counts, in characters.
const MAX_LENGTH: usize = 200;
const MAX_TERMS: usize = 10;
/// Shorter terms have to be whole words, and are not in the index.
const TRIGRAM: usize = 3;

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
        let text: String = text.chars().take(MAX_LENGTH).collect();
        let mut terms = Vec::new();
        let mut rest = text.trim_start_matches(is_gap);
        while !rest.is_empty() && terms.len() < MAX_TERMS {
            let (term, after) = match rest.strip_prefix('"') {
                Some(phrase) => phrase.split_once('"').unwrap_or((phrase, "")),
                None => rest.split_at(rest.find(is_gap).unwrap_or(rest.len())),
            };
            let term = fold(term);
            if !term.is_empty() {
                terms.push(term);
            }
            rest = after.trim_start_matches(is_gap);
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

    /// Every three characters in a row of the longer terms. A text that matches has all of them.
    pub(crate) fn trigrams(&self) -> impl Iterator<Item = String> {
        let long = self.terms.iter().filter(|term| !is_short(term));
        long.flat_map(|term| {
            let chars: Vec<_> = term.chars().collect();
            let trigrams = chars.windows(TRIGRAM).map(String::from_iter);
            trigrams.collect::<Vec<_>>()
        })
    }
}

/// Text as it is compared: lower case without accents, with one space between words.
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
            folded.push_str(&tags::key(word));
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
