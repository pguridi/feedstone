//! Reads the dates that pages and feeds write.

use jiff::fmt::{rfc2822, temporal};
use jiff::{Timestamp, civil, tz::Offset};

use super::metadata::ArticleDate;

/// Longest text read as a date, in bytes.
const MAX_DATE: usize = 100;

/// Reads a date, forgiving common mistakes. Without a time zone that is certain it is read as UTC.
/// Then, or without a time, it is not exact.
pub(crate) fn read_date(text: &str) -> Option<ArticleDate> {
    let text = text.trim();
    if text.len() > MAX_DATE {
        return None;
    }
    // The day of the week is often wrong or written in full.
    let text = text.split_once(", ").map_or(text, |(_, date)| date);
    if let Ok(at) = text.parse::<Timestamp>() {
        return Some(ArticleDate { at, exact: true });
    }
    // As in `10:00:00 +0100 (CET)`.
    let text = text.split_once('(').map_or(text, |(date, _)| date).trim();
    let (local, zone) = text
        .rsplit_once(' ')
        .and_then(|(local, name)| Some((local, zone(name)?)))
        .unwrap_or((text, None));
    let exact = zone.is_some() && local.contains(':');
    let local = local_date(local)?;
    let at = zone.unwrap_or(Offset::UTC).to_timestamp(local).ok()?;
    Some(ArticleDate { at, exact })
}

/// The last word of a date as a time zone, if it is one. Names that the RSS standard does not have,
/// such as `CET`, give `Some(None)`.
fn zone(name: &str) -> Option<Option<Offset>> {
    if name.starts_with(['+', '-']) {
        let zone = temporal::DateTimeParser::new().parse_time_zone(name);
        return Some(zone.and_then(|zone| zone.to_fixed_offset()).ok());
    }
    let hours = match name.to_ascii_uppercase().as_str() {
        "Z" | "UT" | "UTC" | "GMT" => 0,
        "EDT" => -4,
        "EST" | "CDT" => -5,
        "CST" | "MDT" => -6,
        "MST" | "PDT" => -7,
        "PST" => -8,
        _ => {
            let is_name = name.starts_with(|c: char| c.is_ascii_alphabetic());
            return is_name.then_some(None);
        }
    };
    Some(Some(Offset::constant(hours)))
}

/// A date without a time zone, as in `2026-12-27 10:00:00`, `27 Dec 2026 10:00` or
/// `27 December 2026`.
fn local_date(text: &str) -> Option<civil::DateTime> {
    if let Ok(date) = text.parse() {
        return Some(date);
    }
    let words = text.split_whitespace().map(|word| {
        let is_long_name = word.len() > 3 && word.bytes().all(|c| c.is_ascii_alphabetic());
        if is_long_name { &word[..3] } else { word }
    });
    let text = words.collect::<Vec<_>>().join(" ");
    let parser = rfc2822::DateTimeParser::new();
    [" +0000", " 00:00:00 +0000"].iter().find_map(|end| {
        let at = parser.parse_timestamp(format!("{text}{end}")).ok()?;
        Some(Offset::UTC.to_datetime(at))
    })
}
