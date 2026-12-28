//! Opening the app when the user logs in.
//!
//! The UI only says yes or no. Which program starts, and where that is written, comes from the app.

use std::{
    ffi::{OsStr, OsString},
    io,
    sync::{Arc, Mutex},
};

use tauri::Config;

use crate::{api::ErrorCode, backend::lock};

#[cfg(target_os = "macos")]
pub use macos::LaunchAgent;

/// The argument that starts the app without a window.
const HIDDEN: &str = "--hidden";

/// Whether these arguments of the program, with its name in front, ask for no window.
pub fn is_hidden(args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> bool {
    args.into_iter().skip(1).any(|arg| arg.as_ref() == HIDDEN)
}

/// The arguments for a restart that the user asks for. They want to see the app again, however it was
/// started.
pub fn to_be_seen(args: Vec<OsString>) -> Vec<OsString> {
    args.into_iter().filter(|arg| arg != HIDDEN).collect()
}

/// How a system opens the app at login.
pub trait Login: Send + Sync {
    /// Whether the app opens at the next login, as far as it can know.
    fn is_on(&self) -> bool;
    /// `Unsupported` when the app may not be where it is now after a restart of the computer.
    fn set(&self, on: bool) -> io::Result<()>;
    /// Goes on with this program when the one that opened at login was moved. For each start.
    fn follow(&self) -> io::Result<()>;
}

/// What the commands work with.
pub struct AtLogin {
    /// `None` where the app cannot open at login.
    login: Option<Arc<dyn Login>>,
    /// Held while it is looked at or changed, because commands run at the same time.
    turn: Mutex<()>,
}

impl AtLogin {
    pub fn new(login: Option<Arc<dyn Login>>) -> AtLogin {
        AtLogin {
            login,
            turn: Mutex::default(),
        }
    }

    /// `not_allowed` where the app cannot open at login, so that the UI shows no switch.
    pub fn is_on(&self) -> Result<bool, ErrorCode> {
        self.with(|login| Ok(login.is_on()))
    }

    /// Answers with what is true afterwards.
    pub fn set(&self, on: bool) -> Result<bool, ErrorCode> {
        self.with(|login| {
            login.set(on).map_err(|error| match error.kind() {
                io::ErrorKind::Unsupported => ErrorCode::Refused,
                _ => ErrorCode::Storage,
            })?;
            Ok(login.is_on())
        })
    }

    /// A failure is not shown: nobody asked, and the settings say that it is off.
    pub fn follow(&self) {
        let _ = self.with(|login| login.follow().map_err(|_| ErrorCode::Storage));
    }

    fn with<T>(
        &self,
        act: impl FnOnce(&dyn Login) -> Result<T, ErrorCode>,
    ) -> Result<T, ErrorCode> {
        let login = self.login.as_ref().ok_or(ErrorCode::NotAllowed)?;
        let _turn = lock(&self.turn);
        act(&**login)
    }
}

/// That of the system, for an installed app of a channel. Only for the real app: it leads to the
/// folder of whoever uses this computer.
#[cfg(target_os = "macos")]
pub fn of_this_app(config: &Config) -> Option<Arc<dyn Login>> {
    // An app made to try updates has the name of an installed one, and must not take its place.
    if cfg!(feature = "update-trial") {
        return None;
    }
    let program = std::env::current_exe().ok()?;
    let agent = LaunchAgent::of(config, &std::env::home_dir()?, program)?;
    Some(Arc::new(agent))
}

/// Not on other systems yet.
#[cfg(not(target_os = "macos"))]
pub fn of_this_app(_: &Config) -> Option<Arc<dyn Login>> {
    None
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        fs::{self, DirBuilder, File},
        io::{self, Cursor, Read, Write},
        os::unix::fs::{DirBuilderExt, OpenOptionsExt},
        path::{Path, PathBuf},
    };

    use plist::{Dictionary, Value};
    use tauri::Config;

    use super::{HIDDEN, Login};
    use crate::channel::Channel;

    /// Ours has less than a kilobyte.
    const MAX_FILE: u64 = 64 * 1024;

    /// A file that macOS reads when the user logs in. Nothing here starts or stops a program.
    ///
    /// Its name is that of the app, so the switch in the settings decides about it, whoever wrote it.
    /// Without a click it only changes when it is exactly as the app wrote it.
    pub struct LaunchAgent {
        /// Normally `~/Library/LaunchAgents`. It may be a link to another folder.
        pub folder: PathBuf,
        /// That of the app, so that each channel has a file of its own.
        pub identifier: String,
        pub program: PathBuf,
    }

    impl LaunchAgent {
        /// `None` for a local build, and for a program that is not inside an app: it changes or goes
        /// away all the time.
        pub(super) fn of(config: &Config, home: &Path, program: PathBuf) -> Option<LaunchAgent> {
            let app = program.ancestors().nth(3)?;
            let is_app = program.is_absolute()
                && program.parent()?.ends_with("Contents/MacOS")
                && app.extension()? == "app";
            if Channel::of(config) == Channel::Local || !is_app || !home.is_absolute() {
                return None;
            }
            Some(LaunchAgent {
                folder: home.join("Library/LaunchAgents"),
                identifier: config.identifier.clone(),
                program,
            })
        }

        fn file(&self) -> PathBuf {
            self.folder.join(format!("{}.plist", self.identifier))
        }

        /// What the file says when the app writes it.
        fn content(&self, program: &str) -> Dictionary {
            let list =
                |items: &[&str]| Value::Array(items.iter().map(|&item| item.into()).collect());
            let mut content = Dictionary::new();
            content.insert("Label".into(), self.identifier.as_str().into());
            content.insert("ProgramArguments".into(), list(&[program, HIDDEN]));
            content.insert("RunAtLoad".into(), true.into());
            // Otherwise macOS slows it down as work that nobody waits for.
            content.insert("ProcessType".into(), "Interactive".into());
            // System Settings shows the name of the app.
            let app = list(&[&self.identifier]);
            content.insert("AssociatedBundleIdentifiers".into(), app);
            content
        }

        /// What the file says, also when a link leads to it, as macOS does. `None` for anything else
        /// than a small list of settings.
        fn read(&self) -> Option<Dictionary> {
            let file = self.file();
            // Opening something else, such as a pipe, could wait for good.
            if !fs::metadata(&file).ok()?.is_file() {
                return None;
            }
            let mut text = Vec::new();
            let file = File::open(file).ok()?;
            file.take(MAX_FILE).read_to_end(&mut text).ok()?;
            Value::from_reader(Cursor::new(text))
                .ok()?
                .into_dictionary()
        }

        /// macOS moves a new download to such a place each time that it opens it, until the user moves
        /// the app.
        fn is_passing(&self) -> bool {
            let mut parts = self.program.components();
            parts.any(|part| part.as_os_str() == "AppTranslocation")
        }

        /// Puts a whole new file in its place, so that macOS never reads half of one. A link there is
        /// replaced, and what it leads to stays.
        fn write(&self) -> io::Result<()> {
            if self.is_passing() {
                return Err(io::ErrorKind::Unsupported.into());
            }
            let program = self.program.to_str().ok_or(io::ErrorKind::InvalidData)?;
            let mut text = Vec::new();
            Value::Dictionary(self.content(program))
                .to_writer_xml(&mut text)
                .map_err(io::Error::other)?;
            let mut folder = DirBuilder::new();
            folder.recursive(true).mode(0o755).create(&self.folder)?;
            // macOS reads only names that end in `.plist`.
            let new = self.folder.join(format!(".{}.new", self.identifier));
            // From a crash.
            let _ = fs::remove_file(&new);
            let written = File::options()
                .write(true)
                .create_new(true)
                // macOS ignores a file that others can write.
                .mode(0o644)
                .open(&new)
                .and_then(|mut file| {
                    file.write_all(&text)?;
                    file.sync_all()
                })
                .and_then(|()| fs::rename(&new, self.file()));
            if written.is_err() {
                let _ = fs::remove_file(&new);
            }
            written
        }
    }

    /// The program that the file starts. macOS takes `Program` before the list.
    fn program_of(content: &Dictionary) -> Option<&str> {
        match content.get("Program") {
            Some(program) => program,
            None => content.get("ProgramArguments")?.as_array()?.first()?,
        }
        .as_string()
    }

    impl Login for LaunchAgent {
        /// Whether the file starts this app, or another copy of it, also when the user changed the file.
        /// System Settings can turn it off too, and says so to nobody.
        fn is_on(&self) -> bool {
            let Some(content) = self.read() else {
                return false;
            };
            let is = |key| content.get(key).and_then(Value::as_boolean) == Some(true);
            let label = content.get("Label").and_then(Value::as_string);
            let program = program_of(&content).map(Path::new);
            label == Some(&self.identifier)
                && is("RunAtLoad")
                && !is("Disabled")
                && program.is_some_and(|program| {
                    program.file_name() == self.program.file_name() && program.is_file()
                })
        }

        fn set(&self, on: bool) -> io::Result<()> {
            if on {
                return self.write();
            }
            match fs::remove_file(self.file()) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        }

        /// Not while the old program is still there: whoever tries another copy of the app keeps the
        /// one that they chose.
        fn follow(&self) -> io::Result<()> {
            let Some(content) = self.read() else {
                return Ok(());
            };
            let is_moved = program_of(&content).is_some_and(|program| {
                // Not when it only cannot be looked at now.
                let is_gone = matches!(Path::new(program).try_exists(), Ok(false));
                content == self.content(program) && is_gone
            });
            // A link was made by the user.
            if is_moved && !self.file().is_symlink() && !self.is_passing() {
                self.write()?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_whole_argument_hides_the_window() {
        assert!(is_hidden(["feedstone", "--hidden"]));
        assert!(is_hidden(["feedstone", "-psn_0_1", "--hidden"]));
        let others: [&[&str]; 5] = [
            &[],
            &["feedstone"],
            // The name of the program is no argument.
            &["--hidden"],
            &["feedstone", "--hidden=no"],
            &["feedstone", "hidden"],
        ];
        for args in others {
            assert!(!is_hidden(args), "{args:?}");
        }
    }

    #[test]
    fn a_restart_drops_only_that_argument() {
        let args = |args: &[&str]| args.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            to_be_seen(args(&["feedstone", "--hidden", "--other"])),
            args(&["feedstone", "--other"])
        );
        assert_eq!(to_be_seen(args(&["feedstone"])), args(&["feedstone"]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_an_installed_app_of_a_channel_can_open_at_login() {
        use std::path::Path;

        use tauri::test::MockRuntime;

        let mut config = crate::context::<MockRuntime>().config().clone();
        let home = Path::new("/Users/somebody");
        let app = "/Applications/feedstone Dev.app/Contents/MacOS/feedstone";
        let mut of = |identifier: &str, home: &Path, program: &str| {
            config.identifier = identifier.into();
            LaunchAgent::of(&config, home, program.into())
        };
        for identifier in ["dev.feedstone.app", "dev.feedstone.app.dev"] {
            let agent = of(identifier, home, app).unwrap();
            assert_eq!(agent.folder, home.join("Library/LaunchAgents"));
            assert_eq!(agent.identifier, identifier);
            assert_eq!(agent.program, Path::new(app));
            for bare in [
                "/Users/somebody/feedstone/target/debug/feedstone",
                "/Applications/feedstone/Contents/MacOS/feedstone",
                "/Applications/feedstone.app/feedstone",
                "feedstone.app/Contents/MacOS/feedstone",
            ] {
                assert!(of(identifier, home, bare).is_none(), "{bare}");
            }
            assert!(of(identifier, Path::new(""), app).is_none());
        }
        // Built on somebody's own computer, also when it is packaged.
        assert!(of("dev.feedstone.app.local", home, app).is_none());
    }
}
