use serde_json::json;

use super::*;

fn setup() -> (tempfile::TempDir, ToolContext) {
    let directory = tempfile::tempdir().unwrap();
    let context = ToolContext::new(
        directory.path().to_path_buf(),
        directory.path().join(".spill"),
    );
    (directory, context)
}

#[test]
fn edit_needs_a_fresh_read() {
    let (directory, context) = setup();
    std::fs::write(directory.path().join("a.txt"), "one\ntwo\n").unwrap();
    let edit = json!({"path": "a.txt", "old": "two", "new": "2"});
    assert!(
        run("edit", &edit, &context)
            .text
            .contains("read a.txt with the read tool before")
    );
    run("read", &json!({"path": "a.txt"}), &context);
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(directory.path().join("a.txt"), "one\nthree\n").unwrap();
    let edit = json!({"path": "a.txt", "old": "three", "new": "3"});
    let output = run(
        "edit",
        &json!({"path": "a.txt", "old": "two", "new": "2"}),
        &context,
    );
    assert!(
        output.text.contains("changed since you read it"),
        "{}",
        output.text
    );
    run("read", &json!({"path": "a.txt"}), &context);
    let output = run("edit", &edit, &context);
    assert!(!output.is_error, "{}", output.text);
    assert_eq!(
        std::fs::read_to_string(directory.path().join("a.txt")).unwrap(),
        "one\n3\n"
    );
}

#[test]
fn write_creates_and_keeps_crlf() {
    let (directory, context) = setup();
    let output = run(
        "write",
        &json!({"path": "new/b.txt", "content": "x\n"}),
        &context,
    );
    assert_eq!(output.text, "created new/b.txt (1 lines)");
    std::fs::write(directory.path().join("c.txt"), "a\r\nb\r\n").unwrap();
    run("read", &json!({"path": "c.txt"}), &context);
    run(
        "write",
        &json!({"path": "c.txt", "content": "a\nb\nc\n"}),
        &context,
    );
    assert_eq!(
        std::fs::read_to_string(directory.path().join("c.txt")).unwrap(),
        "a\r\nb\r\nc\r\n"
    );
}

#[test]
fn grep_and_glob_respect_gitignore() {
    let (directory, context) = setup();
    std::fs::create_dir(directory.path().join(".git")).unwrap();
    std::fs::write(directory.path().join(".gitignore"), "target/\n").unwrap();
    std::fs::create_dir(directory.path().join("target")).unwrap();
    std::fs::write(directory.path().join("target/x.rs"), "fn hidden() {}\n").unwrap();
    std::fs::write(directory.path().join("main.rs"), "fn main() {}\n").unwrap();
    assert_eq!(
        run("grep", &json!({"pattern": "fn \\w+"}), &context).text,
        "main.rs\n1:fn main() {}"
    );
    assert_eq!(
        run(
            "grep",
            &json!({"pattern": "fn \\w+", "glob": "**/*.rs"}),
            &context
        )
        .text,
        "main.rs\n1:fn main() {}"
    );
    assert_eq!(
        run("glob", &json!({"pattern": "**/*.rs"}), &context).text,
        "main.rs"
    );
}

#[test]
fn project_files_skip_ignored_and_hidden_ones() {
    let (directory, _context) = setup();
    std::fs::create_dir(directory.path().join(".git")).unwrap();
    std::fs::write(directory.path().join(".gitignore"), "build/\n").unwrap();
    std::fs::create_dir(directory.path().join("build")).unwrap();
    std::fs::write(directory.path().join("build/out.o"), "").unwrap();
    std::fs::create_dir(directory.path().join("src")).unwrap();
    std::fs::write(directory.path().join("src/lib.rs"), "").unwrap();
    assert_eq!(project_files(directory.path(), 10), ["src/lib.rs"]);
    assert_eq!(project_files(directory.path(), 0).len(), 0);
}

#[test]
fn glob_everything_still_skips_ignored_and_hidden_files() {
    let (directory, context) = setup();
    std::fs::create_dir(directory.path().join(".git")).unwrap();
    std::fs::write(directory.path().join(".git/config"), "").unwrap();
    std::fs::write(directory.path().join(".gitignore"), "secret.txt\nbuild/\n").unwrap();
    std::fs::write(directory.path().join("secret.txt"), "key").unwrap();
    std::fs::create_dir(directory.path().join("build")).unwrap();
    std::fs::write(directory.path().join("build/out.o"), "").unwrap();
    std::fs::create_dir(directory.path().join("src")).unwrap();
    std::fs::write(directory.path().join("src/lib.rs"), "").unwrap();
    assert_eq!(
        run("glob", &json!({"pattern": "**/*"}), &context).text,
        "src/lib.rs"
    );
    assert_eq!(
        run(
            "glob",
            &json!({"pattern": "src/*.rs", "path": "."}),
            &context
        )
        .text,
        "src/lib.rs"
    );
}
