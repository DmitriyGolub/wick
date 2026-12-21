//! `[limits] turn_requests` in print mode: the turn stops once it has made that many requests,
//! as it does in the interface.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct RequestLimit {
    most: u64,
    made: u64,
    cancel: Arc<AtomicBool>,
    /// Why the turn stopped, once it reached the limit.
    pub reason: Option<String>,
}

impl RequestLimit {
    pub fn new(most: u64, cancel: Arc<AtomicBool>) -> Self {
        Self {
            most,
            made: 0,
            cancel,
            reason: None,
        }
    }

    /// One more request answered; at the limit the turn is stopped.
    pub fn answered(&mut self) {
        self.made += 1;
        if self.made >= self.most && self.reason.is_none() {
            self.cancel.store(true, Ordering::Relaxed);
            self.reason = Some(format!(
                "stopped: this turn made {} requests, the most [limits] turn_requests allows ({})",
                self.made, self.most
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_turn_stops_at_the_configured_number_of_requests() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut limit = RequestLimit::new(2, Arc::clone(&cancel));
        limit.answered();
        assert!(!cancel.load(Ordering::Relaxed));
        assert_eq!(limit.reason, None);
        limit.answered();
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(
            limit.reason.as_deref(),
            Some("stopped: this turn made 2 requests, the most [limits] turn_requests allows (2)")
        );
    }
}
