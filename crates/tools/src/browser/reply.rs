//! One `browser` call: start the browser when needed, run the action, and answer with where the
//! browser is, what happened on the way, and the page or the lines that changed.

use serde_json::Value;
use wick_wire::{BlobRef, ContentBlock};

use super::actions::Show;
use super::session::Session;
use super::snapshot;
use super::{Browser, NAME};
use crate::{ToolContext, ToolOutput};

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let browser = &context.browser;
    let action = super::action_of(arguments);
    let tab = tab_number(arguments);
    if action == "close" && tab.is_none() {
        return ToolOutput::ok(browser.close());
    }
    let Ok(mut guard) = browser.session.lock() else {
        return ToolOutput::error("the browser state is broken; run /browser close");
    };
    let mut started = String::new();
    if guard.as_mut().is_some_and(|session| !session.alive()) {
        *guard = None;
        started = "the browser was closed; started it again\n".into();
    }
    if guard.is_none() {
        match browser.start(&context.root) {
            Ok(session) => *guard = Some(session),
            Err(error) => return ToolOutput::error(error),
        }
        if started.is_empty() {
            started = starting_note(browser);
        }
    }
    let Some(session) = guard.as_mut() else {
        return ToolOutput::error("the browser did not start");
    };
    let mut output = act(browser, session, action, arguments, context);
    output.text.insert_str(0, &started);
    browser.remember_site(&session.host());
    output
}

fn starting_note(browser: &Browser) -> String {
    if browser.headless() {
        "started the browser headless\n".into()
    } else {
        "started the browser; the user can watch it and take over\n".into()
    }
}

fn tab_number(arguments: &Value) -> Option<usize> {
    let text = arguments["text"].as_str().map_or("", str::trim);
    text.parse().ok().or_else(|| {
        arguments["tab"]
            .as_u64()
            .and_then(|tab| usize::try_from(tab).ok())
    })
}

fn act(
    browser: &Browser,
    session: &mut Session,
    action: &str,
    arguments: &Value,
    context: &ToolContext,
) -> ToolOutput {
    if let Err(error) = session.absorb_events() {
        return ToolOutput::error(error);
    }
    let text = |key: &str| {
        arguments[key]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let reference = text("ref");
    let reference = reference.trim_start_matches('[').trim_end_matches(']');
    if action == "screenshot" {
        return screenshot(session, context);
    }
    let shown = match action {
        "open" => session.open(&text("url")),
        "snapshot" => Ok(Show::Whole),
        "read" => read(session, context),
        "click" => session.click(reference),
        "type" => typed(session, reference, arguments, context),
        "fill" => fill(session, arguments, context),
        "select" => session.choose(reference, &text("text")),
        "press" => session.press(first_of(&text("text"), &text("key"), "Enter")),
        "scroll" => session.scroll(
            Some(reference).filter(|reference| !reference.is_empty()),
            &text("text"),
        ),
        "back" => session.back(),
        "wait" => session.wait(
            &text("text"),
            arguments["seconds"].as_u64(),
            &context.cancel,
        ),
        "tabs" => session.tabs(tab_number(arguments)),
        "close" => session.close_tab(tab_number(arguments).unwrap_or(1)),
        other => Err(format!(
            "unknown action {other}; use open, snapshot, click, type, fill, select, press, \
             scroll, back, wait, read, tabs or close"
        )),
    };
    match shown {
        Ok(shown) => compose(browser, session, shown),
        Err(error) if error == super::cdp::DIALOG_OPEN => compose(browser, session, Show::Changes),
        Err(error) => failed(browser, session, &error),
    }
}

fn first_of<'text>(first: &'text str, second: &'text str, default: &'text str) -> &'text str {
    [first, second]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or(default)
}

fn typed(
    session: &mut Session,
    reference: &str,
    arguments: &Value,
    context: &ToolContext,
) -> Result<Show, String> {
    let text = arguments["text"].as_str().unwrap_or_default();
    session.type_into(reference, text, &context.root)?;
    if arguments["submit"].as_bool() == Some(true) {
        return session.press("Enter");
    }
    session.settle();
    Ok(Show::Changes)
}

fn fill(session: &mut Session, arguments: &Value, context: &ToolContext) -> Result<Show, String> {
    let fields = arguments["fields"]
        .as_object()
        .filter(|fields| !fields.is_empty())
        .ok_or("fill needs fields: {\"e3\": \"text\", ...}")?;
    for (reference, value) in fields {
        let text = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        let reference = reference.trim_start_matches('[').trim_end_matches(']');
        session.type_into(reference, &text, &context.root)?;
    }
    if arguments["submit"].as_bool() == Some(true) {
        return session.press("Enter");
    }
    session.settle();
    Ok(Show::Changes)
}

fn read(session: &mut Session, context: &ToolContext) -> Result<Show, String> {
    let (url, html) = session.html()?;
    let document = crate::web::markdown_of(&html, &url);
    let limit = context.limits.web_output_chars;
    let mut text = document;
    if text.len() > limit {
        let cut = text.floor_char_boundary(limit);
        text.truncate(cut);
        text.push_str("\n[cut here; scroll and snapshot to see the rest]");
    }
    Ok(Show::Text(text))
}

/// The reply: where the browser is, the notes, then the page or what changed.
fn compose(browser: &Browser, session: &mut Session, shown: Show) -> ToolOutput {
    let _ = session.absorb_events();
    let mut notes = std::mem::take(&mut session.notes);
    let page = match session.read_page() {
        Ok(page) => page,
        Err(error) => {
            let dialog = session.tab().ok().and_then(|tab| tab.dialog.clone());
            if let Some(dialog) = dialog {
                notes.retain(|note| !note.contains(" dialog "));
                notes.push(format!(
                    "{} dialog {:?} is open: press Enter to accept or Escape to dismiss",
                    dialog.kind, dialog.message
                ));
            }
            if notes.is_empty() {
                return ToolOutput::error(error);
            }
            return ToolOutput::ok(notes.join("\n"));
        }
    };
    let budget = browser.budget_characters();
    let mut lines = vec![snapshot::heading(&page)];
    lines.extend(notes);
    lines.extend(snapshot::warnings(&page, session.headless));
    lines.extend(session.console_lines());
    let tab = match session.tab() {
        Ok(tab) => tab,
        Err(error) => return ToolOutput::error(error),
    };
    let same_page = tab.last_url == page.url;
    let body = match shown {
        Show::Text(text) => text,
        Show::Changes if same_page => snapshot::diff(&tab.last, &page, budget)
            .unwrap_or_else(|| snapshot::render(&page, budget)),
        Show::Changes | Show::Whole => snapshot::render(&page, budget),
    };
    tab.last = page.lines.iter().map(|line| line.text.clone()).collect();
    tab.last_url.clone_from(&page.url);
    lines.push(body);
    ToolOutput::ok(lines.join("\n"))
}

fn failed(browser: &Browser, session: &mut Session, error: &str) -> ToolOutput {
    let _ = session.absorb_events();
    let mut lines = vec![format!("{NAME}: {error}")];
    lines.append(&mut session.notes);
    if let Ok(page) = session.read_page() {
        lines.insert(0, snapshot::heading(&page));
        lines.extend(snapshot::warnings(&page, browser.headless()));
    }
    ToolOutput::error(lines.join("\n"))
}

fn screenshot(session: &mut Session, context: &ToolContext) -> ToolOutput {
    let bytes = match session.screenshot() {
        Ok(bytes) => bytes,
        Err(error) => return ToolOutput::error(error),
    };
    let mut heading = session
        .read_page()
        .map_or_else(|_| String::new(), |page| snapshot::heading(&page));
    for line in session.console_lines() {
        heading.push('\n');
        heading.push_str(&line);
    }
    let image = context
        .blobs
        .as_deref()
        .and_then(|blobs| BlobRef::store(blobs, &bytes, "jpg").ok())
        .map(|data| ContentBlock::Image {
            media_type: "image/jpeg".into(),
            data,
        });
    match image {
        Some(image) => ToolOutput {
            text: format!("{heading}\nscreenshot of the visible part follows"),
            is_error: false,
            images: vec![image],
        },
        None => ToolOutput::error("could not keep the screenshot"),
    }
}
