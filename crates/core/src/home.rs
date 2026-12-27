//! What Home shows, and the rules of the daily set. The queries are in `store`.

use std::fmt;
use std::str::FromStr;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use uuid::Uuid;

use crate::store::ArticleSummary;

/// How many picks a day starts with, and how many "show more" adds.
pub const PICKS: u32 = 10;
/// How many days a pick stays in Priority, counting the day it was picked.
const PICK_DAYS: i32 = 3;
/// How many articles one page of a list holds.
pub const PAGE: u32 = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Home {
    /// The daily set, without what is done. Newest first.
    pub priority: Vec<ArticleSummary>,
    /// One page of everything else.
    pub rest: Page,
    /// Whether `more_priority` would add anything.
    pub can_show_more: bool,
}

/// Part of a list, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub items: Vec<ArticleSummary>,
    /// Where the next page starts. `None` on the last one.
    pub next: Option<Cursor>,
}

/// Why an article is in Priority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    ImportantFeed,
}

/// The last article of a page. The next page starts after it, even when that article has left the
/// list or new ones have arrived. As text it can go to the UI and back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub(crate) sort_date: Timestamp,
    pub(crate) id: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a place in a list")]
pub struct InvalidCursor;

impl fmt::Display for Cursor {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}_{}", self.sort_date, self.id)
    }
}

impl FromStr for Cursor {
    type Err = InvalidCursor;

    fn from_str(text: &str) -> Result<Self, InvalidCursor> {
        let (sort_date, id) = text.split_once('_').ok_or(InvalidCursor)?;
        Ok(Cursor {
            sort_date: sort_date.parse().map_err(|_| InvalidCursor)?,
            id: id.parse().map_err(|_| InvalidCursor)?,
        })
    }
}

/// Whether the daily set of `day` still counts on `today`. Travelling west can turn the date back by
/// one day, and that must not give a second set. A set of a later day comes from a wrong clock.
pub(crate) fn is_current(day: Date, today: Date) -> bool {
    (today..=today.saturating_add(1.day())).contains(&day)
}

/// Picks of this day and earlier have left Priority.
pub(crate) fn expired_day(today: Date) -> Date {
    today.saturating_sub(PICK_DAYS.days())
}
