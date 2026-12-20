const SECRET_PREFIXES: &[(&str, usize)] = &[
    ("sk-", 20),
    ("ghp_", 30),
    ("github_pat_", 30),
    ("AKIA", 16),
    ("xoxb-", 20),
    ("xoxp-", 20),
    ("glpat-", 20),
    ("AIza", 30),
    ("gsk_", 30),
    ("hf_", 30),
    ("xai-", 30),
];

/// Replaces strings that look like API keys before they reach the session file or logs.
pub fn secrets(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((start, prefix, minimum)) = next_candidate(rest) {
        let token_end = rest[start + prefix.len()..]
            .find(|character: char| {
                !(character.is_ascii_alphanumeric() || "_-".contains(character))
            })
            .map_or(rest.len(), |offset| start + prefix.len() + offset);
        output.push_str(&rest[..start]);
        if token_end - start - prefix.len() >= minimum {
            output.push_str(prefix);
            output.push_str("[redacted]");
        } else {
            output.push_str(&rest[start..token_end]);
        }
        rest = &rest[token_end..];
    }
    output.push_str(rest);
    output
}

fn next_candidate(text: &str) -> Option<(usize, &'static str, usize)> {
    SECRET_PREFIXES
        .iter()
        .filter_map(|(prefix, minimum)| text.find(prefix).map(|start| (start, *prefix, *minimum)))
        .min_by_key(|(start, _, _)| *start)
}

#[cfg(test)]
mod tests {
    use super::secrets;

    #[test]
    fn hides_keys_and_keeps_short_lookalikes() {
        let text = "key sk-abcdefghijklmnopqrstuvwxyz123 and task-1 and sk-short";
        assert_eq!(secrets(text), "key sk-[redacted] and task-1 and sk-short");
    }
}
