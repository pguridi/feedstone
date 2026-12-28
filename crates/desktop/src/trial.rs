//! Tries updates of a finished app against a server on this computer: see `scripts/try-updates.sh`.
//! No release has this code.

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Config, Manager, Runtime, async_runtime::spawn};
use tokio::time::sleep;

use crate::updates::{Updates, feed};

/// How long to wait for the check that the app makes when it starts.
const WAIT: Duration = Duration::from_secs(8);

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
        println!("update-trial: running {} {:?}", info.version, info.channel);
        let start = Instant::now();
        while updates.info(&app).ready.is_none() && start.elapsed() < WAIT {
            sleep(Duration::from_millis(100)).await;
        }
        match updates.info(&app).ready {
            Some(version) => {
                println!("update-trial: ready {version}");
                let error = updates.restart(&app).await;
                println!("update-trial: not restarted {error:?}");
            }
            // The app is quiet about it, so ask why.
            None => println!("update-trial: nothing {:?}", updates.check(&app).await),
        }
    });
}
