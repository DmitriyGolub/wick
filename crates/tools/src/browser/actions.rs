//! What each action does in the page: clicks and keys as real input events, text through the
//! input method, and the page script for finding elements and reading the screen.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use super::cdp::DIALOG_OPEN;
use super::keys;
use super::session::Session;
use super::snapshot::{self, Page};

const PAGE_SCRIPT: &str = include_str!("page.js");
/// How long a page may take to load after a navigation.
const LOAD_TIMEOUT: Duration = Duration::from_secs(20);
/// The page counts as settled after this long without a change, or after the limit.
const QUIET_MILLISECONDS: u32 = 300;
const SETTLE_LIMIT_MILLISECONDS: u32 = 2500;
/// The longest `wait` may wait.
const WAIT_LIMIT: Duration = Duration::from_secs(60);
const WAIT_DEFAULT: Duration = Duration::from_secs(10);

/// What the reply after an action shows of the page.
pub enum Show {
    /// Only the lines that changed, or the whole page when it is new.
    Changes,
    /// The whole page.
    Whole,
    /// This text instead of the page.
    Text(String),
}

pub fn stale(reference: &str) -> String {
    if reference.is_empty() {
        return "give ref, the element's id from the snapshot, such as e3".into();
    }
    format!("no element {reference} on the page now; take a snapshot for fresh refs")
}

impl Session {
    /// Runs `expression` in the page after the helper script, and returns its value.
    pub fn evaluate(&mut self, expression: &str) -> Result<Value, String> {
        let tab = self.tab()?;
        if tab.dialog.is_some() {
            return Err(DIALOG_OPEN.into());
        }
        let session = tab.session.clone();
        let source = format!("{PAGE_SCRIPT}\n{expression}");
        let result = self.connection.page(
            &session,
            "Runtime.evaluate",
            json!({"expression": source, "returnByValue": true, "awaitPromise": true}),
        )?;
        if let Some(details) = result.get("exceptionDetails") {
            let text = details["exception"]["description"]
                .as_str()
                .or_else(|| details["text"].as_str())
                .unwrap_or("unknown error");
            return Err(format!("the page script failed: {text}"));
        }
        Ok(result["result"]["value"].clone())
    }

    fn call_page(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let session = self.tab()?.session.clone();
        self.connection.page(&session, method, params)
    }

    /// Waits for a load that started and then for the page to stop changing.
    pub fn settle(&mut self) {
        let session = match self.tab() {
            Ok(tab) => tab.session.clone(),
            Err(_) => return,
        };
        let _ = self.connection.pump(Duration::from_millis(200));
        if self.connection.seen(&session, "Page.frameStartedLoading") {
            let _ = self
                .connection
                .wait_for(&session, "Page.frameStoppedLoading", LOAD_TIMEOUT);
        }
        let quiet = format!("__wick.quiet({QUIET_MILLISECONDS}, {SETTLE_LIMIT_MILLISECONDS})");
        if let Err(error) = self.evaluate(&quiet)
            && error != DIALOG_OPEN
        {
            let _ = self
                .connection
                .wait_for(&session, "Page.loadEventFired", LOAD_TIMEOUT);
            let _ = self.evaluate(&quiet);
        }
    }

    /// The page as lines; refs go on from the tab's last one.
    pub fn read_page(&mut self) -> Result<Page, String> {
        let next = self.tab()?.next_ref;
        let value = self.evaluate(&format!(
            "__wick.next = Math.max(__wick.next, {next}); __wick.snapshot()"
        ))?;
        let page = snapshot::parse(&value);
        let tab = self.tab()?;
        tab.next_ref = page.next_ref;
        tab.url.clone_from(&page.url);
        tab.title.clone_from(&page.title);
        Ok(page)
    }

    pub fn open(&mut self, url: &str) -> Result<Show, String> {
        if self.tabs.is_empty() {
            let created = self
                .connection
                .call("Target.createTarget", json!({"url": "about:blank"}))?;
            let target = created["targetId"].as_str().unwrap_or_default().to_owned();
            self.attach(&target)?;
        }
        let address = with_scheme(url);
        let session = self.tab()?.session.clone();
        self.connection.take_events();
        let result = self.call_page("Page.navigate", json!({"url": address}))?;
        if let Some(error) = result["errorText"].as_str().filter(|text| !text.is_empty()) {
            return Err(format!("cannot open {address}: {error}"));
        }
        if result.get("loaderId").is_some() {
            let _ = self
                .connection
                .wait_for(&session, "Page.loadEventFired", LOAD_TIMEOUT);
        }
        self.settle();
        Ok(Show::Whole)
    }

    pub fn click(&mut self, reference: &str) -> Result<Show, String> {
        let point = self.evaluate(&format!("__wick.point({})", json!(reference)))?;
        if point["error"].is_string() {
            return Err(stale(reference));
        }
        let covered = point["covered"].as_str().unwrap_or_default();
        if !covered.is_empty() {
            return Err(format!(
                "{reference} is covered by {covered}; close or answer that first"
            ));
        }
        let (x, y) = (
            point["x"].as_f64().unwrap_or(0.0),
            point["y"].as_f64().unwrap_or(0.0),
        );
        self.connection.take_events();
        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            self.call_page(
                "Input.dispatchMouseEvent",
                json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1}),
            )?;
        }
        self.settle();
        Ok(Show::Changes)
    }

    /// Types `text` into the field, replacing what it held; a file field takes a path instead.
    pub fn type_into(&mut self, reference: &str, text: &str, root: &Path) -> Result<(), String> {
        let target = if reference.is_empty() {
            "null".to_owned()
        } else {
            json!(reference).to_string()
        };
        let focused = self.evaluate(&format!("__wick.focus({target})"))?;
        match focused["kind"].as_str() {
            None => Err(stale(reference)),
            Some("file") => self.upload(reference, text, root),
            Some("select") => self.choose(reference, text).map(|_| ()),
            Some("toggle") => Err(format!(
                "{reference} is a checkbox or radio button: click it instead"
            )),
            Some("other") if focused["focused"] != true => Err(format!(
                "{reference} does not take text; click it, or type into a text field"
            )),
            Some(_) if text.is_empty() => self.press_key("Backspace"),
            Some(_) => self
                .call_page("Input.insertText", json!({"text": text}))
                .map(|_| ()),
        }
    }

    fn upload(&mut self, reference: &str, path: &str, root: &Path) -> Result<(), String> {
        let file = root.join(path);
        if !file.is_file() {
            return Err(format!("no file {path} to upload"));
        }
        let session = self.tab()?.session.clone();
        let found = self.connection.page(
            &session,
            "Runtime.evaluate",
            json!({"expression": format!("window.__wick.find({})", json!(reference))}),
        )?;
        let object = found["result"]["objectId"]
            .as_str()
            .ok_or_else(|| stale(reference))?;
        self.connection.page(
            &session,
            "DOM.setFileInputFiles",
            json!({"files": [file.display().to_string()], "objectId": object}),
        )?;
        Ok(())
    }

    pub fn choose(&mut self, reference: &str, wanted: &str) -> Result<Show, String> {
        let chosen = self.evaluate(&format!(
            "__wick.choose({}, {})",
            json!(reference),
            json!(wanted)
        ))?;
        match chosen["error"].as_str() {
            None => {
                self.settle();
                Ok(Show::Changes)
            }
            Some("gone") => Err(stale(reference)),
            Some("not a select") => Err(format!(
                "{reference} is not a <select>: click it, then click the option"
            )),
            Some(_) => {
                let options: Vec<&str> = chosen["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                Err(format!(
                    "no option {wanted:?} in {reference}; options: {}",
                    options.join(" | ")
                ))
            }
        }
    }

    /// A key; while a page dialog is open, Enter accepts it and Escape dismisses it.
    pub fn press(&mut self, name: &str) -> Result<Show, String> {
        if self.tab()?.dialog.is_some() {
            let accept = !name.eq_ignore_ascii_case("escape") && !name.eq_ignore_ascii_case("esc");
            self.call_page("Page.handleJavaScriptDialog", json!({"accept": accept}))?;
            self.tab()?.dialog = None;
            self.settle();
            let verb = if accept { "accepted" } else { "dismissed" };
            self.notes.push(format!("the dialog was {verb}"));
            return Ok(Show::Changes);
        }
        self.connection.take_events();
        self.press_key(name)?;
        self.settle();
        Ok(Show::Changes)
    }

    fn press_key(&mut self, name: &str) -> Result<(), String> {
        for event in keys::events(name)? {
            self.call_page("Input.dispatchKeyEvent", event)?;
        }
        Ok(())
    }

    pub fn scroll(&mut self, reference: Option<&str>, direction: &str) -> Result<Show, String> {
        if let Some(reference) = reference {
            let point = self.evaluate(&format!("__wick.point({})", json!(reference)))?;
            if point["error"].is_string() {
                return Err(stale(reference));
            }
            return Ok(Show::Whole);
        }
        let size = self.evaluate("[innerWidth, innerHeight]")?;
        let width = size[0].as_f64().unwrap_or(1280.0);
        let height = size[1].as_f64().unwrap_or(800.0);
        let sign = if direction.eq_ignore_ascii_case("up") {
            -1.0
        } else {
            1.0
        };
        self.call_page(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseWheel", "x": width / 2.0, "y": height / 2.0,
                   "deltaX": 0, "deltaY": sign * height * 0.8}),
        )?;
        std::thread::sleep(Duration::from_millis(150));
        self.settle();
        Ok(Show::Whole)
    }

    pub fn back(&mut self) -> Result<Show, String> {
        let history = self.call_page("Page.getNavigationHistory", json!({}))?;
        let current = history["currentIndex"].as_u64().unwrap_or(0);
        let entries = history["entries"].as_array().cloned().unwrap_or_default();
        let previous = current
            .checked_sub(1)
            .and_then(|index| entries.get(usize::try_from(index).ok()?))
            .ok_or("there is no page to go back to")?;
        self.connection.take_events();
        self.call_page(
            "Page.navigateToHistoryEntry",
            json!({"entryId": previous["id"]}),
        )?;
        self.settle();
        Ok(Show::Whole)
    }

    /// Waits until `text` shows on the page, or for the page to settle when no text is given.
    pub fn wait(
        &mut self,
        text: &str,
        seconds: Option<u64>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Show, String> {
        if text.is_empty() {
            self.settle();
            return Ok(Show::Changes);
        }
        let limit = seconds
            .map_or(WAIT_DEFAULT, Duration::from_secs)
            .min(WAIT_LIMIT);
        let started = Instant::now();
        let check = format!(
            "(document.body ? document.body.innerText : '').toLowerCase().includes({})",
            json!(text.to_lowercase())
        );
        while started.elapsed() < limit && !cancel.load(Ordering::Relaxed) {
            if self.evaluate(&check).ok() == Some(Value::Bool(true)) {
                self.settle();
                return Ok(Show::Changes);
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Err(format!(
            "{text:?} did not appear within {} seconds",
            limit.as_secs()
        ))
    }

    /// The tabs wick works in, or a switch to tab `wanted` (from 1).
    pub fn tabs(&mut self, wanted: Option<usize>) -> Result<Show, String> {
        if let Some(number) = wanted {
            let index = number
                .checked_sub(1)
                .filter(|index| *index < self.tabs.len())
                .ok_or_else(|| format!("no tab {number}; there are {}", self.tabs.len()))?;
            self.active = index;
            let target = self.tabs[index].target.clone();
            self.connection
                .call("Target.activateTarget", json!({"targetId": target}))?;
            return Ok(Show::Whole);
        }
        let lines: Vec<String> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let mark = if index == self.active { "*" } else { " " };
                format!("{mark} tab {}: {} — {}", index + 1, tab.title, tab.url)
            })
            .collect();
        Ok(Show::Text(lines.join("\n")))
    }

    pub fn close_tab(&mut self, number: usize) -> Result<Show, String> {
        let index = number
            .checked_sub(1)
            .filter(|index| *index < self.tabs.len())
            .ok_or_else(|| format!("no tab {number}; there are {}", self.tabs.len()))?;
        let target = self.tabs[index].target.clone();
        self.connection
            .call("Target.closeTarget", json!({"targetId": target}))?;
        let _ = self.connection.pump(Duration::from_millis(200));
        self.absorb_events()?;
        Ok(Show::Whole)
    }

    pub fn screenshot(&mut self) -> Result<Vec<u8>, String> {
        let shot = self.call_page(
            "Page.captureScreenshot",
            json!({"format": "jpeg", "quality": 70}),
        )?;
        base64::engine::general_purpose::STANDARD
            .decode(shot["data"].as_str().unwrap_or_default())
            .map_err(|error| format!("the screenshot was broken: {error}"))
    }

    pub fn html(&mut self) -> Result<(String, String), String> {
        let value = self.evaluate("[location.href, document.documentElement.outerHTML]")?;
        Ok((
            value[0].as_str().unwrap_or_default().to_owned(),
            value[1].as_str().unwrap_or_default().to_owned(),
        ))
    }
}

/// `example.com` opens as `https://example.com`; `localhost:3000` as `http://`.
pub fn with_scheme(url: &str) -> String {
    let url = url.trim();
    if url.contains("://") || url.starts_with("about:") || url.starts_with("data:") {
        return url.to_owned();
    }
    let local = url.starts_with("localhost") || url.starts_with("127.") || url.starts_with("[::1]");
    if local {
        format!("http://{url}")
    } else {
        format!("https://{url}")
    }
}
