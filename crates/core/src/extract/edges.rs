//! Drops the lines above the text that the reader shows itself: the title and the date.

use jiff::tz::Offset;
use jiff::{SignedDuration, Timestamp};

use super::choose::{count, letters, letters_of, text_of};
use crate::blocks::{Block, BlockKind};

/// Paragraphs with at least this many letters are real text.
const MIN_TEXT: usize = 80;
/// Shorter titles can be the start of a real line.
const MIN_TITLE: usize = 10;
/// How many blocks can stand above the text. In a poem or a list no block may be long.
const MAX_TOP: usize = 6;

/// How the names of months start in some languages with Latin letters.
const MONTHS: [&str; 36] = [
    "jan", "ene", "gen", "feb", "fev", "fév", "mar", "mär", "maa", "apr", "abr", "avr", "may",
    "mai", "maj", "mei", "mag", "jun", "jui", "giu", "jul", "lug", "aug", "ago", "aoû", "sep",
    "set", "oct", "okt", "out", "ott", "nov", "dec", "déc", "dez", "dic",
];

/// Only looks above the second long paragraph, because the first may be the introduction. `dates` are
/// those that the data of the page gives. The reader shows no other date, so other ones stay.
pub(super) fn drop_heading_lines(
    blocks: &mut Vec<Block>,
    title: &str,
    dates: &[Timestamp],
    authors: &[String],
) {
    let is_text = |block: &Block| count(&text_of(block)) >= MIN_TEXT;
    let texts = (0..blocks.len()).filter(|place| is_text(&blocks[*place]));
    let Some(end) = texts.take(2).last() else {
        return;
    };
    let title = letters(title);
    let is_date = |block: &Block| {
        let day = day_in(block, authors);
        day.is_some_and(|day| dates.iter().any(|date| is_near(&day, *date)))
    };
    // When dates follow later, they say when each entry of a list is from.
    let mut may_be_date = blocks[..end.min(MAX_TOP)].iter().any(is_date)
        && !blocks[end..]
            .iter()
            .any(|block| day_in(block, authors).is_some());
    let mut found_date = false;
    let mut place = 0;
    blocks.retain(|block| {
        place += 1;
        if place > end.min(MAX_TOP) {
            return true;
        }
        if may_be_date && is_date(block) {
            found_date = true;
            return false;
        }
        // A second date only belongs to the article when it is right after the first.
        may_be_date &= !found_date;
        !is_title(block, &title)
    });
}

fn is_title(block: &Block, title: &str) -> bool {
    let is_line = matches!(
        block.kind,
        BlockKind::Paragraph { .. } | BlockKind::Heading { .. }
    );
    is_line && title.len() >= MIN_TITLE && letters_of(block) == title
}

/// A year, and the other numbers beside it.
type Day = (i16, Vec<i8>);

/// The date in a line that is mostly one date, such as "Updated: 27.12.2026 | 20:03", also after the
/// name of the author. Has no number that is not in a date or a time.
fn day_in(block: &Block, authors: &[String]) -> Option<Day> {
    if !matches!(block.kind, BlockKind::Paragraph { .. }) {
        return None;
    }
    let text = text_of(block);
    if !text.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut text = text.to_lowercase();
    for author in authors {
        text = text.replace(&author.to_lowercase(), " ");
    }
    let numbers = text.split(|c: char| !c.is_ascii_digit());
    let numbers: Vec<_> = numbers.filter(|number| !number.is_empty()).collect();
    let (years, rest): (Vec<&str>, Vec<&str>) = numbers.iter().partition(|number| {
        number.len() == 4 && (number.starts_with("19") || number.starts_with("20"))
    });
    let year = years.first()?;
    let digits: usize = numbers.iter().map(|number| number.len()).sum();
    let is_date = years.iter().all(|other| other == year)
        // Day, month and year, or the name of the month.
        && (numbers.len() > 2 || numbers.len() > 1 && has_month(&text))
        && rest.iter().all(|number| number.len() <= 2)
        && digits * 10 >= count(&text) * 3;
    let rest = rest.iter().filter_map(|number| number.parse().ok());
    is_date.then_some((year.parse().ok()?, rest.collect()))
}

/// Whether a line can be about this date. It may be a day off, because of time zones.
fn is_near((year, numbers): &Day, date: Timestamp) -> bool {
    [-24, 0, 24].into_iter().any(|hours| {
        let date = date.checked_add(SignedDuration::from_hours(hours));
        let day = date.map(|date| Offset::UTC.to_datetime(date));
        day.is_ok_and(|day| day.year() == *year && numbers.contains(&day.day()))
    })
}

/// Whether a word is the name of a month. Those are short.
fn has_month(text: &str) -> bool {
    let words = text.split(|c: char| !c.is_alphabetic());
    let mut words = words.filter(|word| word.len() <= 12);
    words.any(|word| MONTHS.iter().any(|month| word.starts_with(month)))
}
