//! A first start without a model, `/login` and `/logout`: pick a provider from the list, type
//! its key into a masked input, then pick a model; or wait for a local server to start.

use std::time::{Duration, Instant};

use super::Interface;
use super::completion::Choice;
use super::state::Arguments;
use crate::style::Color;

/// The providers `/login` offers, in the order a newcomer most likely wants them.
const PROVIDERS: &[(&str, &str)] = &[
    ("openrouter", "OpenRouter: hundreds of models with one key"),
    ("openai", "OpenAI"),
    ("gemini", "Google Gemini"),
    ("deepseek", "DeepSeek"),
    ("groq", "Groq"),
    (
        SERVER,
        "another OpenAI-compatible server: its address, then its key",
    ),
    (
        LOCAL,
        "I'll start a local server: Ollama, LM Studio or llama-server",
    ),
];
const SERVER: &str = "server";
const LOCAL: &str = "local";
const MASK: char = '•';
const LOCAL_POLL: Duration = Duration::from_secs(2);
const LOCAL_WAIT: Duration = Duration::from_secs(600);

/// What the input is for while `/login` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Login {
    /// The key of this provider, masked.
    Key(String),
    /// The address of an OpenAI-compatible server.
    ServerAddress,
    /// The key of that server, masked; empty for none.
    ServerKey,
}

/// At the start: with no model, the list of providers opens, or the models when a key exists.
pub fn first_run(interface: &mut Interface) {
    if !interface.model.name.is_empty() {
        return;
    }
    let config = crate::config::load_or_default();
    let with_keys = crate::providers::reachable(&config)
        .into_iter()
        .filter(|(_, _, key)| key.is_some())
        .count();
    if with_keys == 0 {
        interface.say("no model yet: pick where models come from, Enter takes it");
        interface.editor.insert("/login ");
        open_list(interface);
    } else {
        interface.say("no model chosen yet: pick one, Enter takes it");
        interface.editor.insert("/model ");
        super::models::open_list(interface);
    }
}

/// `/login` opens the list, `/login NAME` asks for that provider's key.
pub fn command(interface: &mut Interface, wanted: Option<&str>) {
    interface.hints.waiting_local = None;
    match wanted {
        None => {
            interface.editor.insert("/login ");
            open_list(interface);
        }
        Some(LOCAL) => wait_for_local_server(interface),
        Some(SERVER) => {
            interface.say("the server's address, such as http://192.168.1.5:8000/v1 · Esc stops");
            interface.hints.login = Some(Login::ServerAddress);
        }
        Some(provider) => {
            interface.say(&format!(
                "paste the API key for {provider}; it is not shown · Esc stops"
            ));
            interface.hints.login = Some(Login::Key(provider.to_owned()));
        }
    }
}

pub fn open_list(interface: &mut Interface) {
    let saved = crate::auth::saved_names();
    let choices = PROVIDERS
        .iter()
        .map(|(name, hint)| Choice {
            name: (*name).to_owned(),
            hint: if saved.iter().any(|saved| saved == name) {
                format!("{hint} · key saved")
            } else {
                (*hint).to_owned()
            },
        })
        .collect();
    interface.completion.index = 0;
    interface.completion.arguments = Some(Arguments {
        command: "/login",
        choices,
        searched: Vec::new(),
    });
}

/// `/logout NAME` forgets a saved key; `/logout` lists them.
pub fn logout(interface: &mut Interface, wanted: Option<&str>) {
    let Some(name) = wanted else {
        interface.editor.insert("/logout ");
        open_logout_list(interface);
        return;
    };
    match crate::auth::forget_key(name) {
        Ok(true) => interface.say(&format!("forgot the key for {name}")),
        Ok(false) => interface.say(&format!("no saved key for {name}")),
        Err(error) => interface.say(&format!("cannot save: {error}")),
    }
}

pub fn open_logout_list(interface: &mut Interface) {
    let mut choices: Vec<Choice> = crate::auth::saved_names()
        .into_iter()
        .map(|name| Choice {
            name,
            hint: "forget this key".into(),
        })
        .collect();
    if choices.is_empty() {
        choices.push(Choice {
            name: String::new(),
            hint: "no saved keys".into(),
        });
    }
    interface.completion.index = 0;
    interface.completion.arguments = Some(Arguments {
        command: "/logout",
        choices,
        searched: Vec::new(),
    });
}

/// Esc or Ctrl+C while `/login` asks: stops asking.
pub fn cancel(interface: &mut Interface) {
    if interface.hints.login.take().is_some() {
        interface.editor.clear();
        interface.say("nothing saved");
    }
}

/// The input as `/login` shows it: the label, and the key as dots. The row, its cursor row and
/// column.
pub fn masked(interface: &Interface) -> Option<(Vec<String>, usize, usize)> {
    let login = interface.hints.login.as_ref()?;
    let text = interface.editor.text();
    let (label, shown) = match login {
        Login::Key(provider) => (format!("key for {provider}: "), mask(&text)),
        Login::ServerKey => ("key, Enter for none: ".to_owned(), mask(&text)),
        Login::ServerAddress => ("address: ".to_owned(), text.clone()),
    };
    let column = label.chars().count() + shown.chars().count();
    let row = format!("{}{shown}", interface.painter.paint(Color::Dim, &label));
    Some((vec![row], 0, column))
}

fn mask(text: &str) -> String {
    std::iter::repeat_n(MASK, text.chars().count()).collect()
}

/// Enter while `/login` asks: the typed text is the answer and never goes to the history.
pub fn entered(interface: &mut Interface, text: &str) {
    let text = text.trim();
    match interface.hints.login.take() {
        Some(Login::Key(provider)) if !text.is_empty() => save_key(interface, &provider, text),
        Some(Login::ServerAddress) => match add_server(text) {
            Ok(note) => {
                interface.say(&note);
                interface.say("the server's API key; Enter alone if it needs none");
                interface.hints.login = Some(Login::ServerKey);
            }
            Err(error) => {
                interface.say(&error);
                interface.hints.login = Some(Login::ServerAddress);
            }
        },
        Some(Login::ServerKey) if !text.is_empty() => save_key(interface, SERVER, text),
        Some(Login::ServerKey) => pick_model(interface),
        Some(Login::Key(_)) => interface.say("no key given; nothing saved"),
        None => {}
    }
}

fn save_key(interface: &mut Interface, provider: &str, key: &str) {
    match crate::auth::save(provider, key) {
        Ok(()) => {
            interface.say(&format!("key for {provider} saved; now pick a model"));
            pick_model(interface);
        }
        Err(error) => interface.say(&format!("cannot save the key: {error}")),
    }
}

fn pick_model(interface: &mut Interface) {
    interface.editor.clear();
    interface.editor.insert("/model ");
    super::models::open_list(interface);
}

/// Adds `[providers.server]` with `address` to the user config.
fn add_server(address: &str) -> Result<String, String> {
    if !(address.starts_with("http://") || address.starts_with("https://")) {
        return Err("the address starts with http:// or https://".into());
    }
    let paths = crate::paths::Paths::detect();
    let config = crate::config::load_or_default();
    if config.providers.contains_key(SERVER) {
        return Ok(format!(
            "[providers.{SERVER}] is already in {}; change its base_url there",
            crate::paths::shown_config_file()
        ));
    }
    let file = paths.config_file();
    let existing = std::fs::read_to_string(&file).unwrap_or_default();
    let table = server_table(&existing, address);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    std::fs::write(&file, table)
        .map_err(|error| format!("cannot write {}: {error}", file.display()))?;
    Ok(format!(
        "added [providers.{SERVER}] to {}",
        crate::paths::shown_config_file()
    ))
}

fn server_table(existing: &str, address: &str) -> String {
    let quoted = serde_json::Value::from(address.trim_end_matches('/')).to_string();
    let separator = if existing.is_empty() || existing.ends_with("\n\n") {
        ""
    } else if existing.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{existing}{separator}[providers.{SERVER}]\nbase_url = {quoted}\n")
}

/// Looks for a local server every two seconds, for ten minutes, until one answers.
fn wait_for_local_server(interface: &mut Interface) {
    interface.hints.waiting_local = Some(Instant::now());
    interface.say(
        "waiting for a local server on ports 11434, 1234, 9931, 8080 and 8000 · \
         /login picks another way",
    );
    let sender = interface.sender.clone();
    std::thread::spawn(move || {
        let client = wick_wire::Client::new();
        let started = Instant::now();
        while started.elapsed() < LOCAL_WAIT {
            let config = crate::config::load_or_default();
            if let Ok(target) = crate::providers::resolve(None, &config, &client) {
                let _ = sender.send(super::host::Message::LocalServer(Box::new(target)));
                return;
            }
            std::thread::sleep(LOCAL_POLL);
        }
    });
}

/// A local server answered: the session uses it when the user still waits for one.
pub fn local_server_found(interface: &mut Interface, target: wick_agent::ModelTarget) {
    if interface.hints.waiting_local.take().is_none() {
        return;
    }
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let port = crate::providers::port(&target.endpoint.base_url).to_owned();
    let effort = session.agent.target.effort;
    session.agent.target = target;
    session.agent.target.effort = effort;
    let target = &session.agent.target;
    interface.model.name.clone_from(&target.model);
    if interface.model.name.is_empty() {
        interface.say(&format!(
            "a server answered on :{port} but lists no model; load one, then /model"
        ));
        return;
    }
    let name = format!("{}/{}", target.endpoint.provider, target.model);
    if target.endpoint.provider != "local" {
        crate::providers::remember(&crate::paths::Paths::detect(), &name);
    }
    interface.say(&format!("found a server on :{port} · model is now {name}"));
    super::models::detect_window(interface);
}

/// The line a message gets when no model is chosen yet.
pub fn no_model(interface: &mut Interface) {
    interface.say("no model yet: /login adds a provider, /model picks a model");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_table_goes_after_the_config_on_its_own_lines() {
        assert_eq!(
            server_table("", "http://box:8000/v1/"),
            "[providers.server]\nbase_url = \"http://box:8000/v1\"\n"
        );
        assert_eq!(
            server_table("model = \"x/y\"", "http://box/v1"),
            "model = \"x/y\"\n\n[providers.server]\nbase_url = \"http://box/v1\"\n"
        );
        let config: crate::config::Config =
            toml::from_str(&server_table("[limits]\n", "http://box/v1")).unwrap();
        assert_eq!(
            config.providers[SERVER].base_url.as_deref(),
            Some("http://box/v1")
        );
    }

    #[test]
    fn the_key_shows_as_dots() {
        assert_eq!(mask("sk-12"), "•••••");
        assert_eq!(mask(""), "");
    }
}
