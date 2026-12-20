//! `allowed-tools` of a skill, written for Claude Code or the Agent Skills spec, turned into
//! wick permission rules: `Bash(git add:*)` becomes `bash(git add*)`, `Read` becomes `read`.

/// The rules in `value`: items split by commas, spaces or lines outside parentheses.
pub fn rules(value: &str) -> Vec<String> {
    let value = value.trim();
    let value = value
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(value);
    items(value)
        .iter()
        .map(|item| item.trim_matches(['"', '\'']))
        .filter(|item| !item.is_empty())
        .map(rule)
        .collect()
}

fn items(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for character in value.chars() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && (character == ',' || character.is_whitespace()) {
            items.push(std::mem::take(&mut current));
        } else {
            current.push(character);
        }
    }
    items.push(current);
    items
}

fn rule(item: &str) -> String {
    let (tool, pattern) = match item.split_once('(') {
        Some((tool, rest)) => (tool, rest.strip_suffix(')')),
        None => (item, None),
    };
    let tool = tool_name(tool.trim());
    match pattern.map(str::trim) {
        Some(pattern) if !pattern.is_empty() => {
            let pattern = if tool == "bash" {
                pattern.strip_suffix(":*").map_or_else(
                    || pattern.to_owned(),
                    |prefix| format!("{}*", prefix.trim_end()),
                )
            } else {
                pattern.strip_prefix("./").unwrap_or(pattern).to_owned()
            };
            format!("{tool}({pattern})")
        }
        _ => tool,
    }
}

fn tool_name(tool: &str) -> String {
    if tool.starts_with("mcp__") || tool.starts_with("mcp.") {
        return tool.to_owned();
    }
    match tool.to_lowercase().as_str() {
        "multiedit" => "edit".into(),
        "ls" => "glob".into(),
        lowered => lowered.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_claude_code_and_spec_spellings() {
        assert_eq!(
            rules("Bash(git add:*), Bash(git status), Read"),
            ["bash(git add*)", "bash(git status)", "read"]
        );
        assert_eq!(
            rules("Bash(npm run *) Edit(./src/**) mcp__docs__search"),
            ["bash(npm run *)", "edit(src/**)", "mcp__docs__search"]
        );
        assert_eq!(rules("[Grep, \"Glob\"]"), ["grep", "glob"]);
        assert_eq!(rules("Read\nMultiEdit"), ["read", "edit"]);
        assert_eq!(rules(""), Vec::<String>::new());
    }
}
