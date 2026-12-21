use crate::ToolContext;

/// Longer lines, such as minified code or source maps, are cut to this many characters: they
/// cost thousands of tokens and a model learns nothing from them.
const LONGEST_LINE: usize = 1000;

/// Keeps the start and the end of a long output, cuts very long lines and saves the whole of
/// it in the spill folder, in a file named `<kind>-<time>.log`.
pub fn shorten(output: &str, limit: usize, kind: &str, context: &ToolContext) -> String {
    let (trimmed, cut_lines) = cut_long_lines(output);
    let total = trimmed.chars().count();
    if total <= limit && cut_lines == 0 {
        return output.to_owned();
    }
    let saved = spill(output, kind, context).map_or_else(
        || "; the full output could not be saved".to_owned(),
        |path| format!("; full output in {path}, read it in parts"),
    );
    if total <= limit {
        return format!(
            "{trimmed}\n[… {cut_lines} lines longer than {LONGEST_LINE} characters were cut{saved} …]"
        );
    }
    let head: String = trimmed.chars().take(limit / 2).collect();
    let tail: String = trimmed.chars().skip(total - (limit - limit / 2)).collect();
    format!(
        "{head}\n[… {} characters cut from the middle{saved} …]\n{tail}",
        total - limit
    )
}

fn cut_long_lines(output: &str) -> (String, usize) {
    let mut cut_lines = 0;
    let lines: Vec<String> = output
        .split('\n')
        .map(|line| {
            let length = line.chars().count();
            if length <= LONGEST_LINE {
                return line.to_owned();
            }
            cut_lines += 1;
            let kept: String = line.chars().take(LONGEST_LINE).collect();
            format!("{kept} [… {} characters]", length - LONGEST_LINE)
        })
        .collect();
    (lines.join("\n"), cut_lines)
}

fn spill(output: &str, kind: &str, context: &ToolContext) -> Option<String> {
    std::fs::create_dir_all(&context.spill_dir).ok()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let path = context.spill_dir.join(format!("{kind}-{stamp}.log"));
    std::fs::write(&path, output).ok()?;
    Some(crate::slashed(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minified_line_is_cut_and_the_whole_output_saved() {
        let folder = tempfile::tempdir().unwrap();
        let context = ToolContext::new(folder.path().into(), folder.path().join("spill"));
        let output = format!("short\n{}\nend", "x".repeat(5000));
        let shown = shorten(&output, 12_000, "bash", &context);
        assert!(shown.starts_with("short\n"), "{shown}");
        assert!(shown.contains("[… 4000 characters]"), "{shown}");
        assert!(shown.contains("1 lines longer than 1000"), "{shown}");
        assert!(shown.chars().count() < 1500, "{shown}");
        let saved = std::fs::read_dir(folder.path().join("spill"))
            .unwrap()
            .count();
        assert_eq!(saved, 1);
        assert_eq!(shorten("ok\n", 12_000, "bash", &context), "ok\n");
    }
}
