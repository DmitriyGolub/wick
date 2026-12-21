//! What a `browser` call will do, learned from the page before it runs: the site it acts on,
//! the element by its name, and whether it goes to a new site, sends a form, downloads or
//! uploads. The permission check asks on those, and the question shows the site and the fields.

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use super::actions::with_scheme;
use super::{Browser, host_of};
use crate::ToolContext;

/// Fields wick adds to the call; the model's own fields of these names are dropped.
pub const DOMAIN: &str = "_domain";
pub const LABEL: &str = "_label";
pub const ASKS: &str = "_asks";
pub const NOTE: &str = "_note";
pub const SECRET: &str = "_secret";

/// The call with wick's fields added; a call that is not for the browser comes back unchanged.
pub fn describe(arguments: &Value, context: &ToolContext) -> Value {
    let Some(given) = arguments.as_object() else {
        return arguments.clone();
    };
    let mut described: Map<String, Value> = given
        .iter()
        .filter(|(key, _)| !key.starts_with('_'))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let browser = &context.browser;
    let action = super::action_of(arguments);
    described.insert("action".into(), json!(action));
    let current = browser
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(super::session::Session::host))
        .unwrap_or_default();
    let mut facts = Facts {
        domain: current.clone(),
        ..Facts::default()
    };
    match action {
        "open" => {
            let url = with_scheme(arguments["url"].as_str().unwrap_or_default());
            facts.domain = host_of(&url);
            facts.label = url;
            if !browser.knows_site(&facts.domain) {
                facts.asks = "opens a site not visited yet".into();
            }
        }
        "click" | "type" | "select" | "press" | "fill" => {
            element_facts(browser, action, arguments, &current, &mut facts);
        }
        _ => {}
    }
    described.insert(DOMAIN.into(), json!(facts.domain));
    described.insert(LABEL.into(), json!(facts.label));
    described.insert(ASKS.into(), json!(facts.asks));
    described.insert(SECRET.into(), json!(facts.secret));
    if !facts.asks.is_empty() {
        let mut note = format!("{} · {}", facts.asks, facts.domain);
        for (name, value) in &facts.fields {
            let _ = write!(note, "\n  {name}: {value}");
        }
        described.insert(NOTE.into(), json!(note));
    }
    Value::Object(described)
}

#[derive(Default)]
struct Facts {
    domain: String,
    label: String,
    asks: String,
    secret: bool,
    fields: Vec<(String, String)>,
}

fn element_facts(
    browser: &Browser,
    action: &str,
    arguments: &Value,
    current: &str,
    facts: &mut Facts,
) {
    let reference = arguments["ref"]
        .as_str()
        .unwrap_or_default()
        .trim_matches(['[', ']']);
    let element = match action {
        "press" => look_up(browser, ""),
        "type" => look_up(browser, reference),
        _ if reference.is_empty() => Value::Null,
        _ => look_up(browser, reference),
    };
    let name = element["name"].as_str().unwrap_or_default();
    let submit = arguments["submit"].as_bool() == Some(true);
    facts.label = match action {
        "fill" => fill_label(browser, arguments),
        "press" => arguments["text"].as_str().unwrap_or("Enter").to_owned(),
        _ if name.is_empty() => reference.to_owned(),
        _ => format!("{name:?}"),
    };
    facts.secret = element["secret"] == true;
    let href_host = host_of(element["href"].as_str().unwrap_or_default());
    let enter = action == "press"
        && arguments["text"]
            .as_str()
            .is_none_or(|key| key.eq_ignore_ascii_case("enter"));
    if action == "click" && !href_host.is_empty() && href_host != current {
        facts.domain.clone_from(&href_host);
        if !browser.knows_site(&href_host) {
            facts.asks = "goes to a site not visited yet".into();
        }
    }
    let sends = (action == "click" && element["submits"] == true)
        || ((submit || enter) && element["form"] == true)
        || (action == "fill" && submit);
    if sends {
        facts.asks = "submits a form".into();
        facts.fields = form_fields(browser, &element, arguments);
    } else if action == "click" && element["download"] == true {
        facts.asks = "downloads a file into the project".into();
    } else if action == "type" && element["file"] == true {
        facts.asks = "uploads a file".into();
        facts.fields.push((
            "file".into(),
            arguments["text"].as_str().unwrap_or_default().into(),
        ));
    }
}

/// The element `reference` names, or the focused one for an empty reference.
fn look_up(browser: &Browser, reference: &str) -> Value {
    let Ok(mut guard) = browser.session.lock() else {
        return Value::Null;
    };
    let Some(session) = guard.as_mut() else {
        return Value::Null;
    };
    let target = if reference.is_empty() {
        "null".to_owned()
    } else {
        json!(reference).to_string()
    };
    session
        .evaluate(&format!("__wick.describe({target})"))
        .unwrap_or(Value::Null)
}

fn fill_label(browser: &Browser, arguments: &Value) -> String {
    let Some(fields) = arguments["fields"].as_object() else {
        return String::new();
    };
    let names: Vec<String> = fields
        .keys()
        .map(|reference| {
            let element = look_up(browser, reference.trim_matches(['[', ']']));
            element["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map_or_else(|| reference.clone(), str::to_owned)
        })
        .collect();
    format!("{} fields: {}", names.len(), names.join(", "))
}

/// The filled fields of the form as the page holds them, then the values the call is about to
/// type, which are not in the page yet; passwords hidden.
fn form_fields(browser: &Browser, element: &Value, arguments: &Value) -> Vec<(String, String)> {
    let hidden = |value: &str, secret: bool| {
        if secret {
            "•••".to_owned()
        } else {
            value.to_owned()
        }
    };
    let mut fields: Vec<(String, String)> = element["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|field| {
            let name = field[0].as_str().unwrap_or_default().to_owned();
            (
                name,
                hidden(field[1].as_str().unwrap_or_default(), field[2] == true),
            )
        })
        .collect();
    let mut typed: Vec<(String, String)> =
        arguments["fields"]
            .as_object()
            .map_or_else(Vec::new, |given| {
                given
                    .iter()
                    .map(|(reference, value)| {
                        (
                            reference.clone(),
                            value.as_str().unwrap_or_default().to_owned(),
                        )
                    })
                    .collect()
            });
    if arguments["action"] == "type"
        && let Some(text) = arguments["text"].as_str()
    {
        let reference = arguments["ref"].as_str().unwrap_or_default();
        typed.push((reference.to_owned(), text.to_owned()));
    }
    for (reference, value) in typed {
        let field = look_up(browser, reference.trim_matches(['[', ']']));
        let name = field["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or(&reference)
            .to_owned();
        let shown = hidden(&value, field["secret"] == true);
        fields.retain(|(known, _)| *known != name);
        fields.push((name, shown));
    }
    fields
}
