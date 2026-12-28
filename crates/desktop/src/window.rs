//! The main window, which never leaves the app and has no network of its own.

use tauri::{
    App, AppHandle, Manager, Runtime, Url, WebviewWindowBuilder, webview::NewWindowResponse,
};

use crate::media;

/// The label of the window, also in `tauri.conf.json` and `capabilities/main.json`.
pub const MAIN: &str = "main";

/// Runs before the scripts of a page, in the page and its frames. No CSP covers WebRTC. WebSocket
/// stays, because the CSP stops it and Vite needs it during development.
///
/// A script that already runs in the page can still take these from a frame it has just made: see
/// the accepted risks in `docs/security.md`.
const NO_NETWORK: &str = "for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', \
    'RTCDataChannel', 'WebTransport']) delete globalThis[name];";

/// Opens the window described in `tauri.conf.json`.
pub fn open<R: Runtime>(app: &App<R>) -> tauri::Result<()> {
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
    window.build()?;
    Ok(())
}

/// Whether the user can see the window. One that is not open yet counts, because it soon is.
pub fn is_shown<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.get_webview_window(MAIN).is_none_or(|window| {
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
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        text.parse().unwrap()
    }

    const OWN: &str = if cfg!(windows) {
        "http://tauri.localhost"
    } else {
        "tauri://localhost"
    };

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
