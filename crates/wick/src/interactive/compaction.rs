//! `/compact` and the steps that free room in the context after a turn.

use std::time::Instant;

use super::{Interface, host};
use crate::render;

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
