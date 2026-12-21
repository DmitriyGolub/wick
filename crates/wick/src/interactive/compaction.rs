//! `/compact` and the steps that free room in the context after a turn.

use std::time::Instant;

use super::{Interface, host};
use crate::render;
use crate::style::Color;

/// Share of the window, in percent, at which wick says once that the context fills.
const WARN_PERCENT: u64 = 80;

/// `/compact` folds older turns, `/compact summary` lets the model summarize instead.
pub fn command(interface: &mut Interface, argument: Option<&str>) {
    if argument == Some("summary") {
        compact(interface);
    } else if !fold(interface) {
        interface.say("nothing older than the last turns to fold");
    }
}

/// Folds older turns at once, without the model; true when something was folded.
fn fold(interface: &mut Interface) -> bool {
    let keep = keep_tokens(interface);
    let Some(session) = interface.session.as_mut() else {
        return false;
    };
    let Some(folded) = session.agent.fold(keep) else {
        return false;
    };
    session.checkpoints.clear();
    session.save_checkpoints();
    interface.meter.context = interface
        .meter
        .context
        .saturating_sub(folded.before.saturating_sub(folded.after));
    interface.say(&format!(
        "folded older turns · {} → {} tokens; tool output was dropped, the words were kept",
        render::thousands(folded.before),
        render::thousands(folded.after)
    ));
    true
}

fn budget(interface: &Interface) -> wick_agent::ContextBudget {
    wick_agent::ContextBudget::new(interface.model.window, interface.model.compact_at)
}

fn keep_tokens(interface: &Interface) -> u64 {
    budget(interface).keep_tokens()
}

pub fn compact(interface: &mut Interface) {
    let Some(session) = interface.session.take() else {
        return;
    };
    if session.agent.history.is_empty() {
        interface.session = Some(session);
        interface.say("nothing to compact yet");
        return;
    }
    interface.turn.compacting = true;
    interface.turn.started = Some(Instant::now());
    interface.turn.count += 1;
    let keep = keep_tokens(interface);
    host::start_compact(session, keep, interface.sender.clone());
}

/// Says once, when the context passes 80% of the window but not yet the limit, when wick will
/// free room by itself; says it again after the context dropped below.
pub fn warn_when_filling(interface: &mut Interface) {
    let budget = budget(interface);
    let (Some(window), Some(limit)) = (interface.model.window, budget.limit()) else {
        return;
    };
    let Some(text) = filling_warning(interface.meter.context, window, limit) else {
        interface.meter.warned = interface.meter.context * 100 >= WARN_PERCENT * window;
        return;
    };
    if !std::mem::replace(&mut interface.meter.warned, true) {
        let line = format!("  {}", interface.painter.paint(Color::Amber, &text));
        interface.finished.push(line);
    }
}

fn filling_warning(context: u64, window: u64, limit: u64) -> Option<String> {
    if window == 0 || context * 100 < WARN_PERCENT * window || context >= limit {
        return None;
    }
    Some(format!(
        "context {}% full · wick will fold older turns at {}% · /compact now",
        context * 100 / window,
        limit * 100 / window
    ))
}

/// After a turn, once the context passes the limit, frees room in steps and stops as soon as it
/// is below: old tool outputs are cleared, then older turns are folded, and only then does the
/// model summarize. Every step rewrites the cached prefix, so the cheapest goes first.
pub fn relieve_context(interface: &mut Interface) {
    let budget = budget(interface);
    let (Some(window), Some(limit)) = (interface.model.window, budget.limit()) else {
        return;
    };
    if interface.meter.context < limit {
        return;
    }
    let keep = budget.keep_tokens();
    if let Some(session) = interface.session.as_mut() {
        let masked = session
            .agent
            .mask_old_outputs(keep, budget.clear_at_least());
        if masked.outputs > 0 {
            interface.meter.context = interface.meter.context.saturating_sub(masked.tokens);
            interface.say(&format!(
                "cleared {} old tool outputs · about {} tokens freed; they can be fetched again",
                masked.outputs,
                render::thousands(masked.tokens)
            ));
        }
    }
    if interface.meter.context >= limit {
        fold(interface);
    }
    if interface.meter.context >= limit {
        interface.say(&format!(
            "the context is still {}% full; the model summarizes the conversation",
            interface.meter.context * 100 / window
        ));
        compact(interface);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_between_eighty_percent_and_the_limit() {
        assert_eq!(filling_warning(79, 100, 90), None);
        assert_eq!(
            filling_warning(82, 100, 90).as_deref(),
            Some("context 82% full · wick will fold older turns at 90% · /compact now")
        );
        assert_eq!(filling_warning(91, 100, 90), None);
        assert_eq!(filling_warning(5, 0, 0), None);
    }
}
