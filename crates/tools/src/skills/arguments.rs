//! What the user typed after `/name`, put into the text of a skill or command: `$ARGUMENTS` is
//! all of it, `$1` to `$9` single words, quotes keeping spaces inside one word.

/// `body` with the arguments in place, and whether it had a place for them.
pub fn fill(body: &str, arguments: &str) -> (String, bool) {
    let words = split(arguments);
    let mut output = String::with_capacity(body.len());
    let mut used = false;
    let mut rest = body;
    while let Some(start) = rest.find('$') {
        output.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(tail) = after.strip_prefix("ARGUMENTS") {
            output.push_str(arguments);
            used = true;
            rest = tail;
            continue;
        }
        if let Some(index) = position(after) {
            output.push_str(words.get(index).map_or("", String::as_str));
            used = true;
            rest = &after[1..];
        } else {
            output.push('$');
            rest = after;
        }
    }
    output.push_str(rest);
    (output, used)
}

/// For text after a `$` that starts with `1` to `9`, the index of that word.
fn position(after: &str) -> Option<usize> {
    match after.as_bytes().first() {
        Some(digit @ b'1'..=b'9') => Some(usize::from(digit - b'1')),
        _ => None,
    }
}

fn split(arguments: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for character in arguments.chars() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => current.push(character),
            (None, '"' | '\'') => {
                quote = Some(character);
                started = true;
            }
            (None, _) if character.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (None, _) => {
                current.push(character);
                started = true;
            }
        }
    }
    if started {
        words.push(current);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_all_arguments_and_single_words() {
        let (text, used) = fill("Fix #$1 in $2: $ARGUMENTS ($3)", "42 \"src/a b.rs\" now");
        assert!(used);
        assert_eq!(text, "Fix #42 in src/a b.rs: 42 \"src/a b.rs\" now (now)");
        assert_eq!(fill("cost $5 and $0, $", "x").0, "cost  and $0, $");
        assert_eq!(fill("plain", "x"), ("plain".to_owned(), false));
    }
}
