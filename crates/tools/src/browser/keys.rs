//! Key names the model writes, such as `Enter` or `Control+a`, as `DevTools` key events.

use serde_json::{Value, json};

/// `key`, `code`, the Windows key code and the text a key types.
struct Key {
    name: &'static str,
    code: &'static str,
    windows_code: u32,
    text: &'static str,
}

const NAMED: [Key; 15] = [
    named("Enter", "Enter", 13, "\r"),
    named("Tab", "Tab", 9, ""),
    named("Escape", "Escape", 27, ""),
    named("Backspace", "Backspace", 8, ""),
    named("Delete", "Delete", 46, ""),
    named("ArrowDown", "ArrowDown", 40, ""),
    named("ArrowUp", "ArrowUp", 38, ""),
    named("ArrowLeft", "ArrowLeft", 37, ""),
    named("ArrowRight", "ArrowRight", 39, ""),
    named("PageDown", "PageDown", 34, ""),
    named("PageUp", "PageUp", 33, ""),
    named("Home", "Home", 36, ""),
    named("End", "End", 35, ""),
    named(" ", "Space", 32, " "),
    named("F5", "F5", 116, ""),
];

const fn named(
    name: &'static str,
    code: &'static str,
    windows_code: u32,
    text: &'static str,
) -> Key {
    Key {
        name,
        code,
        windows_code,
        text,
    }
}

const MODIFIERS: [(&str, u32); 7] = [
    ("alt", 1),
    ("control", 2),
    ("ctrl", 2),
    ("meta", 4),
    ("cmd", 4),
    ("command", 4),
    ("shift", 8),
];

/// The `keyDown` and `keyUp` events for `name`, or why the name is unknown.
pub fn events(name: &str) -> Result<Vec<Value>, String> {
    let mut modifiers = 0;
    let parts: Vec<&str> = name.split('+').collect();
    let (last, held) = parts.split_last().ok_or("no key given")?;
    for part in held {
        let lower = part.trim().to_ascii_lowercase();
        let bit = MODIFIERS
            .iter()
            .find(|(modifier, _)| *modifier == lower)
            .map(|(_, bit)| *bit)
            .ok_or_else(|| format!("unknown modifier {part}; use Control, Shift, Alt or Meta"))?;
        modifiers |= bit;
    }
    let wanted = match last.trim() {
        "" if name.ends_with('+') => "+",
        other => other,
    };
    let (key, code, key_code, text) = lookup(wanted)?;
    let typed = if modifiers & !8 == 0 {
        text
    } else {
        String::new()
    };
    let mut down = json!({"type": "keyDown", "key": key, "code": code,
        "windowsVirtualKeyCode": key_code, "modifiers": modifiers});
    if !typed.is_empty() {
        down["text"] = json!(typed);
    }
    let up = json!({"type": "keyUp", "key": key, "code": code,
        "windowsVirtualKeyCode": key_code, "modifiers": modifiers});
    Ok(vec![down, up])
}

fn lookup(wanted: &str) -> Result<(String, String, u32, String), String> {
    let lower = wanted.to_ascii_lowercase();
    let alias = match lower.as_str() {
        "return" => "enter",
        "esc" => "escape",
        "space" | "spacebar" => " ",
        "down" => "arrowdown",
        "up" => "arrowup",
        "left" => "arrowleft",
        "right" => "arrowright",
        "del" => "delete",
        other => other,
    };
    if let Some(key) = NAMED
        .iter()
        .find(|key| key.name.to_ascii_lowercase() == alias)
    {
        return Ok((
            key.name.into(),
            key.code.into(),
            key.windows_code,
            key.text.into(),
        ));
    }
    let mut characters = wanted.chars();
    match (characters.next(), characters.next()) {
        (Some(character), None) => {
            let upper = character.to_ascii_uppercase();
            let code = if upper.is_ascii_alphabetic() {
                format!("Key{upper}")
            } else if character.is_ascii_digit() {
                format!("Digit{character}")
            } else {
                String::new()
            };
            Ok((
                character.to_string(),
                code,
                u32::from(upper),
                character.to_string(),
            ))
        }
        _ => Err(format!(
            "unknown key {wanted}; use Enter, Tab, Escape, Backspace, arrows, PageDown or a \
             single character"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_types_a_return() {
        let events = events("Enter").unwrap();
        assert_eq!(events[0]["text"], "\r");
        assert_eq!(events[1]["type"], "keyUp");
    }

    #[test]
    fn modifiers_combine_and_type_nothing() {
        let events = events("Control+a").unwrap();
        assert_eq!(events[0]["modifiers"], 2);
        assert!(events[0].get("text").is_none());
        assert_eq!(events[0]["code"], "KeyA");
    }

    #[test]
    fn unknown_keys_say_what_works() {
        assert!(events("Hyper+x").unwrap_err().contains("modifier"));
        assert!(events("Launch").unwrap_err().contains("unknown key"));
    }
}
