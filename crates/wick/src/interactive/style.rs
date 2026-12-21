//! `/output-style [STYLE]`: lists the styles, or switches to one for this and later sessions.

use super::Interface;
use crate::output_style::{STYLES, apply, find, save, saved};
use crate::paths::Paths;

pub fn command(interface: &mut Interface, wanted: Option<&str>) {
    let paths = Paths::detect();
    let Some(wanted) = wanted else {
        let current = saved(&paths);
        for (name, hint, _) in STYLES {
            let mark = if *name == current { "›" } else { " " };
            interface.say(&format!("{mark} {name:<12} {hint}"));
        }
        interface.say("/output-style NAME switches; the choice is kept");
        return;
    };
    let Some((name, hint, _)) = find(wanted) else {
        let names: Vec<&str> = STYLES.iter().map(|(name, _, _)| *name).collect();
        interface.say(&format!("no style {wanted}; use {}", names.join(", ")));
        return;
    };
    if let Some(session) = interface.session.as_mut() {
        apply(&mut session.agent.system, name);
    }
    match save(&paths, name) {
        Ok(()) => interface.say(&format!("output style {name}: {hint}")),
        Err(problem) => interface.say(&problem),
    }
}

/// The styles for the list under `/output-style `.
pub fn choices() -> Vec<(&'static str, &'static str)> {
    STYLES
        .iter()
        .map(|(name, hint, _)| (*name, *hint))
        .collect()
}
