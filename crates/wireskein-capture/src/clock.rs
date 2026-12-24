//! The clock, the wait and whether there are threads, as a device's code uses them (the flow, the spool, an OEP
//! link): the standard library's on a system; on the web (wasm32, where the standard library has none of them) what
//! the page's code gives once at its start (`install`).
//!
//! A wait on the web suspends the whole call (JavaScript Promise Integration: the browser goes on with its events and
//! comes back into the call), so a device's code is the same there: it waits by `sleep`, or by a transport's own wait.
//! No lock is held over a wait, and what a system does on a thread beside the caller is done in place where there are
//! none (`THREADS`).

/// Whether a thread can be started.
pub const THREADS: bool = !cfg!(target_arch = "wasm32");

#[cfg(not(target_arch = "wasm32"))]
pub use std::{thread::sleep, time::Instant};

/// The host's wall clock: since the Unix epoch.
#[cfg(not(target_arch = "wasm32"))]
pub fn unix() -> std::time::Duration {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
pub use web::{Hooks, Instant, install, random_u32, sleep, unix};

#[cfg(target_arch = "wasm32")]
mod web {
    use std::ops::{Add, AddAssign, Sub};
    use std::sync::OnceLock;
    use std::time::Duration;

    /// What the page's code gives.
    pub struct Hooks {
        /// milliseconds on a clock that never goes back (performance.now)
        pub now_ms: fn() -> f64,
        /// milliseconds since the Unix epoch (Date.now)
        pub unix_ms: fn() -> f64,
        /// this many milliseconds waited, the call suspended
        pub sleep_ms: fn(f64),
        pub random_u32: fn() -> u32,
    }

    static HOOKS: OnceLock<Hooks> = OnceLock::new();

    /// The page's clock and wait, before anything uses them (the first one given stays).
    pub fn install(h: Hooks) {
        let _ = HOOKS.set(h);
    }

    fn hooks() -> &'static Hooks {
        HOOKS.get().expect("the page's clock (clock::install)")
    }

    pub fn sleep(d: Duration) {
        (hooks().sleep_ms)(d.as_secs_f64() * 1000.0);
    }

    pub fn unix() -> Duration {
        Duration::from_secs_f64((hooks().unix_ms)().max(0.0) / 1000.0)
    }

    pub fn random_u32() -> u32 {
        (hooks().random_u32)()
    }

    /// std::time::Instant as this code uses it, on the page's clock.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Instant(Duration);

    impl Instant {
        pub fn now() -> Instant {
            Instant(Duration::from_secs_f64((hooks().now_ms)().max(0.0) / 1000.0))
        }
        pub fn elapsed(&self) -> Duration {
            Instant::now().duration_since(*self)
        }
        pub fn duration_since(&self, earlier: Instant) -> Duration {
            self.0.saturating_sub(earlier.0)
        }
        pub fn saturating_duration_since(&self, earlier: Instant) -> Duration {
            self.duration_since(earlier)
        }
    }

    impl Add<Duration> for Instant {
        type Output = Instant;
        fn add(self, d: Duration) -> Instant {
            Instant(self.0.saturating_add(d))
        }
    }

    impl AddAssign<Duration> for Instant {
        fn add_assign(&mut self, d: Duration) {
            *self = *self + d;
        }
    }

    impl Sub<Duration> for Instant {
        type Output = Instant;
        fn sub(self, d: Duration) -> Instant {
            Instant(self.0.saturating_sub(d))
        }
    }

    impl Sub<Instant> for Instant {
        type Output = Duration;
        fn sub(self, o: Instant) -> Duration {
            self.duration_since(o)
        }
    }
}
