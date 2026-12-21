//! `/model`: the models every reachable provider lists, a filter over them, and the switch.

use std::time::Duration;

use wick_wire::ModelEntry;

use super::Interface;
use super::completion::Choice;
use super::host;
use crate::config::Config;
use crate::paths::Paths;

const MODELS_PER_PROVIDER: usize = 25;
const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(3);

/// What the providers answered to `/model`: lines to show and the numbered choices, or the one
/// model to switch to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub lines: Vec<String>,
    pub choices: Vec<String>,
    pub switch: Option<String>,
    /// Every model for the list under the input, the current one first marked.
    pub listed: Option<Vec<Choice>>,
}

/// The models of one provider, as it listed them.
type Listing = (String, Vec<ModelEntry>);

/// `/model` opens the list under the input, `/model N` takes a number from a printed list,
/// `/model TEXT` switches to an exact name or to the only model whose name holds TEXT, and
/// lists them when there are more.
pub fn command(interface: &mut Interface, wanted: Option<&str>) {
    if wanted.is_none() {
        interface.editor.insert("/model ");
        open_list(interface);
        return;
    }
    if let Some(name) = chosen(interface, wanted) {
        switch(interface, &name);
        return;
    }
    if wanted.is_some_and(|wanted| wanted.starts_with('/')) {
        interface.say("a model name does not start with /; /model lists them");
        return;
    }
    let filter = wanted.map(str::to_owned);
    if interface.session.is_some() {
        interface.defer_echo("asking the providers for their models…");
    }
    ask_providers(interface, filter);
}

/// The model picked from the list under the input, or numbered in the last printed list.
fn chosen(interface: &mut Interface, wanted: Option<&str>) -> Option<String> {
    let listed = interface
        .completion
        .arguments
        .take()
        .filter(|arguments| arguments.command == "/model")
        .and_then(|arguments| {
            arguments
                .choices
                .into_iter()
                .find(|choice| Some(choice.name.as_str()) == wanted)
        })
        .map(|choice| choice.name);
    listed.or_else(|| {
        wanted
            .and_then(|wanted| wanted.parse::<usize>().ok())
            .and_then(|number| interface.model.choices.get(number.wrapping_sub(1)).cloned())
    })
}

/// The list under the input after `/model `: a waiting line until the providers answer.
pub fn open_list(interface: &mut Interface) {
    interface.open_choices(
        "/model",
        vec![Choice::note("asking the providers for their models…")],
    );
    ask_providers(interface, None);
}

/// Asks the providers for the list the phone shows as buttons.
pub fn ask_for_phone(interface: &Interface) {
    ask_providers(interface, None);
}

/// Asks every reachable provider for its models in the background; `filter` picks or prints,
/// without it the answer fills the list under the input.
fn ask_providers(interface: &Interface, filter: Option<String>) {
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let client = session.agent.client.clone();
    let endpoint = session.agent.target.endpoint.clone();
    let current = format!("{}/{}", endpoint.provider, session.agent.target.model);
    let sender = interface.sender.clone();
    std::thread::spawn(move || {
        let config = crate::config::load_or_default();
        let mut reachable = crate::providers::reachable(&config);
        if !endpoint.base_url.is_empty()
            && !reachable
                .iter()
                .any(|(name, ..)| *name == endpoint.provider)
        {
            reachable.push((endpoint.provider, endpoint.base_url, endpoint.api_key));
        }
        let listings = gather(&client, reachable, &config);
        let known = |provider: &str| crate::providers::is_known(provider, &config);
        let found = match filter {
            Some(filter) => pick(&listings, &current, &filter, known),
            None => Found {
                listed: Some(list_choices(&listings, &current)),
                ..Found::default()
            },
        };
        let _ = sender.send(host::Message::Models(found));
    });
}

/// Every provider's chat models, asked in parallel, with the context size from the config,
/// the list, or for a cloud model the usual size of its family.
fn gather(
    client: &wick_wire::Client,
    reachable: Vec<(String, String, Option<String>)>,
    config: &Config,
) -> Vec<Listing> {
    let askers: Vec<_> = reachable
        .into_iter()
        .map(|(provider, base_url, key)| {
            let client = client.clone();
            std::thread::spawn(move || {
                let models = client
                    .list_model_entries(&base_url, key.as_deref(), MODEL_LIST_TIMEOUT)
                    .unwrap_or_default();
                let local = crate::providers::is_local(&base_url);
                (provider, models, local)
            })
        })
        .collect();
    askers
        .into_iter()
        .filter_map(|asker| asker.join().ok())
        .map(|(provider, models, local)| {
            let chatting = models
                .into_iter()
                .filter(|model| model.chats)
                .map(|mut model| {
                    model.window = config
                        .model_context(&provider, &model.id)
                        .or(model.window)
                        .or_else(|| {
                            (!local)
                                .then(|| wick_wire::windows::known_window(&model.id))
                                .flatten()
                        });
                    model
                })
                .collect();
            (provider, chatting)
        })
        .collect()
}

/// The model `wanted` names: an exact `provider/model`, a model of the current provider, a
/// `provider/model` of a provider that did not answer, or the only one whose name holds the
/// text. A bare name no provider listed is not taken: the current model stays.
fn pick(listings: &[Listing], current: &str, wanted: &str, known: impl Fn(&str) -> bool) -> Found {
    let current_provider = current.split('/').next().unwrap_or_default();
    let full_names = || {
        listings.iter().flat_map(|(provider, models)| {
            models
                .iter()
                .map(move |model| format!("{provider}/{}", model.id))
        })
    };
    let listed = |provider: &str| {
        listings
            .iter()
            .any(|(name, models)| name == provider && !models.is_empty())
    };
    let on_current = format!("{current_provider}/{wanted}");
    let exact = full_names()
        .find(|name| name == wanted || *name == on_current)
        .or_else(|| {
            let provider = wanted.split('/').next().unwrap_or_default();
            let named = known(provider) || provider == current_provider;
            (wanted.contains('/') && named && !listed(provider)).then(|| wanted.to_owned())
        });
    if let Some(name) = exact {
        return Found {
            switch: Some(name),
            ..Found::default()
        };
    }
    let needle = wanted.to_lowercase();
    let matching: Vec<Listing> = listings
        .iter()
        .map(|(provider, models)| {
            let kept = models
                .iter()
                .filter(|model| {
                    format!("{provider}/{}", model.id)
                        .to_lowercase()
                        .contains(&needle)
                })
                .cloned()
                .collect();
            (provider.clone(), kept)
        })
        .collect();
    let found = layout(&matching, current, true);
    match found.choices.as_slice() {
        [only] => Found {
            switch: Some(only.clone()),
            ..Found::default()
        },
        [] => not_found(listings, current, wanted),
        _ => found,
    }
}

/// Why nothing matched `wanted`; the current model stays either way.
fn not_found(listings: &[Listing], current: &str, wanted: &str) -> Found {
    let line = if listings.iter().all(|(_, models)| models.is_empty()) {
        let provider = current.split('/').next().unwrap_or_default();
        format!(
            "no provider listed its models, so {wanted} was not found; still on {current} · /model {provider}/{wanted} switches anyway"
        )
    } else {
        format!("no model matches {wanted}; /model lists them")
    };
    Found {
        lines: vec![line],
        ..Found::default()
    }
}

/// The numbered list, by provider; unfiltered, each provider shows its first models only.
fn layout(listings: &[Listing], current: &str, filtered: bool) -> Found {
    let mut found = Found::default();
    for (provider, models) in listings.iter().filter(|(_, models)| !models.is_empty()) {
        found.lines.push(provider.clone());
        let shown = if filtered {
            models.len()
        } else {
            MODELS_PER_PROVIDER
        };
        for model in models.iter().take(shown) {
            let name = format!("{provider}/{}", model.id);
            let mark = if name == current { "✓" } else { " " };
            let window = model.window.map_or_else(String::new, |window| {
                format!("  · {} context", window_label(window))
            });
            found.choices.push(name);
            found.lines.push(format!(
                "{mark} {:>3}  {}{window}",
                found.choices.len(),
                model.id
            ));
        }
        if models.len() > shown {
            found.lines.push(format!(
                "       … {} more: /model TEXT shows the ones whose name holds TEXT",
                models.len() - shown
            ));
        }
    }
    found.lines.push(if found.choices.is_empty() {
        "no provider answered; /model provider/name switches anyway, wick login PROVIDER saves a key".into()
    } else {
        "/model N switches · /model TEXT filters · wick login PROVIDER adds a provider's key".into()
    });
    found
}

/// `131072` as `128K`, `1000000` as `1M`: binary sizes count in 1024s, round ones in 1000s.
pub fn window_label(tokens: u64) -> String {
    let base = if tokens.is_multiple_of(1024) {
        1024
    } else {
        1000
    };
    if tokens >= base * base {
        let millions = tokens as f64 / (base * base) as f64;
        let text = format!("{millions:.1}");
        return format!("{}M", text.trim_end_matches(".0"));
    }
    format!("{}K", (tokens + base / 2) / base)
}

/// Every chat model as a choice: `provider/model`, noted with current, loaded and context size.
fn list_choices(listings: &[Listing], current: &str) -> Vec<Choice> {
    let mut choices: Vec<Choice> = listings
        .iter()
        .flat_map(|(provider, models)| {
            models.iter().map(move |model| {
                let name = format!("{provider}/{}", model.id);
                let mut notes = Vec::new();
                if name == current {
                    notes.push("✓ current".to_owned());
                }
                if model.loaded == Some(true) {
                    notes.push("loaded".to_owned());
                }
                if let Some(window) = model.window {
                    notes.push(format!("{} context", window_label(window)));
                }
                Choice {
                    name,
                    hint: notes.join(" · "),
                }
            })
        })
        .collect();
    if choices.is_empty() {
        choices.push(Choice::note(
            "no provider answered; wick login PROVIDER adds a key",
        ));
    }
    choices
}

/// Shows what the providers answered, or switches to the one model it named.
pub fn answered(interface: &mut Interface, found: Found) {
    if let Some(listed) = found.listed {
        let names = listed
            .iter()
            .map(|choice| choice.name.clone())
            .filter(|name| !name.is_empty())
            .collect();
        if super::phone::models_listed(interface, names) {
            return;
        }
        let typed_nothing = interface.editor.text().trim_end() == "/model";
        if let Some(arguments) = interface.completion.arguments.as_mut()
            && arguments.command == "/model"
        {
            if typed_nothing {
                interface.completion.index = listed
                    .iter()
                    .position(|choice| choice.hint.starts_with("✓ current"))
                    .unwrap_or(0);
            }
            arguments.choices = listed;
        }
        return;
    }
    interface.answer_deferred(|interface| {
        if let Some(name) = found.switch {
            switch(interface, &name);
            return;
        }
        for line in &found.lines {
            interface.say(line);
        }
        interface.model.choices = found.choices;
    });
}

/// Switches to `provider/model`; a provider wick has no settings for keeps the current server.
pub fn switch(interface: &mut Interface, name: &str) {
    let Some(session) = interface.session.as_mut() else {
        interface.say("wait for the turn to end");
        return;
    };
    let config = crate::config::load_or_default();
    let provider = name.split('/').next().unwrap_or_default();
    session.agent.cache.expect("the model was switched");
    if crate::providers::is_known(provider, &config) {
        match crate::providers::resolve(Some(name), &config, &session.agent.client) {
            Ok(mut target) => {
                target.effort = session.agent.target.effort;
                session.agent.target = target;
            }
            Err(error) => {
                interface.say(&error);
                return;
            }
        }
    } else {
        let current = format!("{}/", session.agent.target.endpoint.provider);
        let model = name.strip_prefix(&current).unwrap_or(name);
        model.clone_into(&mut session.agent.target.model);
    }
    let target = &session.agent.target;
    remember(&config, &target.endpoint.provider, &target.model);
    interface.model.name.clone_from(&session.agent.target.model);
    interface.say(&format!("model is now {}", interface.model.name));
    detect_window(interface);
}

/// Saves the choice for the next start, when a provider name can bring it back.
fn remember(config: &Config, provider: &str, model: &str) {
    if crate::providers::is_known(provider, config) {
        crate::providers::remember(&Paths::detect(), &format!("{provider}/{model}"));
    }
}

/// Learns the model's context size, from the config, the server or the family, and whether it
/// takes images; the server is asked in the background.
pub fn detect_window(interface: &mut Interface) {
    let config = crate::config::load_or_default();
    interface.model.compact_at = config.limits.compact_at;
    interface.model.sees_images = None;
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let target = session.agent.target.clone();
    if target.endpoint.base_url.is_empty() {
        return;
    }
    interface.model.window = crate::providers::context_window(&config, &target, None);
    let client = session.agent.client.clone();
    let sender = interface.sender.clone();
    interface.meter.price = None;
    let (price_client, price_sender) = (client.clone(), sender.clone());
    let (price_target, price_config) = (target.clone(), config.clone());
    std::thread::spawn(move || {
        let price = crate::pricing::find_price(&price_client, &price_target, &price_config);
        let _ = price_sender.send(host::Message::Price(price));
    });
    std::thread::spawn(move || {
        let endpoint = &target.endpoint;
        let mut facts = client.model_facts(
            &endpoint.base_url,
            endpoint.api_key.as_deref(),
            &target.model,
        );
        facts.window = crate::providers::context_window(&config, &target, facts.window);
        let limit = crate::providers::request_limit(
            config.limits.parallel_requests,
            &endpoint.base_url,
            facts.slots,
        );
        client.gate().set_limit(limit);
        let _ = sender.send(host::Message::Model(facts));
    });
}

#[cfg(test)]
mod tests;
