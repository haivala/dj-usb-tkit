//! One build shared by the calls that want the same thing at the same time.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

/// Runs a build per key, shared by its callers. A call made while a build of
/// its key runs waits for that build to end; then every call that waited
/// shares the one build that starts next. So each caller gets a build that
/// started after it asked -- never a result older than its call -- while the
/// pages a list loads at once cost one build, not one each.
pub(crate) struct SharedBuilds<K, V> {
    keys: Mutex<HashMap<K, KeyState<V>>>,
    changed: Condvar,
}

struct KeyState<V> {
    running: bool,
    /// The build that starts once the running one ends, and the calls
    /// waiting for it.
    next: Option<Arc<Flight<V>>>,
}

struct Flight<V> {
    /// Set when the build ends: its value, or None when it failed or
    /// panicked, and each waiting call then builds for itself.
    outcome: OnceLock<Option<V>>,
}

impl<K, V> Default for SharedBuilds<K, V> {
    fn default() -> Self {
        Self {
            keys: Mutex::new(HashMap::new()),
            changed: Condvar::new(),
        }
    }
}

impl<K, V> std::fmt::Debug for SharedBuilds<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SharedBuilds")
    }
}

impl<K: Eq + Hash + Clone, V: Clone> SharedBuilds<K, V> {
    pub(crate) fn run<E>(&self, key: K, build: impl FnOnce() -> Result<V, E>) -> Result<V, E> {
        let mut keys = self.lock();
        let state = keys.entry(key.clone()).or_insert_with(|| KeyState {
            running: false,
            next: None,
        });
        if let Some(flight) = state.next.clone() {
            loop {
                match flight.outcome.get() {
                    Some(Some(value)) => return Ok(value.clone()),
                    Some(None) => {
                        drop(keys);
                        return self.run(key, build);
                    }
                    None => keys = self.wait(keys),
                }
            }
        }

        let flight = Arc::new(Flight {
            outcome: OnceLock::new(),
        });
        state.next = Some(Arc::clone(&flight));
        loop {
            let state = keys
                .get_mut(&key)
                .expect("a key stays while a call waits on it");
            if !state.running {
                state.running = true;
                state.next = None;
                break;
            }
            keys = self.wait(keys);
        }
        drop(keys);

        let finish = Finish {
            builds: self,
            key: &key,
            flight: &flight,
        };
        let result = build();
        if let Ok(value) = &result {
            let _ = flight.outcome.set(Some(value.clone()));
        }
        drop(finish);
        result
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<K, KeyState<V>>> {
        self.keys.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'a>(
        &self,
        keys: MutexGuard<'a, HashMap<K, KeyState<V>>>,
    ) -> MutexGuard<'a, HashMap<K, KeyState<V>>> {
        self.changed.wait(keys).unwrap_or_else(|e| e.into_inner())
    }
}

/// Ends a running build, also when it panics: marks a flight without a value
/// as failed, lets the next build start and wakes every waiting call.
struct Finish<'a, K: Eq + Hash + Clone, V: Clone> {
    builds: &'a SharedBuilds<K, V>,
    key: &'a K,
    flight: &'a Flight<V>,
}

impl<K: Eq + Hash + Clone, V: Clone> Drop for Finish<'_, K, V> {
    fn drop(&mut self) {
        let _ = self.flight.outcome.set(None);
        let mut keys = self.builds.lock();
        if let Some(state) = keys.get_mut(self.key) {
            state.running = false;
            if state.next.is_none() {
                keys.remove(self.key);
            }
        }
        drop(keys);
        self.builds.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn calls_made_during_a_build_share_the_next_one() {
        let builds = Arc::new(SharedBuilds::<&str, usize>::default());
        let count = Arc::new(AtomicUsize::new(0));
        let first_started = Arc::new(Barrier::new(2));

        let first = {
            let (builds, count, started) = (
                Arc::clone(&builds),
                Arc::clone(&count),
                Arc::clone(&first_started),
            );
            std::thread::spawn(move || {
                builds.run("library", || {
                    started.wait();
                    std::thread::sleep(Duration::from_millis(200));
                    Ok::<_, ()>(count.fetch_add(1, Ordering::SeqCst) + 1)
                })
            })
        };
        first_started.wait();
        let waiting = (0..4)
            .map(|_| {
                let (builds, count) = (Arc::clone(&builds), Arc::clone(&count));
                std::thread::spawn(move || {
                    builds.run("library", || {
                        Ok::<_, ()>(count.fetch_add(1, Ordering::SeqCst) + 1)
                    })
                })
            })
            .collect::<Vec<_>>();

        assert_eq!(first.join().unwrap(), Ok(1));
        for call in waiting {
            // Each started after the first build: they all got the second.
            assert_eq!(call.join().unwrap(), Ok(2));
        }
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failed_build_is_not_shared() {
        let builds = SharedBuilds::<&str, usize>::default();
        assert_eq!(
            builds.run("library", || Err::<usize, _>("gone")),
            Err("gone")
        );
        assert_eq!(builds.run("library", || Ok::<_, &str>(7)), Ok(7));
    }

    #[test]
    fn a_panicking_build_lets_the_next_one_run() {
        let builds = SharedBuilds::<&str, usize>::default();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            builds.run("library", || -> Result<usize, ()> {
                panic!("build failed")
            })
        }));
        assert!(panicked.is_err());
        assert_eq!(builds.run("library", || Ok::<_, ()>(3)), Ok(3));
    }
}
