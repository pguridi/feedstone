//! How much may be loaded of a file. Without a limit, a server could send another file each time.

use std::time::{Duration, Instant};

/// This many times the size of the file, and so much more, in each hour.
const MAX_LOADS: u64 = 3;
const MORE: u64 = 64 << 20;
const HOUR: Duration = Duration::from_secs(60 * 60);

/// What was loaded of a file. It is forgotten little by little, and not when the file is opened anew: a
/// script could do that all the time.
pub(super) struct Traffic {
    bytes: u64,
    /// Until when `bytes` was made less.
    at: Instant,
    /// How long the file is, once that is known.
    size: u64,
}

impl Traffic {
    pub fn new(now: Instant) -> Traffic {
        Traffic {
            bytes: 0,
            at: now,
            size: 0,
        }
    }

    /// Counts what is asked for, before it comes: a load that is replaced meanwhile never tells how much
    /// that was. False when there is no room for it now.
    pub fn take(&mut self, bytes: u64, now: Instant) -> bool {
        self.forget(now);
        let has_room = self.bytes + bytes <= self.most();
        if has_room {
            self.bytes += bytes;
        }
        has_room
    }

    /// What was taken and did not come.
    pub fn give_back(&mut self, bytes: u64) {
        self.bytes = self.bytes.saturating_sub(bytes);
    }

    pub fn set_size(&mut self, size: u64) {
        self.size = size;
    }

    /// Whether nothing is left to remember.
    pub fn is_over(&mut self, now: Instant) -> bool {
        self.forget(now);
        self.bytes == 0
    }

    /// A file has at most 4 GB, so this fits.
    fn most(&self) -> u64 {
        MAX_LOADS * self.size + MORE
    }

    fn forget(&mut self, now: Instant) {
        let passed = now.saturating_duration_since(self.at).min(HOUR);
        let less = u128::from(self.most()) * passed.as_nanos() / HOUR.as_nanos();
        // Otherwise the time is kept until it makes a byte.
        if less > 0 {
            self.bytes = self.bytes.saturating_sub(less as u64);
            self.at = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_loaded_is_forgotten_in_an_hour() {
        let start = Instant::now();
        let after = |minutes: u64| start + Duration::from_secs(60 * minutes);
        let mut traffic = Traffic::new(start);
        assert!(!traffic.take(MORE + 1, start) && traffic.take(MORE, start));
        traffic.give_back(MORE);
        traffic.set_size(20 << 20);
        let most = 124 << 20;
        assert!(traffic.take(most, start) && !traffic.take(1, start));
        assert!(!traffic.take(most / 2 + 1_000, after(30)));
        assert!(!traffic.is_over(after(59)) && traffic.is_over(after(61)));
        // Time that passed before does not count for what comes later.
        assert!(!traffic.take(most + 1, after(600)) && traffic.take(most, after(600)));
    }

    #[test]
    fn asking_often_does_not_stop_the_time() {
        let start = Instant::now();
        let mut traffic = Traffic::new(start);
        assert!(traffic.take(MORE, start));
        for micros in 0..200_000 {
            traffic.is_over(start + Duration::from_micros(micros));
        }
        let forgotten = MORE - traffic.bytes;
        assert!((3_000..4_000).contains(&forgotten), "{forgotten}");
    }
}
