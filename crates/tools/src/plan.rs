//! `plan`: the model keeps a short list of steps and marks where it stands; the interface shows
//! it above the input. The whole list is sent each time, so there is nothing to merge.

use serde_json::{Value, json};
use wick_wire::ToolSpec;

use crate::{ToolContext, ToolOutput};

pub const NAME: &str = "plan";
const DESCRIPTION: &str = "Keep a short plan for a task of several steps: send the whole list \
each time a step starts or ends. Status is pending, doing or done.";
const MOST_ITEMS: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pending,
    Doing,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub text: String,
    pub status: Status,
}

pub fn spec() -> ToolSpec {
    crate::spec::tool(
        NAME,
        DESCRIPTION,
        &json!({
            "items": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "text": {"type": "string"},
                        "status": {"type": "string", "enum": ["pending", "doing", "done"]},
                    },
                    "required": ["text", "status"],
                },
            },
        }),
        &["items"],
    )
}

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let items = match parse(arguments) {
        Ok(items) => items,
        Err(error) => return ToolOutput::error(error),
    };
    let reply = progress(&items);
    if let Ok(mut plan) = context.plan.lock() {
        *plan = items;
    }
    ToolOutput::ok(reply)
}

fn parse(arguments: &Value) -> Result<Vec<Item>, String> {
    let listed = arguments["items"]
        .as_array()
        .ok_or("items must be a list of {text, status}")?;
    if listed.len() > MOST_ITEMS {
        return Err(format!("at most {MOST_ITEMS} items; merge small steps"));
    }
    listed
        .iter()
        .map(|item| {
            let text = item["text"].as_str().unwrap_or_default().trim();
            if text.is_empty() {
                return Err("every item needs a text".to_owned());
            }
            let status = match item["status"].as_str().unwrap_or("pending") {
                "pending" => Status::Pending,
                "doing" | "in_progress" => Status::Doing,
                "done" | "completed" => Status::Done,
                other => {
                    return Err(format!(
                        "unknown status {other}; use pending, doing or done"
                    ));
                }
            };
            Ok(Item {
                text: text.to_owned(),
                status,
            })
        })
        .collect()
}

/// `2/5 done`, the words the tool answers with and the interface shows.
pub fn progress(items: &[Item]) -> String {
    let done = items
        .iter()
        .filter(|item| item.status == Status::Done)
        .count();
    format!("{done}/{} done", items.len())
}

/// The step that runs now: the one marked doing, else the first not done.
pub fn current(items: &[Item]) -> Option<&Item> {
    items
        .iter()
        .find(|item| item.status == Status::Doing)
        .or_else(|| items.iter().find(|item| item.status != Status::Done))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_kept_and_the_reply_counts_what_is_done() {
        let directory = tempfile::tempdir().unwrap();
        let context = ToolContext::new(directory.path().into(), directory.path().join("spill"));
        let reply = crate::run(
            NAME,
            &json!({"items": [
                {"text": "read the code", "status": "done"},
                {"text": "run the tests", "status": "doing"},
                {"text": "fix", "status": "pending"},
            ]}),
            &context,
        );
        assert_eq!(reply.text, "1/3 done");
        let plan = context.plan.lock().unwrap().clone();
        assert_eq!(plan.len(), 3);
        assert_eq!(
            current(&plan).map(|item| item.text.as_str()),
            Some("run the tests")
        );
    }

    #[test]
    fn a_bad_list_is_an_error_and_keeps_the_old_one() {
        let directory = tempfile::tempdir().unwrap();
        let context = ToolContext::new(directory.path().into(), directory.path().join("spill"));
        let bad = crate::run(
            NAME,
            &json!({"items": [{"text": "x", "status": "later"}]}),
            &context,
        );
        assert!(bad.is_error && bad.text.contains("later"));
        assert!(crate::run(NAME, &json!({}), &context).is_error);
        assert!(context.plan.lock().unwrap().is_empty());
    }

    #[test]
    fn the_current_step_is_the_first_unfinished_when_none_runs() {
        let items = vec![
            Item {
                text: "a".into(),
                status: Status::Done,
            },
            Item {
                text: "b".into(),
                status: Status::Pending,
            },
        ];
        assert_eq!(current(&items).map(|item| item.text.as_str()), Some("b"));
        assert_eq!(progress(&items), "1/2 done");
    }
}
