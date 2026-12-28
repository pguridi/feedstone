//! Tries updates of a finished app against a server on this computer: see `scripts/try-updates.sh`.
//! No release has this code.

use std::{
    collections::HashSet,
    env,
    fs::OpenOptions,
    io::Write,
    process::exit,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Config, Manager, Runtime, async_runtime::spawn};
use tokio::time::sleep;

use crate::updates::{Updates, feed};

/// How long to wait for the check that the app makes when it starts.
const WAIT: Duration = Duration::from_secs(8);

/// The file that says what happened. The restart goes through the system, which drops the output.
const LOG: &str = "FEEDSTONE_TRIAL_LOG";

/// Ends the app at once when it was not started by the script, before it touches the data of a real
/// app: it has the same identifier.
pub fn only_in_the_script() {
    if env::var_os(LOG).is_none() {
        exit(1);
    }
}

fn say(text: &str) {
    let path = env::var_os(LOG).expect("checked at the start");
    let file = OpenOptions::new().create(true).append(true).open(path);
    writeln!(file.expect("the log opens"), "{text}").expect("the log is written");
}

/// The server of the feed.
pub fn update_hosts(config: &Config) -> HashSet<(String, u16)> {
    let host = feed(config).and_then(|feed| {
        let port = feed.port_or_known_default()?;
        Some((feed.host_str()?.to_owned(), port))
    });
    host.into_iter().collect()
}

/// Says what the app does, and takes an update without being asked.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    spawn(async move {
        let updates = app.state::<Updates>();
        let info = updates.info(&app);
        say(&format!(
            "update-trial: running {} {:?}",
            info.version, info.channel
        ));
        let start = Instant::now();
        while updates.info(&app).ready.is_none() && start.elapsed() < WAIT {
            sleep(Duration::from_millis(100)).await;
        }
        match updates.info(&app).ready {
            Some(version) => {
                say(&format!("update-trial: ready {version}"));
                let error = updates.restart(&app).await;
                say(&format!("update-trial: not restarted {error:?}"));
            }
            // The app is quiet about it, so ask why.
            None => say(&format!(
                "update-trial: nothing {:?}",
                updates.check(&app).await
            )),
        }
    });
}
