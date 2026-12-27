//! The locks of the window, tried by a script in a real one: a mock window has no scripts. On macOS
//! only, and on the main thread: see `Cargo.toml`.

mod common;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use std::{process, thread};

    let folder = common::Folder::new();
    // Tests are development builds, whose window opens the address of Vite. When Vite itself runs,
    // its page is as good.
    let vite = std::net::TcpListener::bind("127.0.0.1:5173").ok();
    if let Some(vite) = vite {
        thread::spawn(move || macos::serve(&vite));
    }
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
    app.run(|_, _| {});
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use serde_json::{Value, json};
    use tauri::{AppHandle, Manager, WebviewWindow};

    use super::common::until;

    /// Answers every request with an empty page.
    pub fn serve(listener: &TcpListener) {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.read(&mut [0; 4096]);
            let page = "<!doctype html><title>test</title>";
            let length = page.len();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {length}\r\n\
                 Connection: close\r\n\r\n{page}"
            );
        }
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
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let leave = format!(
            "location.href = 'http://{}/'; 0",
            other.local_addr().unwrap()
        );
        thread::spawn(move || serve(&other));
        ask(&window, &leave);
        thread::sleep(Duration::from_secs(1));
        assert_eq!(ask(&window, place), home, "the page left the app");
        println!("test the_window_is_locked ... ok");
    }
}
