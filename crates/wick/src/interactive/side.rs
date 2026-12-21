//! `/btw QUESTION`: a side question answered from the conversation as it is, without tools. The
//! answer is shown dimmed and neither the question nor the answer joins the conversation.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::Interface;
use super::host::in_background;
use super::screen::terminal_width;

pub fn ask(interface: &mut Interface, question: Option<&str>) {
    let Some(question) = question else {
        interface.say("/btw QUESTION asks aside; the answer stays out of the conversation");
        return;
    };
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let request = session
        .agent
        .side_question(question, Arc::new(AtomicBool::new(false)));
    interface.say("asking aside…");
    in_background(&interface.sender, move || request.ask(), answered);
}

fn answered(
    interface: &mut Interface,
    result: Result<(String, wick_wire::Usage), wick_wire::WireError>,
) {
    match result {
        Ok((text, usage)) => {
            interface.meter.usage.add(usage);
            interface.meter.spend.add(&usage, interface.meter.price);
            let model = interface.model.name.clone();
            let price = interface.meter.price;
            let kind = crate::spend::Kind::Side;
            interface.spending.record(&model, kind, usage, price);
            let width = terminal_width().saturating_sub(4).max(20);
            let text = if text.is_empty() {
                "(no answer)"
            } else {
                &text
            };
            for line in text.lines() {
                for row in crate::markdown::wrap_plain(line, width) {
                    interface.say(&row);
                }
            }
        }
        Err(
            wick_wire::WireError::Permanent { message, .. }
            | wick_wire::WireError::Transient { message, .. },
        ) => interface.say(&format!("the side question failed: {message}")),
    }
    interface.finished.push(String::new());
}
