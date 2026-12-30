//! Which app this is. It is fixed when the app is built, and everything else asks here.

use serde::Serialize;
use tauri::Config;
#[cfg(test)]
use ts_rs::TS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Releases, from the branch `main`.
    Stable,
    /// A build of every push to the branch `develop`.
    Dev,
    /// Built on somebody's own computer.
    Local,
}

impl Channel {
    /// The identifier decides, because the system also names the data folder after it. So no app can
    /// follow one channel and keep its data in the folder of another.
    pub fn of(config: &Config) -> Channel {
        match config.identifier.as_str() {
            "dev.feedstone.app" => Channel::Stable,
            "dev.feedstone.app.dev" => Channel::Dev,
            _ => Channel::Local,
        }
    }

    /// Whether the app takes updates. So far they are only made for macOS.
    pub fn has_updates(self) -> bool {
        self != Channel::Local && cfg!(target_os = "macos")
    }

    /// Whether the app can use a sync server. The stable one can once Apple signs the apps: until then
    /// macOS could ask for the password again after each update.
    pub fn has_sync(self) -> bool {
        self != Channel::Stable
    }

    /// Whether the app offers AI. Only local builds do, until something uses it.
    pub fn has_ai(self) -> bool {
        self == Channel::Local
    }
}
