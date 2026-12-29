//! Tries the real store for secrets of this computer, and shows what the system asks after an update.
//!
//! Usage: `cargo run -p feedstone-desktop --example secrets`
//!
//! It stores made-up passwords under a name of its own, never that of an installed app. At the end, also
//! after an error, it removes them and looks whether they are gone. What stays after Ctrl+C is removed by
//! the next run. To see how it goes with a locked Keychain, lock "login" in Keychain Access before.

use std::{
    env,
    error::Error,
    fs, io,
    process::{Command, ExitCode},
    thread,
};

use feedstone_core::secrets::{Secret, SecretError, SecretId, SecretKind, Secrets};
use feedstone_desktop::SecretStore;
use tauri::{Config, async_runtime::block_on};

type Tried = Result<(), Box<dyn Error + Send + Sync>>;

const SERVICE: &str = "dev.feedstone.example.secrets";
/// Tells the changed copy of this program to do only its part.
const COPY: &str = "copy";
const QUESTIONS: &str = "\
3. As after an update: a copy of this program with another signature.
   Reading twice should ask. Each question wants the password of your Mac. Choose the same answer
   each time, and another one in the next run:
     Deny:          2 questions, one for each reading. Both are refused.
     Allow:         up to 4 questions, two for each reading. Both are allowed.
     Always Allow:  1 or 2 questions, all at the first reading. The second one asks nothing.
   Replacing, reading what was just stored, and deleting should ask nothing.";

fn main() -> ExitCode {
    let store = SecretStore::of(&Config {
        identifier: SERVICE.into(),
        ..Config::default()
    });
    // The store refuses to be waited for on the main thread.
    let tried = thread::spawn(move || match env::args().nth(1).as_deref() {
        None => {
            let tried = all(&store);
            // Also after an error.
            cleaned(&store).and(tried)
        }
        Some(COPY) => copy(&store),
        Some(_) => Err("usage: secrets".into()),
    });
    match tried.join() {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(error)) => {
            eprintln!("It stopped: {error}");
            ExitCode::FAILURE
        }
        Err(_) => ExitCode::FAILURE,
    }
}

fn server() -> SecretId {
    id(SecretKind::SyncServer, "https://rss.example/ ana")
}

fn ai() -> SecretId {
    id(SecretKind::Ai, "own https://ai.example/v1 key")
}

fn id(kind: SecretKind, place: &str) -> SecretId {
    SecretId::new(kind, place).expect("a short place")
}

fn secret(text: &str) -> Secret {
    Secret::new(text).expect("a short secret")
}

fn all(store: &SecretStore) -> Tried {
    println!("1. Storing, replacing and reading. Only a locked Keychain should ask.");
    remove(store)?;
    for text in ["first made-up password", "contraseña inventada 🔑"] {
        block_on(store.run(move |secrets| secrets.set(&server(), &secret(text))))?;
        expect(store, server(), Some(text))?;
    }
    expect(store, ai(), None)?;
    let longest = "a".repeat(Secret::MAX_BYTES);
    let long = secret(&longest);
    block_on(store.run(move |secrets| secrets.set(&ai(), &long)))?;
    expect(store, ai(), Some(&longest))?;

    println!("2. Two at once. The later one counts.");
    let one = store.run(|secrets| secrets.set(&server(), &secret("one")));
    let other = store.run(|secrets| secrets.set(&server(), &secret("other")));
    block_on(other)?;
    block_on(one)?;
    expect(store, server(), Some("other"))?;

    if cfg!(target_os = "macos") {
        println!("{QUESTIONS}");
        changed_copy()?;
    }
    println!("All went as it should.");
    Ok(())
}

fn cleaned(store: &SecretStore) -> Tried {
    remove(store).map_err(|error| {
        format!("not removed ({error}). Delete \"{SERVICE}\" in Keychain Access.")
    })?;
    println!("Everything is removed again.");
    Ok(())
}

fn remove(store: &SecretStore) -> Tried {
    block_on(store.run(|secrets| {
        // Both are tried, whatever comes of the first.
        let first = secrets.delete(&server());
        secrets.delete(&ai()).and(first)
    }))?;
    expect(store, server(), None)?;
    expect(store, ai(), None)
}

fn expect(store: &SecretStore, id: SecretId, text: Option<&str>) -> Tried {
    let found = block_on(store.run(move |secrets| secrets.get(&id)))?;
    if found.as_ref().map(Secret::reveal) == text {
        Ok(())
    } else {
        Err("something else was there than expected".into())
    }
}

/// Signs a copy of this program anew, without Apple, as each build of the app is signed: macOS knows such a
/// program only by a hash of its content, which is another one then. The copy keeps the name
/// of the file, as an update does, because macOS looks at that too. The folder is always the same one, in
/// `target/`, so the next run also removes what Ctrl+C left there.
fn changed_copy() -> Tried {
    let program = env::current_exe()?;
    let folder = program.with_file_name("secrets-after-an-update");
    let copy = folder.join(program.file_name().ok_or("no name")?);
    let gone = || match fs::remove_dir_all(&folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    gone()?;
    let tried = (|| {
        fs::create_dir(&folder)?;
        fs::copy(&program, &copy)?;
        let mut sign = Command::new("/usr/bin/codesign");
        sign.args(["--force", "--sign", "-", "--identifier", SERVICE]);
        run(sign.arg(&copy))?;
        run(Command::new(&copy).arg(COPY))
    })();
    gone()?;
    tried
}

fn run(command: &mut Command) -> Tried {
    if command.status()?.success() {
        Ok(())
    } else {
        Err("a program that it started failed".into())
    }
}

fn copy(store: &SecretStore) -> Tried {
    let read = |secrets: &dyn Secrets| secrets.get(&server()).map(|found| found.is_some());
    say("Reading", block_on(store.run(read)))?;
    say("Reading again", block_on(store.run(read)))?;
    let new = "from the copy";
    block_on(store.run(move |secrets| secrets.set(&server(), &secret(new))))?;
    expect(store, server(), Some(new))?;
    println!("   Replacing, and reading that: done.");
    block_on(store.run(|secrets| secrets.delete(&ai())))?;
    expect(store, ai(), None)?;
    println!("   Deleting what the old program stored: done.");
    Ok(())
}

/// A refusal is a good answer here.
fn say(what: &str, is_there: Result<bool, SecretError>) -> Tried {
    match is_there {
        Ok(true) => println!("   {what}: allowed."),
        Ok(false) => return Err("the entry is gone".into()),
        Err(SecretError::Denied) => println!("   {what}: refused."),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
