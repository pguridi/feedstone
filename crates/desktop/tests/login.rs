//! Opening the app at login, always in a temporary folder.

mod common;

use std::{io, path::Path, sync::Arc};

use common::{Folder, call, context_without_icon, options, read_text};
use feedstone_desktop::{Login, Options};
use serde_json::{Value, json};
use tauri::{
    App, WebviewWindow, WebviewWindowBuilder,
    test::{MockRuntime, mock_builder},
};

const CHANNELS: [&str; 3] = [
    "dev.feedstone.app",
    "dev.feedstone.app.dev",
    "dev.feedstone.app.local",
];

/// An app that does not run, and its window.
fn app(options: Options, identifier: &str) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let mut context = context_without_icon();
    context.config_mut().identifier = identifier.into();
    let app = feedstone_desktop::build_as(mock_builder(), options, context).unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    (app, window)
}

fn with_login(folder: &Path, login: impl Login + 'static) -> Options {
    Options {
        login: Some(Arc::new(login)),
        ..options(folder)
    }
}

fn is_on(window: &WebviewWindow<MockRuntime>) -> Result<Value, Value> {
    call(window, "launch_at_login", json!({}))
}

fn set(window: &WebviewWindow<MockRuntime>, on: bool) -> Result<Value, Value> {
    call(window, "set_launch_at_login", json!({ "on": on }))
}

/// The folder of a real user is only named by `login.rs`, and only the real app asks for it.
#[test]
fn no_test_can_lead_to_the_real_folder() {
    for identifier in CHANNELS {
        let folder = Folder::new();
        let options = options(&folder.0);
        assert!(options.login.is_none());
        let (_app, window) = app(options, identifier);
        for answer in [is_on(&window), set(&window, true), set(&window, false)] {
            assert_eq!(answer, Err(json!("not_allowed")), "{identifier}");
        }
    }
    let code = |file: &str| {
        let text = read_text(&format!("src/{file}"));
        let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        let lines = code.lines().filter(|line| !line.trim().starts_with("//"));
        lines.collect::<Vec<_>>().join("\n")
    };
    let lib = code("lib.rs");
    assert_eq!(lib.matches("of_this_app").count(), 1);
    let real = lib.split("fn real_options(").nth(1).unwrap();
    let real = real.split("\n}").next().unwrap();
    assert!(real.contains("login: login::of_this_app(config),"));
    // Where it is made, and where the app starts.
    assert_eq!(lib.matches("real_options(").count(), 2);
    assert_eq!(code("login.rs").matches("home_dir()").count(), 1);
}

/// A system that says no, whatever it is asked.
struct Broken(io::ErrorKind);

impl Login for Broken {
    fn is_on(&self) -> bool {
        false
    }

    fn set(&self, _: bool) -> io::Result<()> {
        Err(self.0.into())
    }

    fn follow(&self) -> io::Result<()> {
        Err(self.0.into())
    }
}

#[test]
fn a_failure_has_a_code() {
    for (kind, code) in [
        (io::ErrorKind::Unsupported, "refused"),
        (io::ErrorKind::PermissionDenied, "storage"),
        (io::ErrorKind::NotFound, "storage"),
    ] {
        let folder = Folder::new();
        let (_app, window) = app(with_login(&folder.0, Broken(kind)), CHANNELS[0]);
        assert_eq!(set(&window, true), Err(json!(code)));
        assert_eq!(is_on(&window), Ok(json!(false)));
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        path::PathBuf,
        process::Command,
        thread,
    };

    use feedstone_desktop::LaunchAgent;
    use plist::{Dictionary, Value as Plist};

    use super::*;

    const ID: &str = "dev.feedstone.app";

    /// A computer with an installed app. Nothing in it starts.
    struct Mac(Folder);

    impl Mac {
        fn new() -> Mac {
            let mac = Mac(Folder::new());
            fs::create_dir(mac.agents()).unwrap();
            mac.install("Applications/feedstone.app");
            mac
        }

        fn agents(&self) -> PathBuf {
            self.0.0.join("LaunchAgents")
        }

        fn file(&self) -> PathBuf {
            self.agents().join(format!("{ID}.plist"))
        }

        fn program(&self, app: &str) -> PathBuf {
            self.0.0.join(app).join("Contents/MacOS/feedstone")
        }

        fn install(&self, app: &str) -> PathBuf {
            let program = self.program(app);
            fs::create_dir_all(program.parent().unwrap()).unwrap();
            fs::write(&program, "").unwrap();
            program
        }

        fn agent(&self, app: &str) -> LaunchAgent {
            LaunchAgent {
                folder: self.agents(),
                identifier: ID.into(),
                program: self.program(app),
            }
        }

        fn installed(&self) -> LaunchAgent {
            self.agent("Applications/feedstone.app")
        }

        fn read(&self) -> Dictionary {
            let file = Plist::from_file(self.file()).unwrap();
            file.into_dictionary().unwrap()
        }

        /// Everything in the folder, so that nothing is left there.
        fn names(&self) -> Vec<String> {
            let entries = fs::read_dir(self.agents()).unwrap();
            let name = |entry: io::Result<fs::DirEntry>| entry.unwrap().file_name();
            entries
                .map(|entry| name(entry).into_string().unwrap())
                .collect()
        }

        /// Changes the file as a person could.
        fn edit(&self, change: impl FnOnce(&mut Dictionary)) {
            let mut file = self.read();
            change(&mut file);
            Plist::Dictionary(file).to_file_xml(self.file()).unwrap();
        }
    }

    fn started(program: &Path) -> Plist {
        let program = program.to_str().unwrap();
        Plist::Array(vec![program.into(), "--hidden".into()])
    }

    #[test]
    fn on_writes_what_macos_reads_and_off_removes_it() {
        let mac = Mac::new();
        let agent = mac.installed();
        assert!(!agent.is_on());
        agent.set(false).unwrap();
        for _ in 0..2 {
            agent.set(true).unwrap();
            assert!(agent.is_on());
            assert_eq!(mac.names(), [format!("{ID}.plist")]);
        }
        let mut file = mac.read();
        assert_eq!(file.remove("Label"), Some(ID.into()));
        let program = agent.program.clone();
        assert_eq!(file.remove("ProgramArguments"), Some(started(&program)));
        assert_eq!(file.remove("RunAtLoad"), Some(true.into()));
        assert_eq!(file.remove("ProcessType"), Some("Interactive".into()));
        let app = Plist::Array(vec![ID.into()]);
        assert_eq!(file.remove("AssociatedBundleIdentifiers"), Some(app));
        // Nothing that starts it again after it was quit.
        assert!(file.is_empty(), "{file:?}");
        for _ in 0..2 {
            agent.set(false).unwrap();
            assert!(!agent.is_on());
            assert!(mac.names().is_empty());
        }
    }

    /// Only checks the file. It starts nothing and changes nothing.
    #[test]
    fn the_tool_of_macos_accepts_the_file() {
        let mac = Mac::new();
        mac.install("A & B <c> \"é\"/feedstone.app");
        let agent = mac.agent("A & B <c> \"é\"/feedstone.app");
        agent.set(true).unwrap();
        let output = Command::new("/usr/bin/plutil")
            .arg("-lint")
            .arg(mac.file())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    #[test]
    fn a_path_with_special_letters_survives() {
        for name in ["A & B", "<c>", "\"d\" 'e'", "  two  spaces ", "Año é 日本"] {
            let mac = Mac::new();
            let app = format!("{name}/feedstone.app");
            let program = mac.install(&app);
            let agent = mac.agent(&app);
            agent.set(true).unwrap();
            assert!(agent.is_on(), "{name}");
            assert_eq!(mac.read()["ProgramArguments"], started(&program));
        }
    }

    /// macOS ignores a file that others can write.
    #[test]
    fn only_the_user_can_write_the_file() {
        let mac = Mac::new();
        fs::write(mac.file(), "").unwrap();
        fs::set_permissions(mac.file(), fs::Permissions::from_mode(0o666)).unwrap();
        mac.installed().set(true).unwrap();
        let mode = fs::metadata(mac.file()).unwrap().permissions().mode();
        assert_eq!(mode & 0o022, 0, "{mode:o}");
        assert_eq!(mode & 0o600, 0o600, "{mode:o}");
    }

    #[test]
    fn a_folder_that_does_not_exist_is_made() {
        let mac = Mac::new();
        fs::remove_dir(mac.agents()).unwrap();
        let agent = mac.installed();
        assert!(!agent.is_on());
        agent.set(false).unwrap();
        assert!(!mac.agents().exists());
        agent.set(true).unwrap();
        assert!(agent.is_on());
    }

    /// Many people keep their settings elsewhere and link to them.
    #[test]
    fn a_folder_that_is_a_link_is_followed() {
        let mac = Mac::new();
        fs::remove_dir(mac.agents()).unwrap();
        let real = mac.0.0.join("dotfiles");
        fs::create_dir(&real).unwrap();
        symlink(&real, mac.agents()).unwrap();
        let agent = mac.installed();
        agent.set(true).unwrap();
        assert!(agent.is_on());
        assert!(real.join(format!("{ID}.plist")).is_file());
        assert!(mac.agents().is_symlink());
        agent.set(false).unwrap();
        assert!(!agent.is_on());
    }

    #[test]
    fn a_folder_that_cannot_be_used_is_an_error() {
        // Whoever may do everything can also write here.
        let unwritable = |mac: &Mac| {
            let read_only = fs::Permissions::from_mode(0o500);
            fs::set_permissions(mac.agents(), read_only).unwrap();
        };
        let a_file = |mac: &Mac| {
            fs::remove_dir(mac.agents()).unwrap();
            fs::write(mac.agents(), "").unwrap();
        };
        let to_nowhere = |mac: &Mac| {
            fs::remove_dir(mac.agents()).unwrap();
            symlink(mac.0.0.join("nowhere"), mac.agents()).unwrap();
        };
        let breaks: [&dyn Fn(&Mac); 3] = [&unwritable, &a_file, &to_nowhere];
        for (number, break_it) in breaks.into_iter().enumerate() {
            let mac = Mac::new();
            break_it(&mac);
            let (_app, window) = app(with_login(&mac.0.0, mac.installed()), ID);
            assert_eq!(set(&window, true), Err(json!("storage")), "{number}");
            assert_eq!(is_on(&window), Ok(json!(false)), "{number}");
            // So that the folder can be deleted.
            let _ = fs::set_permissions(mac.agents(), fs::Permissions::from_mode(0o700));
        }
    }

    #[test]
    fn a_link_in_the_place_of_the_file_is_replaced_and_not_followed() {
        let mac = Mac::new();
        let other = mac.0.0.join("other");
        fs::write(&other, "precious").unwrap();
        let agent = mac.installed();
        let precious = || fs::read_to_string(&other).unwrap() == "precious";

        symlink(&other, mac.file()).unwrap();
        assert!(!agent.is_on());
        agent.set(true).unwrap();
        assert!(!mac.file().is_symlink() && agent.is_on() && precious());

        agent.set(false).unwrap();
        symlink(&other, mac.file()).unwrap();
        agent.set(false).unwrap();
        assert!(mac.names().is_empty() && precious());
    }

    /// Also in the place of the new file, before it gets its name.
    #[test]
    fn what_a_crash_or_somebody_left_does_not_matter() {
        let mac = Mac::new();
        let agent = mac.installed();
        let other = mac.0.0.join("other");
        fs::write(&other, "precious").unwrap();
        let new = mac.agents().join(format!(".{ID}.new"));
        for is_link in [false, true] {
            if is_link {
                symlink(&other, &new).unwrap();
            } else {
                fs::write(&new, "half").unwrap();
            }
            agent.set(true).unwrap();
            assert!(agent.is_on());
            assert_eq!(mac.names(), [format!("{ID}.plist")]);
            assert_eq!(fs::read_to_string(&other).unwrap(), "precious");
        }
    }

    /// The name belongs to the app, so a click in its settings decides about the file.
    #[test]
    fn a_strange_file_counts_as_off_and_a_click_replaces_it() {
        let mac = Mac::new();
        let agent = mac.installed();
        let big = " ".repeat(2 << 20);
        for text in ["", "nonsense", "<plist><array/></plist>", &big] {
            fs::write(mac.file(), text).unwrap();
            assert!(!agent.is_on());
            agent.follow().unwrap();
            assert_eq!(fs::read_to_string(mac.file()).unwrap(), text);
            agent.set(true).unwrap();
            assert!(agent.is_on());
            fs::write(mac.file(), text).unwrap();
            agent.set(false).unwrap();
            assert!(mac.names().is_empty());
        }
        // One that would never end. Opening it would wait for good.
        let made = Command::new("/usr/bin/mkfifo").arg(mac.file()).status();
        assert!(made.unwrap().success());
        assert!(!agent.is_on());
        agent.follow().unwrap();
        agent.set(true).unwrap();
        assert!(agent.is_on());
    }

    #[test]
    fn a_folder_in_the_place_of_the_file_is_left_alone() {
        let mac = Mac::new();
        let agent = mac.installed();
        fs::create_dir(mac.file()).unwrap();
        fs::write(mac.file().join("inside"), "").unwrap();
        assert!(!agent.is_on());
        assert!(agent.set(true).is_err());
        assert!(agent.set(false).is_err());
        assert_eq!(mac.names(), [format!("{ID}.plist")]);
        assert!(mac.file().join("inside").exists());
    }

    type Change = fn(&mut Dictionary);

    /// The switch says what happens at the next login.
    #[test]
    fn a_file_that_the_user_changed_counts_for_what_it_does() {
        let changes: [(&str, bool, Change); 9] = [
            ("one more setting", true, |file| {
                file.insert("Nice".into(), 5.into());
            }),
            ("with a window", true, |file| {
                let arguments = file["ProgramArguments"].as_array().unwrap();
                let program = arguments[0].clone();
                file.insert("ProgramArguments".into(), Plist::Array(vec![program]));
            }),
            ("not at login", false, |file| {
                file.insert("RunAtLoad".into(), false.into());
            }),
            ("disabled", false, |file| {
                file.insert("Disabled".into(), true.into());
            }),
            ("another job", false, |file| {
                file.insert("Label".into(), "com.example".into());
            }),
            ("another program", false, |file| {
                file.insert("ProgramArguments".into(), started(Path::new("/bin/ls")));
            }),
            // macOS starts this one, whatever the list says.
            ("another program before the list", false, |file| {
                file.insert("Program".into(), "/bin/ls".into());
            }),
            ("a program that is no text", false, |file| {
                file.insert("Program".into(), 5.into());
            }),
            ("no program", false, |file| {
                file.remove("ProgramArguments");
            }),
        ];
        for (what, is_on, change) in changes {
            let mac = Mac::new();
            let agent = mac.installed();
            agent.set(true).unwrap();
            mac.edit(change);
            assert_eq!(agent.is_on(), is_on, "{what}");
            // A start never touches it, wherever the app is now.
            let before = fs::read(mac.file()).unwrap();
            fs::rename(
                mac.0.0.join("Applications/feedstone.app"),
                mac.0.0.join("feedstone.app"),
            )
            .unwrap();
            mac.agent("feedstone.app").follow().unwrap();
            assert_eq!(fs::read(mac.file()).unwrap(), before, "{what}");
        }
    }

    #[test]
    fn a_moved_app_corrects_the_path_when_it_starts() {
        let mac = Mac::new();
        mac.installed().set(true).unwrap();
        let (old, new) = ("Applications/feedstone.app", "Applications/Read/news.app");
        fs::create_dir(mac.0.0.join("Applications/Read")).unwrap();
        fs::rename(mac.0.0.join(old), mac.0.0.join(new)).unwrap();
        let agent = mac.agent(new);
        assert!(!agent.is_on(), "macOS would find nothing there");

        // As the real app does it.
        let folder = Folder::new();
        let (app, window) = app(with_login(&folder.0, mac.agent(new)), ID);
        feedstone_desktop::start(app.handle());
        assert_eq!(is_on(&window), Ok(json!(true)));
        assert_eq!(mac.read()["ProgramArguments"], started(&agent.program));
        assert_eq!(mac.names(), [format!("{ID}.plist")]);
    }

    /// Whoever made the link looks after what it leads to.
    #[test]
    fn a_start_leaves_a_link_alone() {
        let mac = Mac::new();
        mac.installed().set(true).unwrap();
        let real = mac.0.0.join("ours.plist");
        fs::rename(mac.file(), &real).unwrap();
        symlink(&real, mac.file()).unwrap();
        let before = fs::read(&real).unwrap();
        fs::rename(
            mac.0.0.join("Applications/feedstone.app"),
            mac.0.0.join("feedstone.app"),
        )
        .unwrap();
        mac.agent("feedstone.app").follow().unwrap();
        assert!(mac.file().is_symlink());
        assert_eq!(fs::read(&real).unwrap(), before);
    }

    /// It may still be there, and only cannot be seen now.
    #[test]
    fn a_start_takes_over_only_when_the_old_app_is_surely_gone() {
        let mac = Mac::new();
        mac.install("Downloads/feedstone.app");
        mac.installed().set(true).unwrap();
        let before = fs::read(mac.file()).unwrap();
        let folder = mac.0.0.join("Applications");
        let mode = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
        mode(0o000);
        let followed = mac.agent("Downloads/feedstone.app").follow();
        // So that the folder can be deleted.
        mode(0o700);
        followed.unwrap();
        assert_eq!(fs::read(mac.file()).unwrap(), before);
    }

    /// An update replaces the app where it is. And whoever tries another copy for a moment keeps the
    /// one that they chose.
    #[test]
    fn a_start_changes_nothing_while_the_app_is_still_there() {
        let mac = Mac::new();
        mac.install("Downloads/feedstone.app");
        mac.installed().set(true).unwrap();
        let before = fs::read(mac.file()).unwrap();
        for app in ["Applications/feedstone.app", "Downloads/feedstone.app"] {
            mac.agent(app).follow().unwrap();
            assert_eq!(fs::read(mac.file()).unwrap(), before);
            assert!(mac.agent(app).is_on());
        }
    }

    #[test]
    fn a_start_never_turns_it_on() {
        let mac = Mac::new();
        mac.installed().follow().unwrap();
        assert!(mac.names().is_empty());
        fs::remove_dir(mac.agents()).unwrap();
        mac.installed().follow().unwrap();
        assert!(!mac.agents().exists());
    }

    /// macOS runs a new download from a place that is gone after a restart.
    #[test]
    fn an_app_in_a_passing_place_is_refused() {
        let mac = Mac::new();
        let passing = "AppTranslocation/7F3A/d/feedstone.app";
        mac.install(passing);
        let (_app, window) = app(with_login(&mac.0.0, mac.agent(passing)), ID);
        assert_eq!(set(&window, true), Err(json!("refused")));
        assert!(mac.names().is_empty());

        // Neither does it take over from an app that is gone.
        mac.installed().set(true).unwrap();
        let before = fs::read(mac.file()).unwrap();
        fs::remove_dir_all(mac.0.0.join("Applications")).unwrap();
        mac.agent(passing).follow().unwrap();
        assert_eq!(fs::read(mac.file()).unwrap(), before);
        // Turning it off works from everywhere.
        assert_eq!(set(&window, false), Ok(json!(false)));
        assert!(mac.names().is_empty());
    }

    #[test]
    fn each_channel_has_its_own_file() {
        let mac = Mac::new();
        let stable = mac.installed();
        mac.install("Applications/feedstone Dev.app");
        let dev = LaunchAgent {
            identifier: "dev.feedstone.app.dev".into(),
            ..mac.agent("Applications/feedstone Dev.app")
        };
        dev.set(true).unwrap();
        assert!(dev.is_on() && !stable.is_on());
        stable.set(true).unwrap();
        dev.set(false).unwrap();
        assert!(!dev.is_on() && stable.is_on());
    }

    #[test]
    fn the_commands_turn_it_on_and_off() {
        let mac = Mac::new();
        let (_app, window) = app(with_login(&mac.0.0, mac.installed()), ID);
        for on in [false, true, true, false] {
            assert_eq!(set(&window, on), Ok(json!(on)));
            assert_eq!(is_on(&window), Ok(json!(on)));
            assert_eq!(mac.file().exists(), on);
        }
        // Two windows of a script, or a fast double click.
        thread::scope(|scope| {
            for _ in 0..8 {
                let window = window.clone();
                scope.spawn(move || assert_eq!(set(&window, true), Ok(json!(true))));
            }
        });
        assert_eq!(mac.names(), [format!("{ID}.plist")]);
    }
}
