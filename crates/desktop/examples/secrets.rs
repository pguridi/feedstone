//! Tries the real store for secrets of this computer, and shows what the system asks after an update.
//!
//! Usage: `cargo run -p feedstone-desktop --example secrets`
//!
//! It stores made-up passwords under a name of its own, never that of an installed app, and removes them
//! at the end, also after an error. After Ctrl+C they stay until the next run, which removes them first.
//! To see how it goes with a locked Keychain, lock "login" in Keychain Access before.

use std::{
    env,
    error::Error,
    process::{Command, ExitCode},
    thread,
};

use feedstone_core::secrets::{Secret, SecretError, SecretId, SecretKind, Secrets};
use feedstone_desktop::secrets_of;
use tauri::Config;

const SERVICE: &str = "dev.feedstone.example.secrets";
/// Tells the changed copy of this program to do only its part.
const READ: &str = "read";

fn main() -> ExitCode {
    let secrets = secrets_of(&Config {
        identifier: SERVICE.into(),
        ..Config::default()
    });
    let done = match env::args().nth(1).as_deref() {
        None => {
            let tried = all(&*secrets);
            // Also after an error.
            cleaned(&*secrets).and(tried)
        }
        Some(READ) => copy(&*secrets),
        Some(_) => Err("usage: secrets".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("It stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

fn server() -> SecretId {
    SecretId {
        kind: SecretKind::SyncServer,
        place: "https://rss.example/ ana".into(),
    }
}

fn ai() -> SecretId {
    SecretId {
        kind: SecretKind::Ai,
        place: "own https://ai.example/v1 key".into(),
    }
}

fn cleaned(secrets: &dyn Secrets) -> Result<(), Box<dyn Error>> {
    remove(secrets).map_err(|error| {
        format!("not removed ({error}). Delete \"{SERVICE}\" in Keychain Access.")
    })?;
    println!("Everything is removed again.");
    Ok(())
}

fn remove(secrets: &dyn Secrets) -> Result<(), SecretError> {
    // Both are tried, whatever comes of the first.
    let first = secrets.delete(&server());
    secrets.delete(&ai()).and(first)
}

fn all(secrets: &dyn Secrets) -> Result<(), Box<dyn Error>> {
    println!(
        "1. Storing, replacing and reading. The system should ask nothing, unless it is locked."
    );
    remove(secrets)?;
    expect(secrets, &server(), None)?;
    for text in ["first made-up password", "contraseña inventada 🔑"] {
        secrets.set(&server(), &secret(text)?)?;
        expect(secrets, &server(), Some(text))?;
    }
    expect(secrets, &ai(), None)?;
    let longest = "a".repeat(Secret::MAX_BYTES);
    secrets.set(&ai(), &secret(&longest)?)?;
    expect(secrets, &ai(), Some(&longest))?;

    println!("2. Two at once.");
    let (one, other) = (secret("one")?, secret("other")?);
    remove(secrets)?;
    thread::scope(|scope| {
        let first = scope.spawn(|| secrets.set(&server(), &one));
        let second = secrets.set(&server(), &other);
        first
            .join()
            .unwrap_or(Err(SecretError::Unavailable))
            .and(second)
    })?;
    let kept = secrets.get(&server())?;
    if !kept.is_some_and(|kept| ["one", "other"].contains(&kept.reveal())) {
        return Err("neither of the two was kept".into());
    }

    if cfg!(target_os = "macos") {
        println!(
            "3. As after an update: a copy with another signature reads it twice, then replaces it."
        );
        println!(
            "   macOS should ask now. Try \"Deny\", \"Allow\" and \"Always Allow\" in three runs."
        );
        changed_copy()?;
    }
    println!("All went as it should.");
    Ok(())
}

fn secret(text: &str) -> Result<Secret, &'static str> {
    Secret::new(text).ok_or("this is no secret")
}

fn expect(secrets: &dyn Secrets, id: &SecretId, text: Option<&str>) -> Result<(), Box<dyn Error>> {
    let found = secrets.get(id)?;
    if found.as_ref().map(Secret::reveal) == text {
        Ok(())
    } else {
        Err("it read something else than was stored".into())
    }
}

/// Signs a copy of this program under another name, without Apple, as each build of the app is signed.
fn changed_copy() -> Result<(), Box<dyn Error>> {
    let folder = tempfile::tempdir()?;
    let copy = folder.path().join("secrets-updated");
    std::fs::copy(env::current_exe()?, &copy)?;
    let mut sign = Command::new("/usr/bin/codesign");
    sign.args(["--force", "--sign", "-", "--identifier"]);
    run(sign.arg("dev.feedstone.example.updated").arg(&copy))?;
    run(Command::new(&copy).arg(READ))
}

fn run(command: &mut Command) -> Result<(), Box<dyn Error>> {
    let status = command.status()?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "a program that it started failed".into())
}

/// A refusal is a good answer here.
fn copy(secrets: &dyn Secrets) -> Result<(), Box<dyn Error>> {
    for time in ["first", "second"] {
        let read = secrets.get(&server());
        if matches!(read, Ok(None)) {
            return Err("the entry is gone".into());
        }
        say(&format!("Reading, the {time} time"), read.map(drop))?;
    }
    let replaced = secrets.set(&server(), &secret("from the copy")?);
    say("Replacing", replaced)
}

fn say(what: &str, answer: Result<(), SecretError>) -> Result<(), Box<dyn Error>> {
    match answer {
        Ok(()) => println!("   {what}: allowed."),
        Err(SecretError::Denied) => println!("   {what}: refused."),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
