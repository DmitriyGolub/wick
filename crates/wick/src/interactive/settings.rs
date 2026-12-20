//! `/status` and `/effort`: what the session runs with and how hard the model thinks.

use super::Interface;
use crate::render;
use wick_tools::SandboxMode;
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
        |session| session.agent.cache.status(interface.meter.usage),
    );
    let cache = cache.into_iter().enumerate().map(|(index, line)| {
        let label = if index == 0 { "cache" } else { "" };
        format!("{label:<9}{line}")
    });
    let lines = [
        format!("model    {}", interface.model.name),
        format!("provider {}", provider_line(interface)),
        format!("mode     {}", interface.modes.current),
        format!("effort   {}", effort_name(interface)),
        format!(
            "context  {}",
            context_line(interface.meter.context, interface.model.window)
        ),
        format!(
            "tokens   {} in · {} out · cache {:.0}%",
            render::thousands(interface.meter.usage.input + interface.meter.usage.cache_read),
            render::thousands(interface.meter.usage.output),
            interface.meter.usage.cache_hit_rate() * 100.0,
        ),
        format!("cost     {}", cost_line(interface)),
        format!("sandbox  {}", sandbox_line(interface)),
        format!("session  {session}"),
        format!("requests {}", requests_line(interface)),
    ];
    let lines = lines
        .into_iter()
        .chain(cache)
        .chain(crate::mcp::status_lines(&interface.services.mcp))
        .chain(crate::media::status_lines(&interface.services.media))
        .chain(
            interface
                .services
                .jobs
                .status_lines()
                .into_iter()
                .map(|job| format!("job      {job}")),
        )
        .chain([String::new()]);
    for line in lines {
        interface.say(&line);
    }
}

fn provider_line(interface: &Interface) -> String {
    interface.session.as_ref().map_or_else(
        || "busy".to_owned(),
        |session| {
            let endpoint = &session.agent.target.endpoint;
            format!("{} · {}", endpoint.provider, host(&endpoint.base_url))
        },
    )
}

/// `https://openrouter.ai/api/v1` as `openrouter.ai`.
fn host(base_url: &str) -> &str {
    let rest = base_url
        .split_once("://")
        .map_or(base_url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or(rest)
}

fn context_line(context: u64, window: Option<u64>) -> String {
    match window.filter(|window| *window > 0) {
        Some(window) => format!(
            "{} of {} · {}% used",
            render::thousands(context),
            super::models::window_label(window),
            context * 100 / window
        ),
        None => format!(
            "{} · window unknown; [models.\"provider/model\"] context sets it",
            render::thousands(context)
        ),
    }
}

fn sandbox_line(interface: &Interface) -> String {
    let Some(session) = interface.session.as_ref() else {
        return "busy".to_owned();
    };
    let sandbox = session.tools.sandbox;
    let mode = match sandbox.mode {
        SandboxMode::Off => return "off: commands run with your full rights".to_owned(),
        SandboxMode::ReadOnly => "read-only",
        SandboxMode::WorkspaceWrite => "workspace-write",
    };
    let network = if sandbox.network {
        "network on"
    } else {
        "no network"
    };
    let system = if cfg!(any(target_os = "macos", target_os = "linux")) {
        ""
    } else {
        " · not available on this system yet"
    };
    format!("{mode} · {network}{system}")
}

fn requests_line(interface: &Interface) -> String {
    match interface.services.requests.limit() {
        Some(1) => "one model request at a time, subagents included".to_owned(),
        Some(limit) => format!("up to {limit} model requests at once"),
        None => "no limit on model requests at once".to_owned(),
    }
}

fn cost_line(interface: &Interface) -> String {
    if let Some(label) = interface.meter.spend.label() {
        return label;
    }
    if interface.meter.spend.unpriced {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_the_host_and_the_share_of_the_window() {
        assert_eq!(host("https://openrouter.ai/api/v1"), "openrouter.ai");
        assert_eq!(host("http://127.0.0.1:1234/v1"), "127.0.0.1:1234");
        assert_eq!(
            context_line(32_768, Some(131_072)),
            "32.8k of 128K · 25% used"
        );
        assert!(context_line(10, None).contains("unknown"));
    }
}
