//! The running browser as wick sees it: the tabs it works in, and what happened in them since the
//! last call, such as a new tab, a dialog or a download.

use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::cdp::{Connection, Event};
use super::launch;

/// A dialog the page waits on; `alert` ones are accepted at once and never kept.
#[derive(Debug, Clone)]
pub struct Dialog {
    pub kind: String,
    pub message: String,
}

pub struct Tab {
    pub target: String,
    pub session: String,
    pub url: String,
    pub title: String,
    /// Refs go on from here on the next page, so an old ref never names a new element.
    pub next_ref: u64,
    /// Every line of the last snapshot, for the next diff.
    pub last: Vec<String>,
    pub last_url: String,
    pub dialog: Option<Dialog>,
}

pub struct Session {
    pub connection: Connection,
    child: Option<Child>,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub headless: bool,
    pub started: Instant,
    /// What happened that the model has not been told yet.
    pub notes: Vec<String>,
}

impl Session {
    pub fn start(
        program: &Path,
        profile: &Path,
        headless: bool,
        downloads: &Path,
    ) -> Result<Self, String> {
        let launched = launch::connect_or_start(program, profile, headless)?;
        let mut session = Self {
            connection: launched.connection,
            tabs: Vec::new(),
            active: 0,
            headless,
            started: Instant::now(),
            notes: Vec::new(),
            child: launched.child,
        };
        session
            .connection
            .call("Target.setDiscoverTargets", json!({"discover": true}))?;
        let _ = session.connection.call(
            "Browser.setDownloadBehavior",
            json!({"behavior": "allow", "downloadPath": downloads.display().to_string(),
                   "eventsEnabled": true}),
        );
        let blank = session.blank_page()?;
        session.attach(&blank)?;
        Ok(session)
    }

    /// The empty page a browser this wick started opened with, else a new tab.
    fn blank_page(&mut self) -> Result<String, String> {
        if self.child.is_some() {
            let targets = self.connection.call("Target.getTargets", json!({}))?;
            let blank = targets["targetInfos"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|info| info["type"] == "page" && info["url"] == "about:blank");
            if let Some(target) = blank.and_then(|info| info["targetId"].as_str()) {
                return Ok(target.to_owned());
            }
        }
        let created = self
            .connection
            .call("Target.createTarget", json!({"url": "about:blank"}))?;
        created["targetId"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "the browser opened no tab".to_owned())
    }

    /// Starts working in the tab `target` and makes it the active one.
    pub fn attach(&mut self, target: &str) -> Result<(), String> {
        let attached = self.connection.call(
            "Target.attachToTarget",
            json!({"targetId": target, "flatten": true}),
        )?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("the browser did not attach to the tab")?
            .to_owned();
        self.connection.page(&session, "Page.enable", json!({}))?;
        super::console::install(self, &session);
        let _ = self.connection.page(
            &session,
            "Page.setInterceptFileChooserDialog",
            json!({"enabled": true}),
        );
        let next_ref = self.tabs.iter().map(|tab| tab.next_ref).max().unwrap_or(1);
        self.tabs.push(Tab {
            target: target.to_owned(),
            session,
            url: String::new(),
            title: String::new(),
            next_ref,
            last: Vec::new(),
            last_url: String::new(),
            dialog: None,
        });
        self.active = self.tabs.len() - 1;
        Ok(())
    }

    pub fn tab(&mut self) -> Result<&mut Tab, String> {
        self.tabs
            .get_mut(self.active)
            .ok_or_else(|| "no tab is open; open a page first".to_owned())
    }

    /// Whether the browser still answers; false once the user closed it.
    pub fn alive(&mut self) -> bool {
        if let Some(child) = &mut self.child
            && !matches!(child.try_wait(), Ok(None))
        {
            return false;
        }
        self.connection
            .call_in(
                None,
                "Browser.getVersion",
                json!({}),
                Duration::from_secs(3),
            )
            .is_ok()
    }

    /// Reads the events that came and turns them into notes and tab changes.
    pub fn absorb_events(&mut self) -> Result<(), String> {
        self.connection.pump(Duration::from_millis(1))?;
        for event in self.connection.take_events() {
            self.absorb(&event)?;
        }
        Ok(())
    }

    fn absorb(&mut self, event: &Event) -> Result<(), String> {
        let params = &event.params;
        match event.method.as_str() {
            "Target.targetCreated" => self.adopt(&params["targetInfo"])?,
            "Target.targetDestroyed" => self.forget(params["targetId"].as_str().unwrap_or("")),
            "Page.javascriptDialogOpening" => self.dialog(event)?,
            "Page.fileChooserOpened" => self.notes.push(
                "a file picker opened: type the path of the file into that file field instead"
                    .into(),
            ),
            "Browser.downloadWillBegin" => self.notes.push(format!(
                "download started: {}",
                params["suggestedFilename"].as_str().unwrap_or("a file")
            )),
            "Browser.downloadProgress" if params["state"] == "completed" => {
                self.notes
                    .push("the download finished; the file is in the project folder".into());
            }
            _ => {}
        }
        Ok(())
    }

    /// A tab one of ours opened, such as a link with `target=_blank`, becomes the active tab.
    fn adopt(&mut self, info: &Value) -> Result<(), String> {
        let opener = info["openerId"].as_str().unwrap_or_default();
        let target = info["targetId"].as_str().unwrap_or_default();
        let ours = self.tabs.iter().any(|tab| tab.target == opener);
        if info["type"] != "page" || !ours || self.tabs.iter().any(|tab| tab.target == target) {
            return Ok(());
        }
        self.attach(target)?;
        self.notes.push(format!(
            "a new tab opened and is now active (tab {}); `tabs` lists them",
            self.tabs.len()
        ));
        Ok(())
    }

    fn forget(&mut self, target: &str) {
        let Some(index) = self.tabs.iter().position(|tab| tab.target == target) else {
            return;
        };
        self.tabs.remove(index);
        if self.active >= index && self.active > 0 {
            self.active -= 1;
        }
        self.notes.push(if self.tabs.is_empty() {
            "the tab was closed; open a page to go on".into()
        } else {
            format!("a tab was closed; tab {} is active", self.active + 1)
        });
    }

    fn dialog(&mut self, event: &Event) -> Result<(), String> {
        let kind = event.params["type"].as_str().unwrap_or("alert").to_owned();
        let message = event.params["message"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let Some(session) = event.session.clone() else {
            return Ok(());
        };
        if kind == "alert" || kind == "beforeunload" {
            self.connection.page(
                &session,
                "Page.handleJavaScriptDialog",
                json!({"accept": true}),
            )?;
            self.notes
                .push(format!("{kind} {message:?} was shown and accepted"));
            return Ok(());
        }
        self.notes.push(format!(
            "{kind} dialog {message:?} is open: press Enter to accept or Escape to dismiss"
        ));
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.session == session) {
            tab.dialog = Some(Dialog { kind, message });
        }
        Ok(())
    }

    /// Closes the browser if this wick started it, else only the tabs it opened.
    pub fn close(mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = self.connection.call("Browser.close", json!({}));
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(3) {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            return;
        }
        for tab in std::mem::take(&mut self.tabs) {
            let _ = self
                .connection
                .call("Target.closeTarget", json!({"targetId": tab.target}));
        }
    }

    pub fn host(&self) -> String {
        self.tabs
            .get(self.active)
            .map_or_else(String::new, |tab| super::host_of(&tab.url))
    }
}
