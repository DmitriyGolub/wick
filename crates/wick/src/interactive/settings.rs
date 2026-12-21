//! `/config` and `/theme`: the user settings that change how wick feels day to day, saved in the
//! user config; and the window title and notification text that follow them.

use std::path::Path;

use super::Interface;
use super::completion::Choice;
use super::terminal::{self, NOTIFY_NAMES};
use crate::config::{Config, ModelSetting, ModelTable, edit};
use crate::style::{Color, Painter, THEME_NAMES, Theme};

/// Characters of the answer a turn-done notification carries.
const NOTE_LENGTH: usize = 80;
const VALUE_WIDTH: usize = 17;

/// A setting `/config` lists: its name, the values Enter cycles through, and what it changes.
struct Setting {
    name: &'static str,
    values: &'static [&'static str],
    what: &'static str,
}

const SETTINGS: [Setting; 6] = [
    Setting {
        name: "theme",
        values: &THEME_NAMES,
        what: "colors for dark or light terminals, the terminal's own, colorblind",
    },
    Setting {
        name: "notify",
        values: &NOTIFY_NAMES,
        what: "how a long turn or a question calls you back",
    },
    Setting {
        name: "mode",
        values: &["ask", "auto-edit", "plan", "yolo"],
        what: "the mode wick starts in",
    },
    Setting {
        name: "effort",
        values: &["default", "low", "medium", "high", "off"],
        what: "how hard the model thinks, from the next start",
    },
    Setting {
        name: "compact",
        values: &["default", "70%", "80%", "85%", "90%"],
        what: "how full the context gets before wick frees room",
    },
    Setting {
        name: "footer",
        values: &[],
        what: "the footer's items: Enter opens /statusline",
    },
];

/// What the window title says wick is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Working,
    Approval,
}

/// The theme and the notifications from the user config.
pub fn apply(config: &Config) {
    crate::style::use_theme(config.interface.theme.as_deref());
    terminal::use_notify(config.interface.notify.as_deref());
}

/// `wick · project · working`, with `!` in front while a question waits.
pub fn title(root: &Path, activity: Activity) -> String {
    let project = root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    match activity {
        Activity::Idle => format!("wick · {project}"),
        Activity::Working => format!("wick · {project} · working"),
        Activity::Approval => format!("! wick · {project} · approval"),
    }
}

/// The notification after a long turn: the start of the answer.
pub fn done_note(interface: &Interface) -> String {
    let answer = interface
        .session
        .as_ref()
        .and_then(|session| super::share::last_answer(&session.agent.history))
        .unwrap_or_default();
    note_text(&answer)
}

fn note_text(answer: &str) -> String {
    let words = answer.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        return "wick: the turn is done".to_owned();
    }
    format!("wick: {}", crate::text::cut(&words, NOTE_LENGTH))
}

/// `/config`, `/config NAME` to take the next value, `/config NAME VALUE`.
pub fn config(interface: &mut Interface, arguments: Option<&str>) {
    let mut words = arguments.unwrap_or_default().split_whitespace();
    let Some(name) = words.next() else {
        describe(interface);
        return;
    };
    let Some(setting) = SETTINGS.iter().find(|setting| setting.name == name) else {
        let names: Vec<&str> = SETTINGS.iter().map(|setting| setting.name).collect();
        interface.say(&format!("unknown setting {name}; use {}", names.join(", ")));
        return;
    };
    if setting.name == "footer" {
        reopen(interface, "/statusline ", super::statusline::open_list, 0);
        return;
    }
    let current = current(&crate::config::load_or_default(), setting.name);
    let value = words
        .next()
        .map_or_else(|| next(setting.values, &current), str::to_owned);
    if !setting.values.contains(&value.as_str()) {
        interface.say(&format!("{name} takes {}", setting.values.join(", ")));
        return;
    }
    match store(interface, setting.name, &value) {
        Ok(note) => interface.say(&format!("{name} = {value} · saved{note}")),
        Err(error) => interface.say(&error),
    }
    if arguments.is_some_and(|text| text.split_whitespace().count() == 1) {
        let index = SETTINGS
            .iter()
            .position(|known| known.name == name)
            .unwrap_or(0);
        reopen(interface, "/config ", open_list, index);
    }
}

/// `/theme` shows each theme in its colors, `/theme NAME` takes one.
pub fn theme(interface: &mut Interface, wanted: Option<&str>) {
    if let Some(wanted) = wanted {
        config(interface, Some(&format!("theme {wanted}")));
        return;
    }
    let current = crate::config::load_or_default().interface.theme;
    let shown = current.as_deref().unwrap_or("auto");
    interface.say(&format!(
        "theme: {shown} · /theme NAME takes another, saved in the config"
    ));
    for name in THEME_NAMES {
        let line = format!("  {name:<VALUE_WIDTH$}{}", sample(interface.painter, name));
        interface.finished.push(line);
    }
}

fn describe(interface: &mut Interface) {
    let config = crate::config::load_or_default();
    for setting in &SETTINGS {
        let value = current(&config, setting.name);
        interface.say(&format!(
            "{:<8}{value:<VALUE_WIDTH$}{}",
            setting.name, setting.what
        ));
    }
    interface.say("/config NAME takes the next value, /config NAME VALUE a chosen one");
}

/// The list after `/config `: each setting with its value.
pub fn open_list(interface: &mut Interface) {
    let config = crate::config::load_or_default();
    let choices = SETTINGS
        .iter()
        .map(|setting| Choice {
            name: setting.name.to_owned(),
            hint: format!(
                "{:<VALUE_WIDTH$}{}",
                current(&config, setting.name),
                setting.what
            ),
        })
        .collect();
    open(interface, "/config", choices);
}

/// The list after `/theme `: each theme with a sample of its colors.
pub fn open_theme_list(interface: &mut Interface) {
    let painter = interface.painter;
    let choices = THEME_NAMES
        .iter()
        .map(|name| Choice {
            name: (*name).to_owned(),
            hint: sample(painter, name),
        })
        .collect();
    open(interface, "/theme", choices);
}

fn open(interface: &mut Interface, command: &'static str, choices: Vec<Choice>) {
    interface.completion.index = 0;
    interface.completion.arguments = Some(super::state::Arguments {
        command,
        choices,
        searched: Vec::new(),
    });
}

/// Puts `typed` back in the input with its list open on `index`, so the next Enter goes on.
fn reopen(interface: &mut Interface, typed: &str, opener: fn(&mut Interface), index: usize) {
    interface.editor.clear();
    interface.editor.insert(typed);
    interface.completion.closed_at = None;
    opener(interface);
    interface.completion.reopened_at = Some(index);
}

/// The answer mark, a note, a warning and a diff, in the colors of theme `name`.
fn sample(painter: Painter, name: &str) -> String {
    let theme = Theme::parse(name);
    let painter = painter.with_theme(theme.unwrap_or_else(|| crate::style::resolve_theme(None)));
    let added = painter.on(Color::Added, &painter.paint(Color::Added, "+ added"));
    let removed = painter.on(Color::Removed, &painter.paint(Color::Removed, "- removed"));
    let mut text = format!(
        "{} {} {} {added} {removed}",
        painter.paint(Color::Leaf, "● answer"),
        painter.paint(Color::Dim, "note"),
        painter.paint(Color::Amber, "warning"),
    );
    if theme.is_none() {
        text.push_str(&painter.paint(Color::Dim, " · follows COLORFGBG"));
    }
    text
}

/// The value after `current`, the first after the last.
fn next(values: &[&str], current: &str) -> String {
    let index = values
        .iter()
        .position(|value| *value == current)
        .map_or(0, |index| (index + 1) % values.len());
    values.get(index).copied().unwrap_or_default().to_owned()
}

/// A setting's value as the config file has it.
fn current(config: &Config, name: &str) -> String {
    match name {
        "theme" => config
            .interface
            .theme
            .clone()
            .unwrap_or_else(|| "auto".into()),
        "notify" => config
            .interface
            .notify
            .clone()
            .unwrap_or_else(|| "auto".into()),
        "mode" => config.permissions.mode.clone(),
        "effort" => match &config.model {
            Some(ModelSetting::Table(ModelTable {
                effort: Some(effort),
                ..
            })) => effort.clone(),
            _ => "default".into(),
        },
        "compact" => config.limits.compact_at.map_or_else(
            || "default".into(),
            |share| format!("{:.0}%", share * 100.0),
        ),
        "footer" => config.statusline.items.as_ref().map_or_else(
            || "default".into(),
            |items| crate::text::cut(&items.join(" "), VALUE_WIDTH - 1),
        ),
        _ => String::new(),
    }
}

/// Saves the value and puts it to use where it can be now; the note says when it is not.
fn store(interface: &mut Interface, name: &str, value: &str) -> Result<&'static str, String> {
    let file = crate::paths::Paths::detect().config_file();
    let quoted = edit::quoted(value);
    match name {
        "theme" => {
            edit::write(&file, "interface", "theme", Some(&quoted))?;
            crate::style::use_theme(Some(value));
            interface.painter = Painter::for_stdout();
            Ok("")
        }
        "notify" => {
            edit::write(&file, "interface", "notify", Some(&quoted))?;
            terminal::use_notify(Some(value));
            Ok("")
        }
        "mode" => {
            edit::write(&file, "permissions", "mode", Some(&quoted))?;
            Ok(" for the next start; Shift+Tab switches now")
        }
        "effort" => {
            let config = crate::config::load_or_default();
            let bare = match &config.model {
                Some(ModelSetting::Name(name)) => Some(name.clone()),
                _ => None,
            };
            let effort = (value != "default").then_some(quoted);
            edit::write_effort(&file, bare.as_deref(), effort.as_deref())?;
            Ok(" for the next start; /effort changes it now")
        }
        _ => {
            let share = value
                .trim_end_matches('%')
                .parse::<f64>()
                .ok()
                .map(|percent| percent / 100.0);
            let literal = share.map(|share| format!("{share}"));
            edit::write(&file, "limits", "compact_at", literal.as_deref())?;
            interface.model.compact_at = share;
            Ok("")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_takes_the_next_value_and_wraps() {
        let values = ["auto", "dark", "light"];
        assert_eq!(next(&values, "auto"), "dark");
        assert_eq!(next(&values, "light"), "auto");
        assert_eq!(next(&values, "unknown"), "auto");
    }

    #[test]
    fn the_title_names_the_project_and_marks_a_question() {
        let root = Path::new("/work/proj");
        assert_eq!(title(root, Activity::Idle), "wick · proj");
        assert_eq!(title(root, Activity::Working), "wick · proj · working");
        assert_eq!(title(root, Activity::Approval), "! wick · proj · approval");
    }

    #[test]
    fn a_turn_done_note_carries_the_start_of_the_answer() {
        assert_eq!(note_text(""), "wick: the turn is done");
        assert_eq!(note_text("Done.\n\nAll  green"), "wick: Done. All green");
        assert!(note_text(&"word ".repeat(40)).chars().count() <= 6 + NOTE_LENGTH + 1);
    }

    #[test]
    fn the_values_come_from_the_config() {
        let config: Config = toml::from_str(
            "[model]\nname = \"a/b\"\neffort = \"high\"\n[limits]\ncompact_at = 0.85\n",
        )
        .expect("config");
        assert_eq!(current(&config, "effort"), "high");
        assert_eq!(current(&config, "compact"), "85%");
        assert_eq!(current(&config, "theme"), "auto");
        assert_eq!(current(&config, "mode"), "ask");
        assert!(SETTINGS.iter().all(|setting| {
            setting.values.is_empty()
                || setting
                    .values
                    .contains(&current(&Config::default(), setting.name).as_str())
        }));
    }
}
