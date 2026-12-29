//! A limit of time for tests, which a busy computer does not change.

use std::time::Duration;

use cpu_time::ThreadTime;

/// Runs work that nobody may make slow. The limit is one of processor time, because other programs may
/// keep the computer busy. It does not count what other threads do.
#[track_caller]
pub fn within<T>(limit: Duration, work: impl FnOnce() -> T) -> T {
    let start = ThreadTime::now();
    let result = work();
    let took = start.elapsed();
    assert!(took < limit, "{took:?}");
    result
}
