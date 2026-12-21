//! The line of a `browser` call: `click "Sign in" · example.com`, with passwords hidden.

use serde_json::Value;

/// Typed text longer than this is cut on the line.
const TEXT_CHARS: usize = 40;

pub(super) fn summary(arguments: &Value) -> String {
    let text = |key: &str| arguments[key].as_str().unwrap_or_default().trim();
    let action = arguments["action"].as_str().unwrap_or("snapshot");
    let label = text("_label");
    let target = if label.is_empty() { text("ref") } else { label };
    let site = text("_domain");
    let typed = if arguments["_secret"].as_bool() == Some(true) {
        "•••".to_owned()
    } else {
        quoted(text("text"))
    };
    let line = match action {
        "open" => format!("open {}", without_scheme(text("url"))),
        "click" | "fill" => format!("{action} {target}"),
        "type" => format!("type {target} = {typed}"),
        "select" => format!("select {} in {target}", quoted(text("text"))),
        "press" => format!("press {}", first(text("text"), "Enter")),
        "scroll" => format!("scroll {}", first(text("text"), "down")),
        "wait" if !text("text").is_empty() => format!("wait for {}", quoted(text("text"))),
        "tabs" if !text("text").is_empty() => format!("tab {}", text("text")),
        "close" if !text("text").is_empty() => format!("close tab {}", text("text")),
        other => other.to_owned(),
    };
    let submits = arguments["submit"].as_bool() == Some(true);
    let line = if submits {
        format!("{line} and submit")
    } else {
        line
    };
    if site.is_empty() || action == "open" {
        line
    } else {
        format!("{line} · {site}")
    }
}

fn first<'text>(text: &'text str, default: &'text str) -> &'text str {
    if text.is_empty() { default } else { text }
}

fn quoted(text: &str) -> String {
    let mut short: String = text.chars().take(TEXT_CHARS).collect();
    if text.chars().count() > TEXT_CHARS {
        short.push('…');
    }
    format!("{short:?}")
}

fn without_scheme(url: &str) -> &str {
    url.split_once("://").map_or(url, |(_, rest)| rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lines_name_the_element_and_the_site() {
        let click = json!({"action": "click", "ref": "e3", "_label": "\"Sign in\"", "_domain": "example.com"});
        assert_eq!(summary(&click), "click \"Sign in\" · example.com");
        let open =
            json!({"action": "open", "url": "https://example.com/a", "_domain": "example.com"});
        assert_eq!(summary(&open), "open example.com/a");
    }

    #[test]
    fn passwords_stay_hidden() {
        let typed = json!({"action": "type", "ref": "e4", "text": "hunter2", "_label": "\"Password\"",
                           "_secret": true, "_domain": "example.com"});
        assert_eq!(summary(&typed), "type \"Password\" = ••• · example.com");
    }
}
