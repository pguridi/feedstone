//! The user's settings, their limits and defaults. `store` keeps them.

use serde::{Deserialize, Serialize};
use serde_json::Value;

// The limits of the reader settings. The UI gets them as `readerLimits`.
pub const SIZE: (f64, f64) = (14.0, 26.0);
pub const WIDTH: (f64, f64) = (48.0, 90.0);
pub const SPACING: (f64, f64) = (1.3, 2.0);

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
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: Language::default(),
            theme: Theme::default(),
            layout: Layout::default(),
            reader: ReaderSettings::default(),
            check_updates: true,
        }
    }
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
        self
    }
}

fn field<'a, T: Deserialize<'a>>(object: &'a Value, name: &str, default: T) -> T {
    T::deserialize(&object[name]).unwrap_or(default)
}
