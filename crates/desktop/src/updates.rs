//! Finds, checks and installs updates of the app, from its own channel only.
//!
//! The feed of a channel is a small file that names the newest version. It is not signed, so nothing
//! in it is trusted. The signature of the package covers its content and its version, which stops an
//! old build that is announced as a new one. Each channel has its own key, so the other channel
//! cannot sign for this one. The package itself must also say that it is this app.

use std::{
    env,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use feedstone_core::fetch::{FetchError, Fetcher, Request, Response};
use jiff::{SignedDuration, Timestamp};
use semver::Version;
use tauri::{
    AppHandle, Config, Emitter, Manager, Runtime,
    async_runtime::{spawn, spawn_blocking},
};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::{sync, time::sleep};
use url::Url;

use crate::{
    api::{UpdateError, UpdateInfo},
    backend::{backend, lock},
    channel::Channel,
    listening, login, package,
};

/// How often to look for an update.
pub const EVERY: SignedDuration = SignedDuration::from_hours(4);
/// How soon to look again after a failure, such as a start without a connection.
const RETRY: SignedDuration = SignedDuration::from_mins(30);
/// How often to see whether it is time. A short wait, because a computer that sleeps stops timers.
const LOOK: Duration = Duration::from_secs(60);
const MAX_FEED: usize = 64 * 1024;
/// The package is about 10 MB.
pub const MAX_PACKAGE: usize = 200 * 1024 * 1024;
/// The most time for one download, on a slow connection.
const TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Starts the app again after an update.
pub type Restart = Arc<dyn Fn() + Send + Sync>;

/// How the app gets its updates.
pub struct UpdateOptions {
    /// It should refuse http: see [`UpdateOptions::new`].
    pub fetcher: Fetcher,
    /// The program inside the app that an update replaces. `None` is the one that runs.
    pub program: Option<PathBuf>,
    /// `None` really restarts the app.
    pub restart: Option<Restart>,
    /// How long to wait after a check that worked, and after one that did not.
    pub every: SignedDuration,
    pub retry: SignedDuration,
    /// How often to see whether it is time.
    pub look: Duration,
    /// The most bytes of a package.
    pub max_package: usize,
}

impl UpdateOptions {
    /// Updates arrive over https only, unless the fetcher allows a private host.
    pub fn new(fetcher: Fetcher) -> UpdateOptions {
        UpdateOptions {
            fetcher: fetcher.https_only(TIMEOUT),
            program: None,
            restart: None,
            every: EVERY,
            retry: RETRY,
            look: LOOK,
            max_package: MAX_PACKAGE,
        }
    }
}

/// An update that was downloaded and checked.
struct Ready {
    update: Update,
    package: Vec<u8>,
}

pub struct Updates {
    options: UpdateOptions,
    /// Held while looking for an update, so that it is downloaded once.
    looking: sync::Mutex<()>,
    /// Held while installing one. A restart does not wait for a download, which can take minutes.
    restarting: sync::Mutex<()>,
    ready: Mutex<Option<Arc<Ready>>>,
}

impl Updates {
    pub fn new(options: UpdateOptions) -> Updates {
        Updates {
            options,
            looking: sync::Mutex::default(),
            restarting: sync::Mutex::default(),
            ready: Mutex::default(),
        }
    }

    pub fn info<R: Runtime>(&self, app: &AppHandle<R>) -> UpdateInfo {
        UpdateInfo {
            version: app.package_info().version.to_string(),
            channel: Channel::of(app.config()),
            ready: self.ready().map(|ready| ready.update.version.clone()),
        }
    }

    fn ready(&self) -> Option<Arc<Ready>> {
        lock(&self.ready).clone()
    }

    /// Looks for an update, downloads it and checks it. It is not installed yet.
    pub async fn check<R: Runtime>(&self, app: &AppHandle<R>) -> Result<(), UpdateError> {
        let _turn = self.looking.lock().await;
        let found = self.find(app).await?;
        let version = found.as_ref().map(|update| &update.version);
        let ready = self.ready();
        if version == ready.as_ref().map(|ready| &ready.update.version) {
            return Ok(());
        }
        // The one that is ready is no longer offered, perhaps because it is bad.
        let ready = match found {
            None => None,
            Some(update) => Some(Arc::new(self.download(app, update).await?)),
        };
        *lock(&self.ready) = ready;
        // It fails only when the app is closing.
        let _ = app.emit("update-changed", ());
        Ok(())
    }

    /// What the feed offers, if it is newer than this app. The package must be on the same site.
    async fn find<R: Runtime>(&self, app: &AppHandle<R>) -> Result<Option<Update>, UpdateError> {
        if !Channel::of(app.config()).has_updates() {
            return Err(UpdateError::Unavailable);
        }
        let feed = feed(app.config()).ok_or(UpdateError::Unavailable)?;
        let answer = self.fetch(feed.clone(), MAX_FEED).await?;
        let offer = serde_json::from_slice(&answer).map_err(|_| UpdateError::Unavailable)?;
        let mut updater = app.updater_builder();
        if let Some(program) = &self.options.program {
            updater = updater.executable_path(program);
        }
        let updater = updater.build().map_err(|_| UpdateError::Unavailable)?;
        // Unlike `check`, this makes no request of its own, and always wants the version that is
        // announced to be the one that was signed.
        let update = updater
            .restore_update(offer)
            .map_err(|_| UpdateError::Unavailable)?;
        match update {
            Some(update) if update.download_url.origin() != feed.origin() => {
                Err(UpdateError::Refused)
            }
            update => Ok(update),
        }
    }

    async fn download<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        update: Update,
    ) -> Result<Ready, UpdateError> {
        let package = self
            .fetch(update.download_url.clone(), self.options.max_package)
            .await?;
        let identifier = app.config().identifier.clone();
        let check = move || {
            update.verify(&package).map_err(|_| UpdateError::Refused)?;
            package::check(&package, &identifier, &update.version)?;
            Ok(Ready { update, package })
        };
        // It takes a while.
        spawn_blocking(check)
            .await
            .unwrap_or(Err(UpdateError::Refused))
    }

    async fn fetch(&self, url: Url, max_bytes: usize) -> Result<Vec<u8>, UpdateError> {
        let request = Request {
            url,
            max_bytes,
            etag: None,
            last_modified: None,
            read: None,
        };
        match self.options.fetcher.get_bytes(request).await? {
            Response {
                status: 200, body, ..
            } => Ok(body),
            _ => Err(UpdateError::Unavailable),
        }
    }

    /// Installs the update that is ready, and starts the app again. It waits for the feeds
    /// that a refresh asks, and for a write to end. Returns only when it fails.
    pub async fn restart<R: Runtime>(&self, app: &AppHandle<R>) -> Result<(), UpdateError> {
        let _turn = self.restarting.lock().await;
        let ready = self.ready().ok_or(UpdateError::Unavailable)?;
        // Without a store there is nothing to wait for.
        let backend = backend(app).ok();
        let _no_refresh = match &backend {
            Some(backend) => Some(backend.refresher.wait().await),
            None => None,
        };
        let program = self.options.program.clone();
        let install = move || {
            // Another copy of the app may have installed this one, or a newer one. Then a restart is
            // all that is left to do.
            let program = program.or_else(|| env::current_exe().ok());
            let on_disk = program.and_then(|program| package::installed(&program));
            let new = Version::parse(&ready.update.version).ok();
            on_disk.is_some() && on_disk >= new || ready.update.install(&ready.package).is_ok()
        };
        if !spawn_blocking(install).await.unwrap_or(false) {
            return Err(UpdateError::NotInstalled);
        }

        let store = backend.as_ref().map(|backend| backend.store.clone());
        let (restart, handle) = (self.options.restart.clone(), app.clone());
        // On the main thread, because saving the settings runs there too: it can then not wait for
        // the store while the restart waits for it.
        let end = move || {
            listening::write(&handle);
            let _no_write = store.as_ref().map(|store| store.hold());
            match restart {
                Some(restart) => restart(),
                None => restart_app(&handle),
            }
        };
        app.run_on_main_thread(end)
            .map_err(|_| UpdateError::NotInstalled)?;
        // No refresh may start in the moment that is left.
        std::future::pending().await
    }
}

/// Starts the app again, on the main thread, as `AppHandle::restart` does there. That one passes on all
/// arguments, and an app that started without a window would come back without one.
fn restart_app<R: Runtime>(app: &AppHandle<R>) -> ! {
    let mut env = app.env();
    env.args_os = login::to_be_seen(env.args_os);
    app.cleanup_before_exit();
    tauri::process::restart(&env)
}

impl From<FetchError> for UpdateError {
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::Network | FetchError::Timeout => UpdateError::Offline,
            FetchError::BlockedAddress | FetchError::BadScheme | FetchError::TooLarge => {
                UpdateError::Refused
            }
            FetchError::TooManyRedirects | FetchError::Status(_) => UpdateError::Unavailable,
        }
    }
}

/// Where the channel announces its newest version.
pub fn feed(config: &Config) -> Option<Url> {
    let updater = config.plugins.0.get("updater")?;
    updater["endpoints"][0].as_str()?.parse().ok()
}

/// Looks for updates at the start and every few hours, unless the user turned that off. A failure is
/// not shown: nobody asked.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    if !Channel::of(app.config()).has_updates() {
        return;
    }
    let app = app.clone();
    spawn(async move {
        let options = &app.state::<Updates>().options;
        let mut last: Option<(Timestamp, SignedDuration)> = None;
        loop {
            let now = Timestamp::now();
            // A clock that was set back must not stop the updates.
            let is_time = last.is_none_or(|(at, wait)| now.duration_since(at).abs() >= wait);
            if is_time && is_automatic(&app) {
                let app = app.clone();
                // On its own, so that a panic does not end the loop.
                let check = spawn(async move { app.state::<Updates>().check(&app).await });
                let wait = match check.await {
                    Ok(Ok(())) => options.every,
                    _ => options.retry,
                };
                last = Some((now, wait));
            }
            sleep(options.look).await;
        }
    });
}

/// Without settings it is not known what the user wants, so only a check that they ask for runs.
fn is_automatic<R: Runtime>(app: &AppHandle<R>) -> bool {
    let settings = backend(app).and_then(|backend| Ok(backend.store.settings()?));
    settings.is_ok_and(|settings| settings.check_updates)
}
