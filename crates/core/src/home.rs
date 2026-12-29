//! What Home shows, and the rules of the daily set. The queries are in `store`.

use std::fmt;
use std::str::FromStr;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use serde::Serialize;
use uuid::Uuid;

use crate::store::ArticleSummary;

/// How many picks the set of a day is filled up to, and how many "show more" adds.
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
    /// What the first page of `articles_in` stands for, to give to `done_all`. `None` otherwise.
    pub moment: Option<Moment>,
}

/// How far the arrivals of articles in lists had got. As text it can go to the UI and back. It holds
/// until the store is closed. No time, because a clock can stand still or go back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment(pub(crate) i64);

/// Why an article is in Priority. A pick stays when its reason is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    ImportantFeed,
    /// The chosen topic, by its ID. It is always one of our list, never words of an article.
    Topic(&'static str),
}

/// The last article of a page. The next page starts after it, even when that article has left the
/// list or new ones have arrived. As text it can go to the UI and back.
///
/// `Store::save_page` can change the date of an article and so its place. A list that was loaded
/// before may then show it twice or not at all, until it is loaded again from the start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub(crate) sort_date: Timestamp,
    pub(crate) id: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a place or moment of a list")]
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

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for Moment {
    type Err = InvalidCursor;

    fn from_str(text: &str) -> Result<Self, InvalidCursor> {
        text.parse().map(Moment).map_err(|_| InvalidCursor)
    }
}

/// What was first picked on this day or earlier has left Priority.
pub(crate) fn expired_day(today: Date) -> Date {
    today.saturating_sub(PICK_DAYS.days())
}
