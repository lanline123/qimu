//! Store-lock timing (server lock audit, 2026-12-03): the
//! server's one global store lock serializes every handler,
//! and until now nothing measured how long requests wait
//! for it or hold it — the optimization steps that follow
//! from the audit (shorter holds, read/write split,
//! backgrounding) had no data to be prioritized by.
//!
//! `TimedMutex` is a drop-in wrapper around
//! `std::sync::Mutex` with the same `.lock()` call shape:
//! every call site keeps its `.lock().unwrap()` spelling,
//! and the returned guard times the acquisition wait and
//! the hold, logging on drop any acquisition that waited
//! or held longer than the threshold, tagged with the lock
//! call site via `#[track_caller]`. The cost is two
//! `Instant` reads per acquisition; the lock semantics —
//! poisoning included — are the std mutex's own, unchanged.

use std::sync::{LockResult, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Wait or hold longer than this earns a log line: the
/// store's ordinary operations are sub-millisecond row
/// reads and writes, so anything past 100 ms is a funnel
/// (a long export, an import) or contention worth seeing
/// by name.
const SLOW_LOCK: Duration = Duration::from_millis(100);

pub struct TimedMutex<T> {
    inner: Mutex<T>,
    name: &'static str,
}

impl<T> TimedMutex<T> {
    pub fn new(value: T, name: &'static str) -> Self {
        TimedMutex {
            inner: Mutex::new(value),
            name,
        }
    }

    #[track_caller]
    pub fn lock(&self) -> LockResult<TimedGuard<'_, T>> {
        let site = std::panic::Location::caller();
        let start = Instant::now();
        match self.inner.lock() {
            Ok(guard) => Ok(TimedGuard::new(guard, self.name, site, start)),
            Err(err) => Err(PoisonError::new(TimedGuard::new(
                err.into_inner(),
                self.name,
                site,
                start,
            ))),
        }
    }
}

pub struct TimedGuard<'a, T> {
    guard: MutexGuard<'a, T>,
    name: &'static str,
    site: &'static std::panic::Location<'static>,
    waited: Duration,
    acquired: Instant,
}

impl<'a, T> TimedGuard<'a, T> {
    fn new(
        guard: MutexGuard<'a, T>,
        name: &'static str,
        site: &'static std::panic::Location<'static>,
        start: Instant,
    ) -> Self {
        let acquired = Instant::now();
        TimedGuard {
            guard,
            name,
            site,
            waited: acquired.duration_since(start),
            acquired,
        }
    }
}

impl<T> std::ops::Deref for TimedGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> std::ops::DerefMut for TimedGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

impl<T> Drop for TimedGuard<'_, T> {
    fn drop(&mut self) {
        let held = self.acquired.elapsed();
        if self.waited > SLOW_LOCK || held > SLOW_LOCK {
            eprintln!(
                "[qimu-server] lock {} slow at {}:{}: waited {}ms, held {}ms",
                self.name,
                self.site.file(),
                self.site.line(),
                self.waited.as_millis(),
                held.as_millis(),
            );
        }
    }
}
