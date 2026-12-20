use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnTimeout {
    Allow,
    Deny,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HookDecision {
    Allow { replaced_input: Option<Value> },
    Deny { reason: String },
}

/// Maps a hook script's exit to a decision. Guard hooks fail closed unless told otherwise.
pub fn decide(
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
    on_failure: OnTimeout,
) -> HookDecision {
    match exit_code {
        Some(0) => HookDecision::Allow {
            replaced_input: replaced_input(stdout),
        },
        Some(2) => HookDecision::Deny {
            reason: stderr.trim().to_owned(),
        },
        _ if on_failure == OnTimeout::Allow => HookDecision::Allow {
            replaced_input: None,
        },
        _ => HookDecision::Deny {
            reason: format!("hook failed or timed output: {}", stderr.trim()),
        },
    }
}

fn replaced_input(stdout: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(stdout.trim()).ok()?;
    value.get("input").cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exit_two_denies_with_stderr_as_reason() {
        let decision = decide(Some(2), "", "no rm in CI\n", OnTimeout::Allow);
        assert_eq!(
            decision,
            HookDecision::Deny {
                reason: "no rm in CI".into()
            }
        );
    }

    #[test]
    fn timeout_fails_closed_by_default() {
        assert!(matches!(
            decide(None, "", "", OnTimeout::Deny),
            HookDecision::Deny { .. }
        ));
        assert!(matches!(
            decide(None, "", "", OnTimeout::Allow),
            HookDecision::Allow { .. }
        ));
    }

    #[test]
    fn exit_zero_may_replace_input() {
        let decision = decide(
            Some(0),
            r#"{"input":{"command":"ls"}}"#,
            "",
            OnTimeout::Deny,
        );
        assert_eq!(
            decision,
            HookDecision::Allow {
                replaced_input: Some(json!({"command": "ls"}))
            }
        );
    }
}
