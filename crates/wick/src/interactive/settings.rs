//! `/status` and `/effort`: what the session runs with and how hard the model thinks.

use super::Interface;
use crate::render;
use wick_wire::Effort;

pub fn status(interface: &mut Interface) {
    let session = interface
        .session
        .as_ref()
        .and_then(|session| session.agent.session.as_ref())
        .map_or_else(
            || "busy".to_owned(),
            |log| {
                let path = log.path.display();
                if log.is_saved() {
                    path.to_string()
                } else {
                    format!("{path} (written with the first message)")
                }
            },
        );
    let cache = interface.session.as_ref().map_or_else(
        || vec!["busy".to_owned()],
        |session| session.agent.cache.status(interface.usage),
    );
    let cache = cache.into_iter().enumerate().map(|(index, line)| {
        let label = if index == 0 { "cache" } else { "" };
        format!("{label:<9}{line}")
    });
    let lines = [
        format!("model    {}", interface.model),
        format!("mode     {}", interface.mode),
        format!("effort   {}", effort_name(interface)),
        format!(
            "tokens   {} in · {} out · cache {:.0}% · context {}",
            render::thousands(interface.usage.input + interface.usage.cache_read),
            render::thousands(interface.usage.output),
            interface.usage.cache_hit_rate() * 100.0,
            render::thousands(interface.context)
        ),
        format!("cost     {}", cost_line(interface)),
        format!("session  {session}"),
        format!("requests {}", requests_line(interface)),
    ];
    let lines = lines
        .into_iter()
        .chain(cache)
        .chain(crate::mcp::status_lines(&interface.mcp))
        .chain(crate::media::status_lines(&interface.media))
        .chain([String::new()]);
    for line in lines {
        interface.say(&line);
    }
}

fn requests_line(interface: &Interface) -> String {
    match interface.requests.limit() {
        Some(1) => "one model request at a time, subagents included".to_owned(),
        Some(limit) => format!("up to {limit} model requests at once"),
        None => "no limit on model requests at once".to_owned(),
    }
}

fn cost_line(interface: &Interface) -> String {
    if let Some(label) = interface.spend.label() {
        return label;
    }
    if interface.spend.unpriced {
        format!(
            "unknown: no price for this model; [prices] in {} sets one",
            crate::paths::shown_config_file()
        )
    } else {
        "nothing yet".into()
    }
}

/// `/effort` shows the effort, `/effort low|medium|high|off` sets it, `/effort default` leaves
/// it to the provider. Only a top-level field of the request changes, never the cached prefix.
pub fn effort(interface: &mut Interface, wanted: Option<&str>) {
    let Some(wanted) = wanted else {
        let current = effort_name(interface);
        interface.say(&format!(
            "effort is {current} · /effort low, medium, high, off or default"
        ));
        return;
    };
    let effort = Effort::parse(wanted);
    if effort.is_none() && wanted != "default" {
        interface.say(&format!(
            "unknown effort {wanted}; use low, medium, high, off or default"
        ));
        return;
    }
    if let Some(session) = interface.session.as_mut() {
        session.agent.target.effort = effort;
    }
    let now = effort_name(interface);
    interface.say(&format!("effort is now {now}"));
}

fn effort_name(interface: &Interface) -> String {
    interface
        .session
        .as_ref()
        .and_then(|session| session.agent.target.effort)
        .map_or_else(
            || "the provider's default".into(),
            |effort| effort.name().into(),
        )
}
