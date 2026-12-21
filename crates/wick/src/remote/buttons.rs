//! Questions and lists with buttons under them, and the data a pressed button sends back.

use std::fmt::Write;

use serde_json::{Value, json};

use super::text::{cut, escape};
use super::{Choice, Press, Question};

/// Lines of a diff or a command a question shows; the whole goes in a file.
const PREVIEW_LINES: usize = 30;
const PREVIEW_CHARS: usize = 2500;
const CALL_CHARS: usize = 200;
/// Telegram's limit for the data of one button, in bytes.
const DATA_BYTES: usize = 64;
/// Buttons in one row of a list.
const ROW_BUTTONS: usize = 2;

/// The question as HTML, and a caption for the file with the rest when the preview was cut.
pub fn question_html(question: &Question) -> (String, Option<String>) {
    let mut html = format!(
        "<b>{}</b>\n<code>{}</code>",
        escape(&question.title),
        escape(&cut(&question.call, CALL_CHARS))
    );
    let Some(preview) = &question.preview else {
        return (html, None);
    };
    let lines: Vec<&str> = preview.lines().collect();
    let mut shown = String::new();
    let mut count = 0;
    for line in &lines {
        if count == PREVIEW_LINES || shown.chars().count() + line.chars().count() > PREVIEW_CHARS {
            break;
        }
        shown.push_str(line);
        shown.push('\n');
        count += 1;
    }
    let _ = write!(html, "\n<pre>{}</pre>", escape(shown.trim_end()));
    if count == lines.len() {
        return (html, None);
    }
    let hidden = lines.len() - count;
    let _ = write!(html, "\n<i>… {hidden} more lines in the file below</i>");
    (
        html,
        Some(format!("the whole of {}", escape(&question.file_name))),
    )
}

/// Yes, Always and No under a question; Always only where it would apply.
pub fn approval_buttons(approval: u64, always: bool) -> Value {
    let button = |text: &str, choice: &str| json!({"text": text, "callback_data": format!("a:{approval}:{choice}")});
    let mut row = vec![button("Yes", "y")];
    if always {
        row.push(button("Always", "a"));
    }
    row.push(button("No", "n"));
    json!({"inline_keyboard": [row]})
}

/// One button for each `(value, label)`, two in a row; a value too long for a button is left
/// out.
pub fn pick_buttons(list: &str, values: &[(String, String)]) -> Value {
    let buttons: Vec<Value> = values
        .iter()
        .map(|(value, label)| (format!("p:{list}:{value}"), label))
        .filter(|(data, _)| data.len() <= DATA_BYTES)
        .map(|(data, label)| json!({"text": label, "callback_data": data}))
        .collect();
    let rows: Vec<Value> = buttons
        .chunks(ROW_BUTTONS)
        .map(|row| Value::Array(row.to_vec()))
        .collect();
    json!({ "inline_keyboard": rows })
}

/// `a:7:y` as question 7 and its choice, `p:mode:plan` as a pick from the list `mode`.
pub fn press(data: &str) -> Option<Press> {
    if let Some(pick) = data.strip_prefix("p:") {
        let (list, value) = pick.split_once(':')?;
        return Some(Press::Pick {
            list: list.to_owned(),
            value: value.to_owned(),
        });
    }
    let mut parts = data.split(':');
    if parts.next() != Some("a") {
        return None;
    }
    let approval = parts.next()?.parse().ok()?;
    let choice = match parts.next()? {
        "y" => Choice::Yes,
        "a" => Choice::Always,
        "n" => Choice::No,
        _ => return None,
    };
    Some(Press::Approval { approval, choice })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_button_sends() {
        assert_eq!(
            press("a:7:y"),
            Some(Press::Approval {
                approval: 7,
                choice: Choice::Yes
            })
        );
        assert_eq!(
            press("p:mode:auto-edit"),
            Some(Press::Pick {
                list: "mode".into(),
                value: "auto-edit".into()
            })
        );
        assert_eq!(press("a:7:x"), None);
        assert_eq!(press("other"), None);
    }

    #[test]
    fn a_long_preview_is_cut_and_the_rest_goes_in_a_file() {
        let diff: Vec<String> = (0..50)
            .map(|number| format!("+line {number} <b>"))
            .collect();
        let question = Question {
            title: "apply this edit?".into(),
            call: "edit src/main.rs".into(),
            preview: Some(diff.join("\n")),
            file_name: "edit.diff".into(),
            always: true,
        };
        let (html, rest) = question_html(&question);
        assert!(html.starts_with(
            "<b>apply this edit?</b>\n<code>edit src/main.rs</code>\n<pre>+line 0 &lt;b&gt;"
        ));
        assert!(html.ends_with("<i>… 20 more lines in the file below</i>"));
        assert_eq!(rest.as_deref(), Some("the whole of edit.diff"));
        let keyboard = approval_buttons(3, false);
        assert_eq!(
            keyboard["inline_keyboard"][0].as_array().map(Vec::len),
            Some(2)
        );
    }
}
