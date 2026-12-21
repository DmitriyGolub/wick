//! The `browser` tool: looking at pages runs freely, while going to a site not visited yet,
//! sending a form, downloading and uploading ask. The browser tool itself tells which a call
//! is, in the fields it adds before the check: `_domain` and `_asks`.

use serde_json::Value;

use super::{Decision, Mode, Permissions, decision};

pub(super) const NAME: &str = "browser";

/// Actions that only look at the page; plan mode also allows `open`.
const LOOKING: [&str; 7] = [
    "snapshot",
    "read",
    "scroll",
    "wait",
    "tabs",
    "screenshot",
    "close",
];

const PLAN_BROWSER: &str =
    "plan mode: the browser may only open pages and read them; describe the rest in the plan";

/// The call without the fields only wick may add, so a model cannot write them itself.
pub fn without_private_fields(arguments: &mut Value) {
    if let Some(object) = arguments.as_object_mut() {
        object.retain(|key, _| !key.starts_with('_'));
    }
}

/// The site a browser call acts on, which `browser(domain:…)` rules match.
pub(super) fn domain(arguments: &Value) -> String {
    arguments["_domain"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

impl Permissions {
    pub(super) fn decide_browser(&self, arguments: &Value, target: &str) -> Decision {
        let action = arguments["action"].as_str().unwrap_or("snapshot");
        let looking = LOOKING.contains(&action);
        if self.mode == Mode::Plan && !looking && action != "open" {
            return Decision::Deny(PLAN_BROWSER.into());
        }
        if looking {
            return Decision::Allow;
        }
        if let Some(kind) = self.last_match(NAME, target) {
            return decision(kind);
        }
        let undescribed = arguments["_asks"].as_str().is_none();
        let asks = arguments["_asks"].as_str().unwrap_or_default();
        if self.mode == Mode::Yolo
            || (asks.is_empty() && !undescribed)
            || self.skill_allows(NAME, target)
        {
            Decision::Allow
        } else {
            Decision::Ask
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn decide(mode: Mode, allow: &[&str], arguments: &Value) -> Decision {
        let allow: Vec<String> = allow.iter().map(|rule| (*rule).to_owned()).collect();
        Permissions::new(mode, &allow, &[], &[]).decide(NAME, arguments, Path::new("/project"))
    }

    #[test]
    fn looking_runs_and_new_sites_ask() {
        let snapshot = json!({"action": "snapshot", "_domain": "example.com", "_asks": ""});
        assert_eq!(decide(Mode::Ask, &[], &snapshot), Decision::Allow);
        let open = json!({"action": "open", "_domain": "example.com", "_asks": "opens a site"});
        assert_eq!(decide(Mode::Ask, &[], &open), Decision::Ask);
        assert_eq!(decide(Mode::Yolo, &[], &open), Decision::Allow);
        let click = json!({"action": "click", "_domain": "example.com", "_asks": ""});
        assert_eq!(decide(Mode::Ask, &[], &click), Decision::Allow);
        let undescribed = json!({"action": "click", "ref": "e1"});
        assert_eq!(decide(Mode::Ask, &[], &undescribed), Decision::Ask);
    }

    #[test]
    fn a_domain_rule_spares_the_question() {
        let submit = json!({"action": "click", "_domain": "docs.rs", "_asks": "submits a form"});
        assert_eq!(decide(Mode::Ask, &[], &submit), Decision::Ask);
        assert_eq!(
            decide(Mode::Ask, &["browser(domain:docs.rs)"], &submit),
            Decision::Allow
        );
        assert_eq!(
            decide(Mode::Ask, &["browser(domain:other.rs)"], &submit),
            Decision::Ask
        );
    }

    #[test]
    fn plan_mode_only_opens_and_reads() {
        let click = json!({"action": "click", "_domain": "example.com", "_asks": ""});
        assert!(matches!(decide(Mode::Plan, &[], &click), Decision::Deny(_)));
        let read = json!({"action": "read", "_domain": "example.com"});
        assert_eq!(decide(Mode::Plan, &[], &read), Decision::Allow);
        let open = json!({"action": "open", "_domain": "example.com", "_asks": "opens a site"});
        assert_eq!(decide(Mode::Plan, &[], &open), Decision::Ask);
    }

    #[test]
    fn always_covers_the_site() {
        let call = json!({"action": "open", "_domain": "Docs.rs", "_asks": "opens a site"});
        assert_eq!(
            super::super::always_rule(NAME, &call, Path::new("/project")),
            Some("browser(domain:docs.rs)".into())
        );
    }
}
