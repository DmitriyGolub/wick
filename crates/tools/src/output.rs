use crate::ToolContext;

/// Keeps the start and the end of a long output and saves the whole of it in the spill folder,
/// in a file named `<kind>-<time>.log`.
pub fn shorten(output: &str, limit: usize, kind: &str, context: &ToolContext) -> String {
    let total = output.chars().count();
    if total <= limit {
        return output.to_owned();
    }
    let head: String = output.chars().take(limit / 2).collect();
    let tail: String = output.chars().skip(total - (limit - limit / 2)).collect();
    let saved = spill(output, kind, context).map_or_else(
        || "; the full output could not be saved".to_owned(),
        |path| format!("; full output in {path}, read it in parts"),
    );
    format!(
        "{head}\n[… {} characters cut from the middle{saved} …]\n{tail}",
        total - limit
    )
}

fn spill(output: &str, kind: &str, context: &ToolContext) -> Option<String> {
    std::fs::create_dir_all(&context.spill_dir).ok()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let path = context.spill_dir.join(format!("{kind}-{stamp}.log"));
    std::fs::write(&path, output).ok()?;
    Some(path.display().to_string())
}
