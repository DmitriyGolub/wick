//! Status for herdr-core (`hc`) through OSC 7501: inside an hc terminal wick says when it is
//! idle, working, waiting for an approval or done, so `hc wait`, hc templates and a parent
//! agent know when it has finished or needs a person. Outside hc nothing is written.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use super::Interface;

const NOTHING_SENT: u8 = 0;
const IDLE: u8 = 1;
const WORKING: u8 = 2;
const BLOCKED: u8 = 3;
const DONE: u8 = 4;

static LAST: AtomicU8 = AtomicU8::new(NOTHING_SENT);

/// Writes the status when it changed since the last report.
pub fn report(interface: &Interface) {
    if !inside_hc() {
        return;
    }
    let last = LAST.load(Ordering::Relaxed);
    let now = state(
        interface.approval.is_some(),
        interface.turn.started.is_some(),
        last,
    );
    if now != last {
        LAST.store(now, Ordering::Relaxed);
        super::terminal::write_now(sequence(now));
    }
}

fn inside_hc() -> bool {
    static INSIDE: OnceLock<bool> = OnceLock::new();
    *INSIDE.get_or_init(|| std::env::var_os("HC_TERMINAL_ID").is_some_and(|id| !id.is_empty()))
}

/// `idle` until the first turn, `done` after one.
fn state(approval: bool, turn_running: bool, last: u8) -> u8 {
    if approval {
        BLOCKED
    } else if turn_running {
        WORKING
    } else if matches!(last, WORKING | BLOCKED | DONE) {
        DONE
    } else {
        IDLE
    }
}

fn sequence(state: u8) -> &'static str {
    match state {
        WORKING => "\x1b]7501;state=working:app=wick\x1b\\",
        BLOCKED => "\x1b]7501;state=blocked:kind=permission:app=wick\x1b\\",
        DONE => "\x1b]7501;state=done:app=wick\x1b\\",
        _ => "\x1b]7501;state=idle:app=wick\x1b\\",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_until_a_turn_then_working_blocked_and_done() {
        assert_eq!(state(false, false, NOTHING_SENT), IDLE);
        assert_eq!(state(false, true, IDLE), WORKING);
        assert_eq!(state(true, true, WORKING), BLOCKED);
        assert_eq!(state(false, true, BLOCKED), WORKING);
        assert_eq!(state(false, false, WORKING), DONE);
        assert_eq!(state(false, false, DONE), DONE);
        assert_eq!(
            sequence(BLOCKED),
            "\x1b]7501;state=blocked:kind=permission:app=wick\x1b\\"
        );
    }
}
