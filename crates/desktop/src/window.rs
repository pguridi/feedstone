//! The main window, which never leaves the app and has no network of its own.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use tauri::{
    AppHandle, Manager, Runtime, Url, WebviewWindow, WebviewWindowBuilder, WindowEvent,
    webview::NewWindowResponse,
};

use crate::{backend::lock, changes, media, tray};

/// The label of the window, also in `tauri.conf.json` and `capabilities/main.json`.
pub const MAIN: &str = "main";

/// Runs before the scripts of a page, in the page and its frames. No CSP covers WebRTC. WebSocket
/// stays, because the CSP stops it and Vite needs it during development.
///
/// A script that already runs in the page can still take these from a frame it has just made: see
/// the accepted risks in `docs/security.md`.
const NO_NETWORK: &str = "for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', \
    'RTCDataChannel', 'WebTransport']) delete globalThis[name];";

/// How long the window must keep its size before leaving full screen counts as over. The system says
/// when it is, but Tauri does not pass that on. The animation takes less than a second, and the size
/// changes at its start and at its end.
const STILL: Duration = Duration::from_secs(1);
/// How long to wait for a window that stays in full screen. The system can refuse to leave it, such as
/// during a gesture, and Tauri does not pass that on either.
const LIMIT: Duration = Duration::from_secs(5);
/// How often to look whether it is over.
const LOOK: Duration = Duration::from_millis(100);

/// What became of the window.
#[derive(Default)]
pub struct Life {
    /// Whether the user closed it, so that it is hidden or about to be.
    is_closed: AtomicBool,
    /// Whether closing it ends the app.
    ends_app: AtomicBool,
    /// How many dialogs are open over it.
    dialogs: AtomicUsize,
    /// When it last changed its size.
    resized: Mutex<Option<Instant>>,
}

/// Opens the window described in `tauri.conf.json`.
pub fn open<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    let config = app.config();
    let dev_url = config.build.dev_url.clone().filter(|_| tauri::is_dev());

    let mut window = WebviewWindowBuilder::from_config(app, &config.app.windows[0])?
        // `feedstone Dev` in that app.
        .title(&app.package_info().name)
        .initialization_script_for_all_frames(NO_NETWORK)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_page_load(|window, page| media::page_loads(window.app_handle(), page.event()));
    // A proxy that does not exist stops what no CSP covers, such as `<link rel=preconnect>`. The
    // app's own pages and commands need no network. Vite does, so not during development.
    #[cfg(target_os = "macos")]
    if dev_url.is_none() {
        window = window.proxy_url("http://127.0.0.1:1".parse().expect("a valid address"));
    }
    window = window.on_navigation(move |url| is_own_address(url, dev_url.as_ref()));
    window.build()
}

/// Brings the window to the front, from wherever it is. Opens it if there is none.
pub fn show<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    app.state::<Life>().is_closed.store(false, Ordering::SeqCst);
    // First, or the window could not get the focus.
    tray::set_in_dock(app, true);
    let window = match app.get_webview_window(MAIN) {
        Some(window) => window,
        None => open(app)?,
    };
    window.unminimize()?;
    window.show()?;
    // The screen where it was may be gone.
    if window.current_monitor()?.is_none() {
        window.center()?;
    }
    window.set_focus()?;
    changes::shown(app);
    Ok(())
}

/// For an app that started without a window. If its icon could not be made either, nobody would find
/// it. Call it once the app runs and the icon had its chance.
pub fn show_without_icon<R: Runtime>(app: &AppHandle<R>) {
    if app.get_webview_window(MAIN).is_none() && !tray::has_icon(app) {
        let _ = show(app);
    }
}

/// Hides the window, and the app goes on. In full screen it leaves that first: otherwise an empty
/// screen would stay.
pub fn hide<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN) else {
        return;
    };
    let asked = Instant::now();
    app.state::<Life>().is_closed.store(true, Ordering::SeqCst);
    if !is_full(&window) {
        hide_now(app);
        return;
    }
    let _ = window.set_fullscreen(false);
    let app = app.clone();
    thread::spawn(move || leave(&app, asked, || is_full(&window)));
}

/// Waits until a closed window has left full screen, and hides it. It stays if it cannot leave.
fn leave<R: Runtime>(app: &AppHandle<R>, asked: Instant, is_full: impl Fn() -> bool) {
    let life = app.state::<Life>();
    // It can still be entering full screen, and leaves it only after that.
    let then: fn(&AppHandle<R>) = loop {
        if !life.is_closed.load(Ordering::SeqCst) {
            return;
        }
        let resized = *lock(&life.resized);
        match leaving(is_full(), asked, resized, Instant::now()) {
            Leaving::Goes => thread::sleep(LOOK),
            Leaving::Done => break hide_now,
            Leaving::Failed => break stay,
        }
    };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || then(&handle));
}

fn is_full<R: Runtime>(window: &WebviewWindow<R>) -> bool {
    window.is_fullscreen().unwrap_or(false)
}

/// The window was not closed after all.
fn stay<R: Runtime>(app: &AppHandle<R>) {
    app.state::<Life>().is_closed.store(false, Ordering::SeqCst);
    changes::shown(app);
}

/// Unless the user wanted it back meanwhile.
fn hide_now<R: Runtime>(app: &AppHandle<R>) {
    if !app.state::<Life>().is_closed.load(Ordering::SeqCst) {
        return;
    }
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.hide();
        tray::set_in_dock(app, false);
    }
}

/// How leaving full screen goes.
#[derive(Debug, PartialEq)]
enum Leaving {
    Goes,
    Done,
    Failed,
}

/// It is over when the window has kept its size for long enough since it was asked to leave.
fn leaving(is_full: bool, asked: Instant, resized: Option<Instant>, now: Instant) -> Leaving {
    let last = resized.map_or(asked, |resized| resized.max(asked));
    if !is_full && now.saturating_duration_since(last) >= STILL {
        Leaving::Done
    } else if is_full && now.saturating_duration_since(asked) >= LIMIT {
        Leaving::Failed
    } else {
        Leaving::Goes
    }
}

/// Keeps the window open while this lives.
pub struct Kept<R: Runtime>(AppHandle<R>);

/// Shows the window, if it is not, for a dialog that is about to open over it.
pub fn keep_for_dialog<R: Runtime>(app: &AppHandle<R>) -> Kept<R> {
    app.state::<Life>().dialogs.fetch_add(1, Ordering::SeqCst);
    if !is_shown(app) {
        let _ = show(app);
    }
    Kept(app.clone())
}

impl<R: Runtime> Drop for Kept<R> {
    fn drop(&mut self) {
        let life = self.0.state::<Life>();
        life.dialogs.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Whether closing the window leaves the app running, as in the settings.
pub fn set_keep_running<R: Runtime>(app: &AppHandle<R>, keeps: bool) {
    let ends_app = &app.state::<Life>().ends_app;
    ends_app.store(!keeps, Ordering::SeqCst);
}

/// Ends the app if its window was closed before the settings were known, and they say so. Only for the
/// start: a script in the UI can change the settings, and may not end the app.
pub fn end_if_closed<R: Runtime>(app: &AppHandle<R>) {
    let life = app.state::<Life>();
    if life.ends_app.load(Ordering::SeqCst)
        && life.is_closed.load(Ordering::SeqCst)
        && let Some(window) = app.get_webview_window(MAIN)
    {
        let _ = window.destroy();
    }
}

/// A click in the Dock, or the app was opened again.
#[cfg(target_os = "macos")]
pub fn reopened<R: Runtime>(app: &AppHandle<R>) {
    if !is_shown(app) {
        let _ = show(app);
    }
}

/// On the main thread, so nothing here may wait for the store.
pub fn on_event<R: Runtime>(app: &AppHandle<R>, event: &WindowEvent) {
    let life = app.state::<Life>();
    match event {
        // Without an icon nobody would find the app again, so closing ends it.
        WindowEvent::CloseRequested { api, .. }
            if !life.ends_app.load(Ordering::SeqCst) && tray::has_icon(app) =>
        {
            api.prevent_close();
            // Closed before looking for a dialog. One that opens just now is counted before it looks
            // whether the window is closed, so at least one of the two sees the other.
            life.is_closed.store(true, Ordering::SeqCst);
            if life.dialogs.load(Ordering::SeqCst) == 0 {
                hide(app);
            } else {
                // The dialog would go away with it, and with it the way to answer.
                stay(app);
            }
        }
        WindowEvent::Focused(true) if is_shown(app) => changes::shown(app),
        WindowEvent::Resized(_) => *lock(&life.resized) = Some(Instant::now()),
        _ => {}
    }
}

/// Whether the user can see the window. Without one, the app started hidden.
pub fn is_shown<R: Runtime>(app: &AppHandle<R>) -> bool {
    let is_closed = app.state::<Life>().is_closed.load(Ordering::SeqCst);
    !is_closed
        && app.get_webview_window(MAIN).is_some_and(|window| {
            window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false)
        })
}

/// Whether the window, or a frame in it, may go to an address. `dev_url` is the address of Vite.
fn is_own_address(url: &Url, dev_url: Option<&Url>) -> bool {
    let (scheme, host) = if cfg!(windows) {
        ("http", "tauri.localhost")
    } else {
        ("tauri", "localhost")
    };
    let is_app = url.scheme() == scheme && url.host_str() == Some(host) && url.port().is_none();
    is_app || dev_url.is_some_and(|dev_url| url.origin() == dev_url.origin())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::mpsc;

    use tauri::{
        App, Listener,
        test::{MockRuntime, mock_builder, mock_context, noop_assets},
    };

    use super::*;

    /// It does not run and has no icon.
    pub(crate) fn app_with_window() -> App<MockRuntime> {
        let app = mock_builder()
            .manage(Life::default())
            .manage(changes::Missed::default())
            .build(mock_context(noop_assets()))
            .unwrap();
        WebviewWindowBuilder::new(&app, MAIN, Default::default())
            .build()
            .unwrap();
        app
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn opening_the_app_again_brings_the_window_back() {
        let app = app_with_window();
        hide(app.handle());
        assert!(!is_shown(app.handle()));
        reopened(app.handle());
        assert!(is_shown(app.handle()));
    }

    fn url(text: &str) -> Url {
        text.parse().unwrap()
    }

    const OWN: &str = if cfg!(windows) {
        "http://tauri.localhost"
    } else {
        "tauri://localhost"
    };

    /// The mock has no full screen, so the test says how it goes.
    #[test]
    fn a_window_that_cannot_leave_full_screen_stays_and_hears_of_news() {
        let app = app_with_window();
        let (send, heard) = mpsc::channel();
        app.listen("articles-changed", move |_| send.send(()).unwrap());
        let app = app.handle();
        let long_ago = Instant::now().checked_sub(LIMIT).unwrap();
        for (is_full, stays) in [(false, false), (true, true)] {
            app.state::<Life>().is_closed.store(true, Ordering::SeqCst);
            changes::tell(app, changes::News::Articles);
            leave(app, long_ago, || is_full);
            assert_eq!(is_shown(app), stays);
            assert_eq!(heard.try_recv().is_ok(), stays);
        }
    }

    #[test]
    fn full_screen_is_left_when_the_window_keeps_its_size() {
        let asked = Instant::now();
        let at = |ms| asked + Duration::from_millis(ms);
        let window = |resized, now| leaving(false, asked, resized, now);
        // A size from before says nothing.
        for before in [None, asked.checked_sub(STILL)] {
            assert_eq!(window(before, at(984)), Leaving::Goes);
            assert_eq!(window(before, at(1_000)), Leaving::Done);
        }
        // The end of a slow animation.
        assert_eq!(window(Some(at(900)), at(1_884)), Leaving::Goes);
        assert_eq!(window(Some(at(900)), at(1_900)), Leaving::Done);
        // It changed just now, on another thread.
        assert_eq!(window(Some(at(20)), at(4)), Leaving::Goes);
    }

    /// The system can refuse to leave it, and says so to nobody.
    #[test]
    fn a_window_that_stays_in_full_screen_is_given_up() {
        let asked = Instant::now();
        let at = |ms| asked + Duration::from_millis(ms);
        for resized in [None, Some(at(900))] {
            assert_eq!(leaving(true, asked, resized, at(4_984)), Leaving::Goes);
            assert_eq!(leaving(true, asked, resized, at(5_000)), Leaving::Failed);
        }
        // Late, but it left.
        assert_eq!(
            leaving(false, asked, Some(at(4_500)), at(5_100)),
            Leaving::Goes
        );
        assert_eq!(
            leaving(false, asked, Some(at(4_500)), at(5_500)),
            Leaving::Done
        );
    }

    #[test]
    fn the_app_may_open_its_own_pages() {
        for page in ["", "/", "/index.html", "/index.html?a=b#c"] {
            assert!(
                is_own_address(&url(&format!("{OWN}{page}")), None),
                "{page}"
            );
        }
    }

    #[test]
    fn every_other_address_is_refused() {
        let addresses = [
            "https://evil.example/?stolen=data",
            "http://127.0.0.1:5173/",
            "http://localhost/",
            "https://tauri.localhost/",
            "http://tauri.localhost:8080/",
            "http://tauri.localhost.evil.example/",
            "tauri://localhost.evil.example/",
            "tauri://localhost:8080/",
            "tauri://evil.example/",
            "tauri://localhost@evil.example/",
            "feedstone-image://localhost/1/0",
            "file:///etc/passwd",
            "about:blank",
            "blob:tauri://localhost/1",
            "data:text/html,<script>alert(1)</script>",
            "javascript:alert(1)",
            "mailto:someone@example.com",
        ];
        for address in addresses {
            assert!(!is_own_address(&url(address), None), "{address}");
        }
    }

    #[test]
    fn during_development_only_vite_is_added() {
        let vite = url("http://127.0.0.1:5173/");
        let allowed = |address| is_own_address(&url(address), Some(&vite));
        assert!(allowed("http://127.0.0.1:5173/index.html"));
        assert!(allowed(OWN));
        assert!(!allowed("http://127.0.0.1:5174/"));
        assert!(!allowed("https://127.0.0.1:5173/"));
        assert!(!allowed("http://evil.example:5173/"));
    }
}
