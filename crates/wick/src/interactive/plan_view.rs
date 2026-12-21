//! The model's plan: one row above the input while steps are left, the whole list on Ctrl+T.

use wick_tools::{PlanItem, PlanStatus, plan_current, plan_progress};

use super::Interface;
use crate::style::Color;

const DONE_MARK: &str = "✔";
const DOING_MARK: &str = "▸";
const PENDING_MARK: &str = "□";

fn items(interface: &Interface) -> Vec<PlanItem> {
    interface
        .services
        .plan
        .lock()
        .map_or_else(|_| Vec::new(), |plan| plan.clone())
}

/// A new conversation starts without a plan.
pub fn forget(interface: &Interface) {
    if let Ok(mut plan) = interface.services.plan.lock() {
        plan.clear();
    }
}

/// `plan 2/5 · now: run the tests`, while a turn runs and some step is not done.
pub fn row(interface: &Interface) -> Option<String> {
    interface.turn.started?;
    let items = items(interface);
    let text = row_text(&items)?;
    let room = super::screen::terminal_width().saturating_sub(3);
    Some(format!(
        "  {}",
        interface
            .painter
            .paint(Color::Dim, &crate::text::cut(&text, room))
    ))
}

fn row_text(items: &[PlanItem]) -> Option<String> {
    let current = plan_current(items)?;
    let done = items
        .iter()
        .filter(|item| item.status == PlanStatus::Done)
        .count();
    Some(format!(
        "plan {done}/{} · now: {} · Ctrl+T shows it",
        items.len(),
        current.text
    ))
}

/// Ctrl+T: every step with its mark, in the scrollback.
pub fn print(interface: &mut Interface) {
    let items = items(interface);
    if items.is_empty() {
        interface.say("no plan yet; the model makes one for tasks of several steps");
        return;
    }
    interface.say(&format!("plan · {}", plan_progress(&items)));
    for item in &items {
        let (mark, color) = match item.status {
            PlanStatus::Done => (DONE_MARK, Color::Leaf),
            PlanStatus::Doing => (DOING_MARK, Color::Amber),
            PlanStatus::Pending => (PENDING_MARK, Color::Dim),
        };
        let line = format!(
            "  {} {}",
            interface.painter.paint(color, mark),
            item.text.replace('\n', " ")
        );
        interface.finished.push(line);
    }
    interface.finished.push(String::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str, status: PlanStatus) -> PlanItem {
        PlanItem {
            text: text.into(),
            status,
        }
    }

    #[test]
    fn the_row_names_the_running_step_and_goes_when_all_are_done() {
        let mut items = vec![
            item("read", PlanStatus::Done),
            item("run the tests", PlanStatus::Doing),
            item("fix", PlanStatus::Pending),
        ];
        assert_eq!(
            row_text(&items).as_deref(),
            Some("plan 1/3 · now: run the tests · Ctrl+T shows it")
        );
        for item in &mut items {
            item.status = PlanStatus::Done;
        }
        assert_eq!(row_text(&items), None);
        assert_eq!(row_text(&[]), None);
    }
}
