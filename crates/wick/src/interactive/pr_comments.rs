//! `/pr-comments [PR]`: the review comments of the current branch's pull request, fetched with
//! `gh`, shown and handed to the model with the next message.

use std::path::Path;

use serde_json::Value;

use super::Interface;
use super::host::in_background;

/// Characters of comments handed to the model; longer threads are cut at the end.
const MOST_CHARACTERS: usize = 30_000;

pub fn fetch(interface: &mut Interface, wanted: Option<&str>) {
    let root = interface.root.clone();
    let wanted = wanted.map(str::to_owned);
    interface.say("fetching the pull request's comments with gh…");
    in_background(
        &interface.sender,
        move || comments(&root, wanted.as_deref()),
        |interface, found| match found {
            Ok((number, text)) => {
                let count = text.lines().filter(|line| line.starts_with("### ")).count();
                for line in text.lines() {
                    interface.say(line);
                }
                interface.shell_notes.push(format!(
                    "[wick: the review comments of pull request #{number}, fetched by the user:]\n{text}"
                ));
                interface.say(&format!(
                    "{count} comments of #{number}; they go to the model with your next message"
                ));
                interface.finished.push(String::new());
            }
            Err(problem) => interface.say(&problem),
        },
    );
}

/// The pull request's number and its comments as Markdown.
fn comments(root: &Path, wanted: Option<&str>) -> Result<(u64, String), String> {
    let mut view = vec!["pr", "view", "--json", "number,comments,reviews"];
    view.extend(wanted);
    let pull = gh(root, &view)?;
    let number = pull["number"]
        .as_u64()
        .ok_or("gh did not name the pull request")?;
    let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}/comments");
    let inline = gh(root, &["api", "--paginate", "--slurp", &path])?;
    let text = markdown(&pull, &inline);
    if text.is_empty() {
        return Err(format!("pull request #{number} has no comments"));
    }
    let end = text.floor_char_boundary(MOST_CHARACTERS);
    Ok((number, text[..end].to_owned()))
}

fn gh(root: &Path, arguments: &[&str]) -> Result<Value, String> {
    let output = std::process::Command::new("gh")
        .args(arguments)
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| {
            format!("cannot run gh ({error}); install the GitHub CLI and gh auth login")
        })?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        return Err(format!("gh: {}", reason.lines().next().unwrap_or("failed")));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| format!("gh answered oddly: {error}"))
}

/// Reviews and conversation comments first, then inline comments with their file and line.
fn markdown(pull: &Value, inline: &Value) -> String {
    let mut sections = Vec::new();
    let author = |item: &Value| {
        item["author"]["login"]
            .as_str()
            .unwrap_or("someone")
            .to_owned()
    };
    for review in pull["reviews"].as_array().into_iter().flatten() {
        let body = review["body"].as_str().unwrap_or_default().trim();
        if !body.is_empty() {
            let state = review["state"].as_str().unwrap_or_default().to_lowercase();
            sections.push(format!("### {} ({state})\n{body}", author(review)));
        }
    }
    for comment in pull["comments"].as_array().into_iter().flatten() {
        let body = comment["body"].as_str().unwrap_or_default().trim();
        sections.push(format!("### {}\n{body}", author(comment)));
    }
    let pages = inline.as_array().into_iter().flatten();
    for comment in pages.flat_map(|page| page.as_array().cloned().unwrap_or_default()) {
        let login = comment["user"]["login"].as_str().unwrap_or("someone");
        let path = comment["path"].as_str().unwrap_or_default();
        let line = comment["line"]
            .as_u64()
            .or_else(|| comment["original_line"].as_u64())
            .map_or_else(String::new, |line| format!(":{line}"));
        let body = comment["body"].as_str().unwrap_or_default().trim();
        sections.push(format!("### {login} on {path}{line}\n{body}"));
    }
    sections.join("\n\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn comments_read_as_markdown_with_files_and_lines() {
        let pull = json!({
            "number": 7,
            "reviews": [
                {"author": {"login": "ann"}, "state": "CHANGES_REQUESTED", "body": "Needs tests"},
                {"author": {"login": "bob"}, "state": "APPROVED", "body": ""}
            ],
            "comments": [{"author": {"login": "cy"}, "body": "Thanks"}]
        });
        let inline = json!([[{"user": {"login": "ann"}, "path": "src/a.rs", "line": 12, "body": "Off by one"}]]);
        let text = markdown(&pull, &inline);
        assert_eq!(
            text,
            "### ann (changes_requested)\nNeeds tests\n\n### cy\nThanks\n\n### ann on src/a.rs:12\nOff by one"
        );
    }
}
