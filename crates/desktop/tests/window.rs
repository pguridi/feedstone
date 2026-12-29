//! The locks of the window, tried by a script in a real one: a mock window has no scripts. On macOS
//! only, and on the main thread: see `Cargo.toml`.

mod common;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    common::run_on_main_thread("the_window_is_locked_and_goes_on_when_it_is_closed", window);
}

#[cfg(target_os = "macos")]
fn window() {
    use std::{process, thread};

    use wiremock::MockServer;

    let folder = common::Folder::new();
    // Tests are development builds, whose window opens the address of Vite. When Vite itself runs,
    // its page is as good.
    let vite = std::net::TcpListener::bind("127.0.0.1:5173").ok();
    let _vite = vite.map(|vite| macos::serve(MockServer::builder().listener(vite)));
    let mut app =
        feedstone_desktop::build(tauri::Builder::default(), common::options(&folder.0)).unwrap();
    // No icon in the Dock, and the keyboard stays with whoever uses this computer.
    app.set_activation_policy(tauri::ActivationPolicy::Prohibited);
    let handle = app.handle().clone();
    thread::spawn(move || {
        let result = thread::spawn(move || macos::try_the_locks(&handle)).join();
        drop(folder);
        // The app would run for good.
        process::exit(i32::from(result.is_err()));
    });
    app.run(feedstone_desktop::on_event);
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{sync::mpsc, thread, time::Duration};

    use serde_json::{Value, json};
    use tauri::{AppHandle, Manager, WebviewWindow};
    use wiremock::{Mock, MockServer, MockServerBuilder, matchers::any};

    use super::common::{html, until, wait};

    /// A site where every address is an empty page.
    pub fn serve(site: MockServerBuilder) -> MockServer {
        wait(async {
            let site = site.start().await;
            let page = Mock::given(any()).respond_with(html("<!doctype html>"));
            page.mount(&site).await;
            site
        })
    }

    /// What a script in the page gives. Null when the page does not answer.
    fn ask(window: &WebviewWindow, script: &str) -> Value {
        let (send, answer) = mpsc::channel();
        let send = move |json| drop(send.send(json));
        window.eval_with_callback(script, send).unwrap();
        let answer = answer
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_default();
        serde_json::from_str(&answer).unwrap_or_default()
    }

    pub fn try_the_locks(app: &AppHandle) {
        until("the window opens", || {
            app.get_webview_window("main").is_some()
        });
        let window = app.get_webview_window("main").unwrap();
        let place = "document.readyState + location.origin";
        let home = "completehttp://127.0.0.1:5173";
        until("the page is there", || ask(&window, place) == home);

        let names = "['RTCPeerConnection', 'webkitRTCPeerConnection', 'RTCDataChannel', \
            'WebTransport'].filter((name) => name in globalThis)";
        assert_eq!(ask(&window, names), json!([]), "the ways around the CSP");
        assert_eq!(
            ask(&window, "'WebSocket' in globalThis"),
            true,
            "the check works"
        );

        let opened = "window.open('http://127.0.0.1:5173/new') === null";
        assert_eq!(ask(&window, opened), true, "a new window");
        assert_eq!(app.webview_windows().len(), 1);

        // An address of this computer, where a page would open at once if it were allowed.
        let other = serve(MockServer::builder());
        let leave = format!("location.href = '{}/'; 0", other.uri());
        ask(&window, &leave);
        thread::sleep(Duration::from_secs(1));
        assert_eq!(ask(&window, place), home, "the page left the app");
        println!("test the_window_is_locked ... ok");

        // This test puts no icon in the menu bar, and without one closing would end the app.
        feedstone_desktop::icon_is_there(app);
        ask(&window, "globalThis.before = 7; 0");
        window.close().unwrap();
        until("the window is hidden", || !window.is_visible().unwrap());
        assert_eq!(ask(&window, "globalThis.before"), 7, "the page goes on");
        feedstone_desktop::show(app).unwrap();
        until("the window is back", || window.is_visible().unwrap());
        assert_eq!(ask(&window, "globalThis.before"), 7, "the same page");
        println!("test closing_hides_the_window_and_the_page_goes_on ... ok");
    }
}
