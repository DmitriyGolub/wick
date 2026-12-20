//! `/skills` and `/name`: the skills found at the start of the session.

use std::fmt::Write;

use wick_tools::{Scope, Skill, SkillKind};

use super::Interface;

/// Lists every skill with where it lives, then what went wrong while looking for them.
pub fn list(interface: &mut Interface) {
    let skills = std::sync::Arc::clone(&interface.skills);
    if skills.list.is_empty() {
        interface.say(
            "no skills; put folders with a SKILL.md in .agents/skills here or in ~/.agents/skills, \
             or commands in .claude/commands",
        );
    }
    for skill in &skills.list {
        let hint = skill.argument_hint.as_deref().unwrap_or_default();
        let usage = format!("/{} {hint}", skill.name);
        interface.say(&format!(
            "{}  {}",
            usage.trim_end(),
            short(&skill.description)
        ));
        interface.say(&format!("    {}", details(skill)));
    }
    for warning in &skills.warnings {
        interface.say(&format!("warning: {warning}"));
    }
    interface.finished.push(String::new());
}

/// Starts the skill a line `/name arguments` names; false when no such skill can be started.
pub fn start(interface: &mut Interface, line: &str) -> bool {
    match interface.skills.user_note(line) {
        None => false,
        Some(Ok(note)) => {
            let started = interface
                .skills
                .started_by(line)
                .map(|skill| skill.name.clone());
            if let (Some(name), Some(session)) = (started, interface.session.as_mut()) {
                session.agent.permissions.activate_skill(&name);
            }
            interface.send(line, Some(note));
            true
        }
        Some(Err(problem)) => {
            interface.say(&problem);
            true
        }
    }
}

fn details(skill: &Skill) -> String {
    let scope = match skill.scope {
        Scope::Project => "project",
        Scope::User => "user",
    };
    let mut text = match skill.kind {
        SkillKind::Skill => format!("{scope} · {}", skill.folder().display()),
        SkillKind::Command => format!("{scope} command · {}", skill.location.display()),
    };
    if !skill.model_invocable {
        text.push_str(" · only by /name");
    }
    if !skill.user_invocable {
        text.push_str(" · only the model");
    }
    if !skill.allowed_tools.is_empty() {
        let _ = write!(text, " · allows {}", skill.allowed_tools.join(", "));
    }
    text
}

fn short(description: &str) -> String {
    let line = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= 80 {
        return line;
    }
    let cut: String = line.chars().take(79).collect();
    format!("{}…", cut.trim_end())
}
