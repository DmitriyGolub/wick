//! A lenient reader for the YAML header of `SKILL.md`: top-level `key: value` pairs, quoted
//! values, `|` and `>` blocks, plain values over several lines and lists of `- item` lines,
//! which come back one item per line. Nested maps are skipped. An unquoted value with a colon is taken whole, as the Agent Skills guide advises.

use std::collections::HashMap;

/// The header fields and the Markdown after the header.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Document {
    pub fields: HashMap<String, String>,
    pub body: String,
}

/// Splits `text` into header and body; `None` when the file has no `---` header.
pub fn parse(text: &str) -> Option<Document> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut header = Vec::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        header.push(line);
    }
    if !closed {
        return None;
    }
    let body = lines.collect::<Vec<_>>().join("\n").trim().to_owned();
    Some(Document {
        fields: fields(&header),
        body,
    })
}

fn fields(header: &[&str]) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    let mut index = 0;
    while index < header.len() {
        let line = header[index];
        index += 1;
        if is_indented(line) || line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let opens_block = value.trim().is_empty();
        let continuation: Vec<&str> = header[index..]
            .iter()
            .take_while(|next| {
                is_indented(next)
                    || next.trim().is_empty()
                    || (opens_block && next.starts_with("- "))
            })
            .copied()
            .collect();
        index += continuation.len();
        fields.insert(key.trim().to_owned(), value_of(value.trim(), &continuation));
    }
    fields
}

fn is_indented(line: &str) -> bool {
    line.starts_with([' ', '\t'])
}

fn value_of(first: &str, continuation: &[&str]) -> String {
    let indicator = first.trim_end_matches(['-', '+']);
    if indicator == "|" {
        return literal(continuation);
    }
    if indicator == ">" {
        return folded(continuation);
    }
    if let Some(quoted) = unquote(first) {
        return quoted;
    }
    if first.is_empty() {
        return list(continuation);
    }
    let mut value = without_comment(first).to_owned();
    for line in continuation.iter().map(|line| line.trim()) {
        if !line.is_empty() {
            value.push(' ');
            value.push_str(line);
        }
    }
    value
}

/// The `- item` lines of a block list, one per line; empty for a nested map.
fn list(lines: &[&str]) -> String {
    lines
        .iter()
        .filter_map(|line| line.trim().strip_prefix("- "))
        .map(|item| unquote(item.trim()).unwrap_or_else(|| item.trim().to_owned()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn literal(lines: &[&str]) -> String {
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| line.get(indent..).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_owned()
}

fn folded(lines: &[&str]) -> String {
    let mut text = String::new();
    for line in lines.iter().map(|line| line.trim()) {
        if line.is_empty() {
            text.push('\n');
        } else {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push(' ');
            }
            text.push_str(line);
        }
    }
    text.trim().to_owned()
}

fn unquote(value: &str) -> Option<String> {
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner = &value[1..value.len() - 1];
        return Some(inner.replace("\\\"", "\"").replace("\\\\", "\\"));
    }
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        return Some(value[1..value.len() - 1].replace("''", "'"));
    }
    None
}

fn without_comment(value: &str) -> &str {
    value
        .find(" #")
        .map_or(value, |start| value[..start].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str, key: &str) -> String {
        parse(text).unwrap().fields[key].clone()
    }

    #[test]
    fn reads_plain_quoted_and_colon_values() {
        let text = "---\nname: pdf\ndescription: Use this when: the user asks # note\n\
                    license: 'it''s MIT'\ncompatibility: \"needs \\\"git\\\"\"\n---\n\n# Body\n";
        let document = parse(text).unwrap();
        assert_eq!(document.fields["name"], "pdf");
        assert_eq!(
            document.fields["description"],
            "Use this when: the user asks"
        );
        assert_eq!(document.fields["license"], "it's MIT");
        assert_eq!(document.fields["compatibility"], "needs \"git\"");
        assert_eq!(document.body, "# Body");
    }

    #[test]
    fn reads_blocks_and_skips_nested_maps() {
        let text = "---\ndescription: >-\n  Folds these\n  lines.\nnotes: |\n  one\n    two\n\
                    metadata:\n  author: someone\nlong: starts here\n  and goes on\n---\nbody";
        assert_eq!(field(text, "description"), "Folds these lines.");
        assert_eq!(field(text, "notes"), "one\n  two");
        assert_eq!(field(text, "metadata"), "");
        assert_eq!(field(text, "long"), "starts here and goes on");
    }

    #[test]
    fn reads_block_lists_indented_or_not() {
        let text = "---\nallowed-tools:\n  - Read\n  - \"Bash(git add:*)\"\nflat:\n- one\n- two: x\n\
                    name: after\n---\n";
        assert_eq!(field(text, "allowed-tools"), "Read\nBash(git add:*)");
        assert_eq!(field(text, "flat"), "one\ntwo: x");
        assert_eq!(field(text, "name"), "after");
    }

    #[test]
    fn no_header_or_unclosed_header_is_none() {
        assert_eq!(parse("# Just markdown"), None);
        assert_eq!(parse("---\nname: x\n"), None);
    }
}
