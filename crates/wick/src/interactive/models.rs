//! `/model`: the models every reachable provider lists, a filter over them, and the switch.

use std::time::Duration;

use wick_wire::ModelEntry;

use super::Interface;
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
}

/// The models of one provider, as it listed them.
type Listing = (String, Vec<ModelEntry>);

/// `/model` lists, `/model N` takes a number from the list, `/model TEXT` switches to an exact
/// name or to the only model whose name holds TEXT, and lists them when there are more.
pub fn command(interface: &mut Interface, wanted: Option<&str>) {
    let chosen = wanted
        .and_then(|wanted| wanted.parse::<usize>().ok())
        .and_then(|number| interface.model_choices.get(number.wrapping_sub(1)).cloned());
    if let Some(name) = chosen {
        switch(interface, &name);
        return;
    }
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let client = session.agent.client.clone();
    let endpoint = session.agent.target.endpoint.clone();
    let current = format!("{}/{}", endpoint.provider, session.agent.target.model);
    let sender = interface.sender.clone();
    let filter = wanted.map(str::to_owned);
    interface.say("asking the providers for their models…");
    std::thread::spawn(move || {
        let config = crate::config::load(&Paths::detect().config_file()).unwrap_or_default();
        let mut reachable = crate::providers::reachable(&config);
        if !reachable
            .iter()
            .any(|(name, ..)| *name == endpoint.provider)
        {
            reachable.push((endpoint.provider, endpoint.base_url, endpoint.api_key));
        }
        let listings = gather(&client, reachable);
        let known = |provider: &str| crate::providers::is_known(provider, &config);
        let found = match filter {
            Some(filter) => pick(&listings, &current, &filter, known),
            None => layout(&listings, &current, false),
        };
        let _ = sender.send(host::Message::Models(found));
    });
}

/// Every provider's chat models, asked in parallel.
fn gather(
    client: &wick_wire::Client,
    reachable: Vec<(String, String, Option<String>)>,
) -> Vec<Listing> {
    let askers: Vec<_> = reachable
        .into_iter()
        .map(|(provider, base_url, key)| {
            let client = client.clone();
            std::thread::spawn(move || {
                let models = client
                    .list_model_entries(&base_url, key.as_deref(), MODEL_LIST_TIMEOUT)
                    .unwrap_or_default();
                (provider, models)
            })
        })
        .collect();
    askers
        .into_iter()
        .filter_map(|asker| asker.join().ok())
        .map(|(provider, models)| {
            let chatting = models.into_iter().filter(|model| model.chats).collect();
            (provider, chatting)
        })
        .collect()
}

/// The model `wanted` names: an exact `provider/model`, a model of the current provider, a
/// model of a provider that did not answer, or the only one whose name holds the text.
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
            let unlisted_provider = wanted.contains('/') && known(provider) && !listed(provider);
            let silent_server = !known(provider) && !listed(current_provider);
            if unlisted_provider {
                Some(wanted.to_owned())
            } else {
                silent_server.then_some(on_current)
            }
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
        [] => Found {
            lines: vec![format!("no model matches {wanted}; /model lists them")],
            ..Found::default()
        },
        _ => found,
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
            let mark = if name == current { "•" } else { " " };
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

/// Shows what the providers answered, or switches to the one model it named.
pub fn answered(interface: &mut Interface, found: Found) {
    if let Some(name) = found.switch {
        switch(interface, &name);
        return;
    }
    for line in &found.lines {
        interface.say(line);
    }
    interface.model_choices = found.choices;
}

/// Switches to `provider/model`; a provider wick has no settings for keeps the current server.
fn switch(interface: &mut Interface, name: &str) {
    let Some(session) = interface.session.as_mut() else {
        interface.say("wait for the turn to end");
        return;
    };
    let config = crate::config::load(&Paths::detect().config_file()).unwrap_or_default();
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
    interface.model.clone_from(&session.agent.target.model);
    interface.say(&format!("model is now {}", interface.model));
    detect_window(interface);
}

/// Saves the choice for the next start, when a provider name can bring it back.
fn remember(config: &Config, provider: &str, model: &str) {
    if crate::providers::is_known(provider, config) {
        crate::providers::remember(&Paths::detect(), &format!("{provider}/{model}"));
    }
}

/// Learns the model's context size, from the config, the local server or the provider's list,
/// and whether it takes images; the server is asked in the background.
pub fn detect_window(interface: &mut Interface) {
    let config = crate::config::load(&Paths::detect().config_file()).unwrap_or_default();
    interface.compact_at = config.limits.compact_at;
    interface.window = config.limits.context_window;
    interface.sees_images = None;
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let client = session.agent.client.clone();
    let endpoint = session.agent.target.endpoint.clone();
    let model = session.agent.target.model.clone();
    let sender = interface.sender.clone();
    interface.price = None;
    let target = session.agent.target.clone();
    let pricer = (client.clone(), sender.clone());
    let cap = config.limits.parallel_requests;
    std::thread::spawn(move || {
        let mut facts = client.model_facts(&endpoint.base_url, &model);
        let limit = crate::providers::request_limit(cap, &endpoint.base_url, facts.slots);
        client.gate().set_limit(limit);
        if facts.window.is_none() {
            facts.window = client
                .list_model_entries(
                    &endpoint.base_url,
                    endpoint.api_key.as_deref(),
                    MODEL_LIST_TIMEOUT,
                )
                .and_then(|models| models.into_iter().find(|entry| entry.id == model))
                .and_then(|entry| entry.window);
        }
        let _ = sender.send(host::Message::Model(facts));
    });
    std::thread::spawn(move || {
        let (client, sender) = pricer;
        let price = crate::pricing::find_price(&client, &target, &config);
        let _ = sender.send(host::Message::Price(price));
    });
}

#[cfg(test)]
mod tests;
