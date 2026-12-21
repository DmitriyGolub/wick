//! Output styles: a paragraph at the end of the system prompt that changes how the model
//! answers, not what it may do. The choice is kept in the state folder for the next start.

use crate::paths::Paths;

const HEADING: &str = "\n\n# Output style\n";
const FILE: &str = "output-style";

/// Every style by name, with what it asks of the model; `default` adds nothing.
pub const STYLES: &[(&str, &str, &str)] = &[
    ("default", "wick's own answers, short and to the point", ""),
    (
        "concise",
        "the fewest words: results, no walkthrough",
        "Answer in as few words as the task allows. Lead with the result; skip explanations of \
         what you did unless asked. No headings for short answers, no closing summaries.",
    ),
    (
        "explanatory",
        "explains the choices and the codebase as it works",
        "While you work, explain the reasoning behind your choices and what you learn about the \
         codebase: why a file matters, which pattern it follows, what a change trades off. Add a \
         short 'Insight' paragraph after a change when it teaches something about the code.",
    ),
    (
        "learning",
        "teaches: leaves small parts for you to write",
        "Act as a pair-programming teacher. Explain each step, and for small, self-contained \
         pieces of code (a function body, a condition, a test case) stop and ask the user to write \
         them, marking the spot with a TODO(human) comment and saying what it should do. Review \
         what they wrote before going on.",
    ),
];

/// The saved style's name, `default` when none is saved or it is unknown.
pub fn saved(paths: &Paths) -> &'static str {
    let text = std::fs::read_to_string(paths.state.join(FILE)).unwrap_or_default();
    find(text.trim()).map_or("default", |(name, _, _)| name)
}

pub fn save(paths: &Paths, name: &str) -> Result<(), String> {
    std::fs::create_dir_all(&paths.state)
        .and_then(|()| std::fs::write(paths.state.join(FILE), name))
        .map_err(|error| format!("cannot save the style: {error}"))
}

pub fn find(name: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    STYLES.iter().find(|(known, _, _)| *known == name)
}

/// The system prompt with the style's paragraph in place of any earlier one.
pub fn apply(system: &mut String, name: &str) {
    if let Some(start) = system.find(HEADING) {
        system.truncate(start);
    }
    if let Some((_, _, text)) = find(name).filter(|(_, _, text)| !text.is_empty()) {
        system.push_str(HEADING);
        system.push_str(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_replaces_the_one_before_and_default_removes_it() {
        let mut system = "You are wick.".to_owned();
        apply(&mut system, "concise");
        assert!(system.starts_with("You are wick.\n\n# Output style\nAnswer in as few"));
        apply(&mut system, "learning");
        assert_eq!(system.matches(HEADING).count(), 1);
        assert!(system.contains("TODO(human)"));
        apply(&mut system, "default");
        assert_eq!(system, "You are wick.");
    }

    #[test]
    fn the_choice_is_kept_and_unknown_names_read_as_default() {
        let folder = tempfile::tempdir().unwrap();
        let paths = Paths {
            config: folder.path().join("config"),
            state: folder.path().join("state"),
        };
        assert_eq!(saved(&paths), "default");
        save(&paths, "explanatory").unwrap();
        assert_eq!(saved(&paths), "explanatory");
        save(&paths, "shouty").unwrap();
        assert_eq!(saved(&paths), "default");
    }
}
