//! What the page wrote to its console: logs, errors, warnings and uncaught exceptions, collected by a
//! script that runs before the page's own, and shown under the next reply. A canvas app has no
//! text to snapshot, so its console is often the only sign of what went wrong.

use serde_json::{Value, json};

use super::session::Session;

/// Lines kept between two replies; older ones are dropped.
const MOST_LINES: usize = 20;
/// Characters kept of one line.
const LONGEST_LINE: usize = 300;

const CAPTURE: &str = r"(() => {
  if (window.__wickConsole) return;
  const kept = [];
  window.__wickConsole = kept;
  const keep = (kind, parts) => {
    const text = parts.map((part) => {
      if (part instanceof Error) return part.stack || String(part);
      if (typeof part === 'object') { try { return JSON.stringify(part); } catch { return String(part); } }
      return String(part);
    }).join(' ').replace(/%[cs]/g, '');
    kept.push(kind + ': ' + text);
    if (kept.length > 40) kept.shift();
  };
  for (const kind of ['error', 'warn', 'log', 'info']) {
    const original = console[kind].bind(console);
    console[kind] = (...parts) => { keep(kind, parts); original(...parts); };
  }
  const groupOriginal = console.groupCollapsed.bind(console);
  console.groupCollapsed = (...parts) => { keep('warn', parts.filter((part) => typeof part === 'string' && !/^(color|font|background)/.test(part))); groupOriginal(...parts); };
  window.addEventListener('error', (event) => keep('uncaught', [event.error || event.message]));
  window.addEventListener('unhandledrejection', (event) => keep('unhandled rejection', [event.reason]));
})();";

const TAKE: &str = "(() => { const kept = window.__wickConsole || []; \
const lines = kept.splice(0, kept.length); return lines; })()";

/// Makes every page the tab loads from now on keep its console lines.
pub fn install(session: &mut Session, page_session: &str) {
    let _ = session.connection.page(
        page_session,
        "Page.addScriptToEvaluateOnNewDocument",
        json!({"source": CAPTURE}),
    );
}

impl Session {
    /// The console lines since the last call, as lines for the reply.
    pub fn console_lines(&mut self) -> Vec<String> {
        let Ok(value) = self.evaluate(TAKE) else {
            return Vec::new();
        };
        shown(&value)
    }
}

fn shown(value: &Value) -> Vec<String> {
    let lines: Vec<&str> = value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut kept: Vec<String> = Vec::new();
    for line in &lines[lines.len().saturating_sub(MOST_LINES)..] {
        let first = line.lines().next().unwrap_or_default();
        let said = first.split_once(": ").map_or(first, |(_, said)| said);
        if said.trim_start().starts_with("at ") {
            continue;
        }
        let cut: String = first.chars().take(LONGEST_LINE).collect();
        if kept.last() != Some(&format!("console {cut}")) {
            kept.push(format!("console {cut}"));
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_lines_are_cut_and_repeats_folded() {
        let long = format!("error: {}\n    at stack", "x".repeat(400));
        let value = json!([
            "warn: Graphics#beginFill is deprecated",
            "warn: Graphics#beginFill is deprecated",
            long
        ]);
        let lines = shown(&value);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "console warn: Graphics#beginFill is deprecated");
        assert_eq!(lines[1].chars().count(), "console ".len() + LONGEST_LINE);
        assert_eq!(shown(&json!(null)), Vec::<String>::new());
    }
}
