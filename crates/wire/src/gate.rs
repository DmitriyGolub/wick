//! How many model requests may run at once. A local server has a fixed number of slots, and a
//! request beyond them waits in the server's queue or pushes another request's cache out, so
//! wick waits on its side instead. Every clone of a `Client` shares one gate.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

const CANCEL_CHECK: Duration = Duration::from_millis(50);

#[derive(Debug, Default)]
struct State {
    limit: Option<usize>,
    running: usize,
}

#[derive(Debug, Clone, Default)]
pub struct RequestGate {
    shared: Arc<(Mutex<State>, Condvar)>,
}

/// One running request; the slot frees when it is dropped.
#[derive(Debug)]
pub(crate) struct Permit {
    gate: RequestGate,
}

impl RequestGate {
    /// `None` lets every request through at once.
    pub fn set_limit(&self, limit: Option<usize>) {
        self.lock().limit = limit.map(|limit| limit.max(1));
        self.shared.1.notify_all();
    }

    pub fn limit(&self) -> Option<usize> {
        self.lock().limit
    }

    /// Waits for a free slot; `None` when `cancel` is set first.
    pub(crate) fn enter(&self, cancel: &AtomicBool) -> Option<Permit> {
        let mut state = self.lock();
        while state.limit.is_some_and(|limit| state.running >= limit) {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            state = match self.shared.1.wait_timeout(state, CANCEL_CHECK) {
                Ok((state, _)) => state,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
        state.running += 1;
        Some(Permit { gate: self.clone() })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.shared
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.gate.lock();
        state.running = state.running.saturating_sub(1);
        drop(state);
        self.gate.shared.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn never_lets_more_than_the_limit_through() {
        let gate = RequestGate::default();
        gate.set_limit(Some(2));
        let running = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let threads: Vec<_> = (0..6)
            .map(|_| {
                let (gate, running, most) = (gate.clone(), running.clone(), most.clone());
                std::thread::spawn(move || {
                    let permit = gate.enter(&AtomicBool::new(false)).unwrap();
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(30));
                    running.fetch_sub(1, Ordering::SeqCst);
                    drop(permit);
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(most.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_waiting_request_can_be_cancelled() {
        let gate = RequestGate::default();
        gate.set_limit(Some(1));
        let _held = gate.enter(&AtomicBool::new(false)).unwrap();
        assert!(gate.enter(&AtomicBool::new(true)).is_none());
        gate.set_limit(None);
        assert!(gate.enter(&AtomicBool::new(false)).is_some());
    }
}
