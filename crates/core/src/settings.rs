//! The user's settings, their limits and defaults. `store` keeps them.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value;

// The limits of the reader settings. The UI gets them as `readerLimits`.
pub const SIZE: (f64, f64) = (14.0, 26.0);
pub const WIDTH: (f64, f64) = (48.0, 90.0);
pub const SPACING: (f64, f64) = (1.3, 2.0);
/// How slow and how fast episodes play.
pub const SPEED: (f64, f64) = (0.5, 3.0);

/// The most closed folders that are kept, and the most characters of the ID of one.
const CLOSED: (usize, usize) = (10_000, 64);

/// Serialized, it has the form that the UI uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Settings {
    #[cfg_attr(feature = "ts", ts(inline))]
    pub language: Language,
    #[cfg_attr(feature = "ts", ts(inline))]
    pub theme: Theme,
    #[cfg_attr(feature = "ts", ts(inline))]
    pub layout: Layout,
    #[cfg_attr(feature = "ts", ts(inline))]
    pub reader: ReaderSettings,
    /// Whether the app looks for updates by itself.
    pub check_updates: bool,
    /// The languages that the user reads, each once. Empty until they choose.
    pub reading: Vec<ReadingLanguage>,
    /// How often feeds are checked that have no choice of their own.
    pub interval: Interval,
    /// The IDs of the folders that are closed in the tree, each once.
    #[serde(default)]
    pub closed_folders: Vec<String>,
    /// Whether the app stays open without a window, to look for new articles.
    #[serde(default = "keeps_running")]
    pub keep_running: bool,
    /// How fast episodes play.
    #[serde(default = "usual_speed")]
    pub playback_speed: f64,
    /// Whether lists show a small picture beside an article. Without, none is loaded for them.
    #[serde(default = "shows_pictures")]
    pub list_pictures: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: Language::default(),
            theme: Theme::default(),
            layout: Layout::default(),
            reader: ReaderSettings::default(),
            check_updates: true,
            reading: vec![],
            interval: Interval::default(),
            closed_folders: vec![],
            keep_running: keeps_running(),
            playback_speed: usual_speed(),
            list_pictures: shows_pictures(),
        }
    }
}

fn keeps_running() -> bool {
    true
}

fn usual_speed() -> f64 {
    1.0
}

fn shows_pictures() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// The language of the system.
    #[default]
    Auto,
    En,
    Es,
    Pt,
}

/// A language in which the starter lists have feeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ReadingLanguage {
    En,
    Es,
    Pt,
}

impl ReadingLanguage {
    /// The one of a language tag such as `es` or `pt-BR`.
    pub fn of(tag: &str) -> Option<ReadingLanguage> {
        let language = tag.split(['-', '_']).next()?;
        match language.to_ascii_lowercase().as_str() {
            "en" => Some(ReadingLanguage::En),
            "es" => Some(ReadingLanguage::Es),
            "pt" => Some(ReadingLanguage::Pt),
            _ => None,
        }
    }
}

/// How often to check a feed for new articles. Stored under these names, in the settings and for a
/// feed. An unknown name counts as not chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Interval {
    /// By how often the feed posts.
    #[default]
    Automatic,
    M15,
    M30,
    H1,
    H3,
    H12,
    H24,
}

/// The automatic interval of a feed whose posts do not tell one.
pub(crate) const NOT_MEASURED: Duration = Duration::from_mins(30);
/// The limits of the automatic interval.
const AUTOMATIC: (Duration, Duration) = (Duration::from_mins(15), Duration::from_hours(24));

/// The fewest dated posts that tell how often a feed posts, and how many of the last are looked at.
const POSTS: (usize, usize) = (3, 11);

/// The automatic interval: a quarter of the usual gap between the last posts. `None` when too few
/// have a date. Posts of one moment count once, and those of the future not at all.
pub(crate) fn automatic(
    posts: impl Iterator<Item = Timestamp>,
    now: Timestamp,
) -> Option<Duration> {
    let (fewest, most) = POSTS;
    let mut posts: Vec<_> = posts.filter(|at| *at <= now).collect();
    posts.sort_unstable_by_key(|at| Reverse(*at));
    posts.dedup();
    posts.truncate(most);
    if posts.len() < fewest {
        return None;
    }
    let gaps = posts.windows(2).map(|pair| pair[1].duration_until(pair[0]));
    let mut gaps: Vec<_> = gaps.map(SignedDuration::unsigned_abs).collect();
    gaps.sort_unstable();
    let (min, max) = AUTOMATIC;
    Some((gaps[gaps.len() / 2] / 4).clamp(min, max))
}

/// The interval that applies to a feed: its own choice, or else that of the app. `measured` is the
/// automatic one, when there is one. A pause and the wait after a failure are not part of this.
pub fn in_use(feed: Option<Interval>, app: Interval, measured: Option<Duration>) -> Duration {
    match feed.unwrap_or(app) {
        Interval::Automatic => {
            let (min, max) = AUTOMATIC;
            measured.unwrap_or(NOT_MEASURED).clamp(min, max)
        }
        Interval::M15 => Duration::from_mins(15),
        Interval::M30 => Duration::from_mins(30),
        Interval::H1 => Duration::from_hours(1),
        Interval::H3 => Duration::from_hours(3),
        Interval::H12 => Duration::from_hours(12),
        Interval::H24 => Duration::from_hours(24),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    OneList,
    ThreePanes,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReaderSettings {
    #[cfg_attr(feature = "ts", ts(inline))]
    pub font: Font,
    /// In pixels.
    pub size: f64,
    /// In characters.
    pub width: f64,
    /// Line height.
    pub spacing: f64,
    #[cfg_attr(feature = "ts", ts(inline))]
    pub background: Background,
}

impl Default for ReaderSettings {
    fn default() -> Self {
        ReaderSettings {
            font: Font::default(),
            size: 18.0,
            width: 66.0,
            spacing: 1.6,
            background: Background::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Font {
    #[default]
    Serif,
    SerifAlt,
    Sans,
    Mono,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Background {
    #[default]
    Auto,
    White,
    Sepia,
    Night,
}

impl Settings {
    /// Reads stored settings. A value that is missing, damaged or from another version of the app
    /// becomes its default, and the others are kept.
    pub(crate) fn from_stored(json: &str) -> Settings {
        let stored: Value = serde_json::from_str(json).unwrap_or_default();
        let reader = &stored["reader"];
        let default = ReaderSettings::default();
        let settings = Settings {
            language: field(&stored, "language", Language::default()),
            theme: field(&stored, "theme", Theme::default()),
            layout: field(&stored, "layout", Layout::default()),
            reader: ReaderSettings {
                font: field(reader, "font", default.font),
                size: field(reader, "size", default.size),
                width: field(reader, "width", default.width),
                spacing: field(reader, "spacing", default.spacing),
                background: field(reader, "background", default.background),
            },
            check_updates: field(&stored, "check_updates", true),
            // One that is unknown does not hide the others.
            reading: field(&stored, "reading", Vec::<Value>::new())
                .iter()
                .filter_map(|language| ReadingLanguage::deserialize(language).ok())
                .collect(),
            interval: field(&stored, "interval", Interval::default()),
            closed_folders: field(&stored, "closed_folders", Vec::<Value>::new())
                .iter()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect(),
            keep_running: field(&stored, "keep_running", keeps_running()),
            playback_speed: field(&stored, "playback_speed", usual_speed()),
            list_pictures: field(&stored, "list_pictures", shows_pictures()),
        };
        settings.within_limits()
    }

    pub(crate) fn within_limits(mut self) -> Settings {
        let limit = |value: &mut f64, (min, max), default| {
            *value = if value.is_nan() {
                default
            } else {
                value.clamp(min, max)
            };
        };
        let default = ReaderSettings::default();
        limit(&mut self.reader.size, SIZE, default.size);
        limit(&mut self.reader.width, WIDTH, default.width);
        limit(&mut self.reader.spacing, SPACING, default.spacing);
        limit(&mut self.playback_speed, SPEED, usual_speed());
        self.reading.sort_unstable();
        self.reading.dedup();
        let (most, longest) = CLOSED;
        let mut seen = HashSet::new();
        self.closed_folders.retain(|id| {
            !id.is_empty() && id.chars().nth(longest).is_none() && seen.insert(id.clone())
        });
        self.closed_folders.truncate(most);
        self
    }
}

fn field<'a, T: Deserialize<'a>>(object: &'a Value, name: &str, default: T) -> T {
    T::deserialize(&object[name]).unwrap_or(default)
}
