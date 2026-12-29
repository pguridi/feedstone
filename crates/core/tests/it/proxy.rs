//! Runs a test with a proxy that must not be used.

use std::io::ErrorKind;
use std::net::TcpListener;
use std::process::Command;

const TARGET: &str = "FEEDSTONE_PROXY_TEST_TARGET";

/// The server to ask, in the run that `with_a_proxy` starts.
pub fn proxy_test_target() -> Option<String> {
    std::env::var(TARGET).ok()
}

/// A proxy would connect for us and skip the address checks. The variables are read from the
/// environment, so the test with this name runs itself again in a child process that has them set.
pub async fn with_a_proxy(test: &'static str, target: &str) {
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args(["--exact", test])
        .env_remove("no_proxy")
        .env_remove("NO_PROXY")
        .env(TARGET, target)
        .env("http_proxy", &proxy_url)
        .env("all_proxy", &proxy_url);
    let output = tokio::task::spawn_blocking(move || child.output())
        .await
        .unwrap()
        .unwrap();

    let connection = proxy.accept().map_err(|error| error.kind());
    assert_eq!(
        connection.err(),
        Some(ErrorKind::WouldBlock),
        "the proxy was contacted"
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}
