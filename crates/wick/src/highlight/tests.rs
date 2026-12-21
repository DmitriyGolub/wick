use super::*;

fn kinds(language: &str, lines: &[&str]) -> Vec<Vec<(Token, String)>> {
    let language = language_of(language);
    let mut highlighter = Highlighter::new(language);
    lines
        .iter()
        .map(|line| {
            highlighter
                .tokens(line)
                .into_iter()
                .filter(|(token, _)| *token != Token::Plain)
                .map(|(token, text)| (token, text.to_owned()))
                .collect()
        })
        .collect()
}

fn language_of(name: &str) -> &'static Language {
    language(name).unwrap()
}

#[test]
fn finds_keywords_strings_numbers_comments_and_types() {
    let found = kinds("rust", &["let name: String = \"a // b\"; // note 42"]);
    assert_eq!(
        found[0],
        [
            (Token::Keyword, "let".to_owned()),
            (Token::Type, "String".to_owned()),
            (Token::Text, "\"a // b\"".to_owned()),
            (Token::Comment, "// note 42".to_owned()),
        ]
    );
}

#[test]
fn the_tokens_put_together_are_the_line() {
    let line = "def add(a, b):  # sum é 1.5";
    let mut highlighter = Highlighter::new(language_of("py"));
    let joined: String = highlighter
        .tokens(line)
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    assert_eq!(joined, line);
}

#[test]
fn numbers_inside_words_stay_plain() {
    let found = kinds("js", &["const v8 = x2 + 10"]);
    assert_eq!(
        found[0],
        [
            (Token::Keyword, "const".to_owned()),
            (Token::Number, "10".to_owned()),
        ]
    );
}

#[test]
fn a_block_comment_runs_on_into_the_next_lines() {
    let found = kinds("c", &["int a; /* one", "two", "end */ return a;"]);
    assert_eq!(found[0][1], (Token::Comment, "/* one".to_owned()));
    assert_eq!(found[1], [(Token::Comment, "two".to_owned())]);
    assert_eq!(found[2][0], (Token::Comment, "end */".to_owned()));
    assert_eq!(found[2][1], (Token::Keyword, "return".to_owned()));
}

#[test]
fn finds_the_language_by_tag_extension_or_file_name() {
    assert!(language("TypeScript").is_some());
    assert!(language_of_path("src/main.rs").is_some());
    assert!(language_of_path("build/Makefile").is_some());
    assert!(language_of_path("notes.unknown").is_none());
    assert!(language("").is_none());
}

#[test]
fn an_escaped_quote_does_not_end_the_string() {
    let found = kinds("sh", &[r#"echo "a \" b" # done"#]);
    assert_eq!(found[0][1], (Token::Text, r#""a \" b""#.to_owned()));
    assert_eq!(found[0][2], (Token::Comment, "# done".to_owned()));
}

#[test]
fn changed_ranges_cover_the_middle_the_lines_do_not_share() {
    let (old, new) = changed_ranges("let x = 1;", "let x = 22;").unwrap();
    assert_eq!((old, new), (8..9, 8..10));
    assert!(changed_ranges("abc", "xyz").is_none());
    assert!(changed_ranges("same", "same").is_none());
}

#[test]
fn paints_plain_text_without_codes() {
    let painter = Painter::plain();
    let mut highlighter = Highlighter::new(language_of("rust"));
    let line = "fn main() {}";
    assert_eq!(
        paint(painter, Some(&mut highlighter), line, Color::Moss),
        line
    );
    assert_eq!(
        paint_over(painter, None, line, Color::Added, Some(3..7)),
        line
    );
}
