//! What the model reads of a page: the lines `page.js` makes of the screen, cut to a budget,
//! and after an action only the lines that changed.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde_json::Value;

/// One line of a page and where it is: above the screen, on it or below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub at: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub lines: Vec<Line>,
    pub modal: bool,
    pub captcha: bool,
    pub next_ref: u64,
}

/// A diff bigger than this share of the page is sent as the whole page instead.
const DIFF_SHARE: f64 = 0.5;

pub fn parse(value: &Value) -> Page {
    let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
    let notes: Vec<&str> = value["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Page {
        url: text("url"),
        title: text("title"),
        lines: value["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|line| Line {
                text: line["text"].as_str().unwrap_or_default().to_owned(),
                at: line["at"].as_i64().unwrap_or(0),
            })
            .collect(),
        modal: notes.contains(&"modal"),
        captcha: notes.contains(&"captcha"),
        next_ref: value["next"].as_u64().unwrap_or(1),
    }
}

/// The first line of every reply: where the browser is.
pub fn heading(page: &Page) -> String {
    let title = page.title.trim();
    if title.is_empty() {
        format!("page: {}", page.url)
    } else {
        format!("page: {title} — {}", page.url)
    }
}

/// Notes about the page itself that the model must not miss.
pub fn warnings(page: &Page, headless: bool) -> Vec<String> {
    let mut notes = Vec::new();
    if page.captcha {
        let place = if headless {
            "the browser runs headless: ask the user to run /browser show, solve it there"
        } else {
            "ask the user to solve it in the browser window"
        };
        notes.push(format!(
            "CAPTCHA or bot check on this page. Do not try to solve or bypass it: stop, {place}, \
             then take a snapshot."
        ));
    }
    if page.modal {
        notes.push("a dialog is open; only its content is listed".into());
    }
    notes
}

/// The page cut to `budget` characters: the screen first, then what follows below it, with
/// how much is left above and below.
pub fn render(page: &Page, budget: usize) -> String {
    let total: usize = page.lines.iter().map(|line| line.text.len() + 1).sum();
    if total <= budget {
        return join(page.lines.iter());
    }
    let above = page.lines.iter().filter(|line| line.at < 0).count();
    let mut shown = Vec::new();
    let mut used = 0;
    let mut cut = 0;
    for line in page.lines.iter().filter(|line| line.at >= 0) {
        if used + line.text.len() < budget {
            used += line.text.len() + 1;
            shown.push(line);
        } else {
            cut += 1;
        }
    }
    let mut text = String::new();
    if above > 0 {
        let _ = writeln!(text, "({above} lines above; scroll up to see them)");
    }
    text.push_str(&join(shown.into_iter()));
    if cut > 0 {
        let _ = write!(
            text,
            "\n({cut} more lines below; scroll down, or `read` for the whole text)"
        );
    }
    text
}

fn join<'line>(lines: impl Iterator<Item = &'line Line>) -> String {
    lines
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The lines that came and went since `before`, or `None` when the page is new or changed so
/// much that the whole of it reads better.
pub fn diff(before: &[String], page: &Page, budget: usize) -> Option<String> {
    if before.is_empty() {
        return None;
    }
    let mut left: HashMap<&str, usize> = HashMap::new();
    for line in before {
        *left.entry(line.as_str()).or_default() += 1;
    }
    let mut added = Vec::new();
    for line in &page.lines {
        match left.get_mut(line.text.as_str()) {
            Some(count) if *count > 0 => *count -= 1,
            _ => added.push(format!("+ {}", line.text)),
        }
    }
    let mut removed: Vec<String> = Vec::new();
    for line in before {
        if let Some(count) = left.get_mut(line.as_str())
            && *count > 0
        {
            *count -= 1;
            removed.push(format!("- {line}"));
        }
    }
    let changed = added.len() + removed.len();
    if changed == 0 {
        return Some("no visible change".into());
    }
    if changed as f64 > DIFF_SHARE * page.lines.len().max(1) as f64 {
        return None;
    }
    let text = changes(&removed, &added);
    (text.len() <= budget).then_some(text)
}

/// `- old` and `+ new` lines; an element that only changed state shows once as `~ new`.
fn changes(removed: &[String], added: &[String]) -> String {
    let reference = |line: &str| {
        line.get(2..)
            .filter(|rest| rest.starts_with("[e"))
            .and_then(|rest| rest.split_once(']'))
            .map(|(reference, _)| reference.to_owned())
    };
    let changed: Vec<String> = added
        .iter()
        .filter_map(|line| reference(line))
        .filter(|wanted| {
            removed
                .iter()
                .any(|line| reference(line).as_ref() == Some(wanted))
        })
        .collect();
    let paired = |line: &String| reference(line).is_some_and(|found| changed.contains(&found));
    let mut lines: Vec<String> = removed
        .iter()
        .filter(|line| !paired(line))
        .cloned()
        .collect();
    for line in added {
        if paired(line) {
            lines.push(format!("~ {}", &line[2..]));
        } else {
            lines.push(line.clone());
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(lines: &[(&str, i64)]) -> Page {
        Page {
            url: "https://example.com/".into(),
            lines: lines
                .iter()
                .map(|(text, at)| Line {
                    text: (*text).into(),
                    at: *at,
                })
                .collect(),
            ..Page::default()
        }
    }

    #[test]
    fn a_small_page_is_shown_whole() {
        let small = page(&[("# Sign in", 0), ("[e1] button \"Go\"", 1)]);
        assert_eq!(render(&small, 1000), "# Sign in\n[e1] button \"Go\"");
    }

    #[test]
    fn a_long_page_says_what_is_left_above_and_below() {
        let long = page(&[("old", -1), ("one", 0), ("two", 0), ("three", 1)]);
        let text = render(&long, 9);
        assert!(text.starts_with("(1 lines above"), "{text}");
        assert!(text.contains("one\ntwo"), "{text}");
        assert!(text.ends_with("`read` for the whole text)"), "{text}");
    }

    #[test]
    fn diff_lists_only_changed_lines() {
        let before: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
        let after = page(&[("a", 0), ("b", 0), ("c", 0), ("d", 0), ("f", 0)]);
        let text = diff(&before, &after, 1000).unwrap();
        assert_eq!(text, "- e\n+ f");
        assert_eq!(
            diff(&before, &page(&[("x", 0)]), 1000),
            None,
            "a new page is sent whole"
        );
        let same = page(&[("a", 0), ("b", 0), ("c", 0), ("d", 0), ("e", 0)]);
        assert_eq!(diff(&before, &same, 1000).unwrap(), "no visible change");
    }

    #[test]
    fn an_element_that_changed_shows_once() {
        let before: Vec<String> = ["# Form", "[e1] textbox \"Name\" value=\"\"", "a", "b"]
            .map(String::from)
            .to_vec();
        let after = page(&[
            ("# Form", 0),
            ("[e1] textbox \"Name\" value=\"Ada\"", 0),
            ("a", 0),
            ("b", 0),
        ]);
        assert_eq!(
            diff(&before, &after, 1000).unwrap(),
            "~ [e1] textbox \"Name\" value=\"Ada\""
        );
    }

    #[test]
    fn parse_reads_notes_and_refs() {
        let value = json!({"url": "u", "title": "t", "lines": [{"text": "x", "at": 1}],
                           "notes": ["captcha"], "next": 7});
        let parsed = parse(&value);
        assert!(parsed.captcha && !parsed.modal);
        assert_eq!(parsed.next_ref, 7);
        assert_eq!(heading(&parsed), "page: t — u");
    }
}
