//! `browser`: a Chromium browser on this machine, driven over the `DevTools` protocol, that the
//! model reads as short lines with refs and the user can watch and take over.

mod actions;
mod cdp;
mod console;
mod describe;
mod keys;
mod launch;
mod reply;
mod session;
mod snapshot;
mod websocket;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;
use wick_wire::ToolSpec;

pub use describe::describe;
pub use launch::install_hint;
pub use reply::run;
use session::Session;

pub const NAME: &str = "browser";

const DESCRIPTION: &str = "A browser the user watches; also how to look at a page or app you \
built: open its local URL, then snapshot or screenshot; replies end with the page's console \
errors and warnings. snapshot lists the screen with refs like \
[e5]. click ref; type ref text (submit:true = Enter); fill fields {ref: text}; select ref text; \
press text=key; scroll text=up|down; wait text; open url; read = page text; back; tabs text=N; \
close if asked. On a CAPTCHA, stop and ask the user.";

const ACTIONS: [&str; 13] = [
    "open", "snapshot", "read", "click", "type", "fill", "select", "press", "scroll", "back",
    "wait", "tabs", "close",
];

/// Actions that only look: plan mode allows them, and they never ask.
pub const LOOKING: [&str; 7] = [
    "snapshot",
    "read",
    "scroll",
    "wait",
    "tabs",
    "screenshot",
    "close",
];

#[derive(Debug, Clone)]
pub struct BrowserSettings {
    pub enabled: bool,
    /// The browser to start; unset, the first Chrome, Chromium, Edge or Brave found.
    pub program: Option<PathBuf>,
    /// wick's own profile, never the user's.
    pub profile: PathBuf,
    pub headless: bool,
    /// About how many tokens a snapshot may take.
    pub budget_tokens: usize,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            program: None,
            profile: PathBuf::new(),
            headless: false,
            budget_tokens: 1500,
        }
    }
}

/// What `/browser` and the agents panel show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserStatus {
    pub program: Option<PathBuf>,
    pub running: bool,
    pub headless: bool,
    pub tabs: usize,
    pub url: String,
    pub title: String,
    pub seconds: u64,
}

#[derive(Default)]
pub struct Browser {
    settings: BrowserSettings,
    program: Option<PathBuf>,
    headless: AtomicBool,
    session: Mutex<Option<Session>>,
    /// Sites the user let the browser go to in this session; going elsewhere asks.
    visited: Mutex<BTreeSet<String>>,
}

impl Browser {
    pub fn new(settings: BrowserSettings) -> Self {
        let program = if settings.enabled {
            launch::find(settings.program.as_deref())
        } else {
            None
        };
        Self {
            headless: AtomicBool::new(settings.headless),
            program,
            settings,
            ..Self::default()
        }
    }

    pub fn program(&self) -> Option<&PathBuf> {
        self.program.as_ref()
    }

    /// The tool, when a browser was found; `screenshot` only for a model that sees images.
    pub fn spec(&self, sees_images: bool) -> Option<ToolSpec> {
        self.program.as_ref()?;
        let mut actions: Vec<&str> = ACTIONS.to_vec();
        if sees_images {
            actions.push("screenshot");
        }
        Some(crate::spec::tool(
            NAME,
            DESCRIPTION,
            &json!({
                "action": {"type": "string", "enum": actions},
                "url": {"type": "string"},
                "ref": {"type": "string"},
                "text": {"type": "string"},
                "fields": {"type": "object"},
                "submit": {"type": "boolean"},
            }),
            &["action"],
        ))
    }

    fn budget_characters(&self) -> usize {
        self.settings.budget_tokens.max(200) * 4
    }

    pub fn headless(&self) -> bool {
        self.headless.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> BrowserStatus {
        let mut status = BrowserStatus {
            program: self.program.clone(),
            running: false,
            headless: self.headless(),
            tabs: 0,
            url: String::new(),
            title: String::new(),
            seconds: 0,
        };
        let Ok(guard) = self.session.try_lock() else {
            status.running = true;
            return status;
        };
        if let Some(session) = guard.as_ref() {
            status.running = true;
            status.headless = session.headless;
            status.tabs = session.tabs.len();
            status.seconds = session.started.elapsed().as_secs();
            if let Some(tab) = session.tabs.get(session.active) {
                status.url.clone_from(&tab.url);
                status.title.clone_from(&tab.title);
            }
        }
        status
    }

    /// Closes the browser; the next call starts it again.
    pub fn close(&self) -> String {
        let taken = self.session.lock().ok().and_then(|mut guard| guard.take());
        match taken {
            Some(session) => {
                session.close();
                "closed the browser".into()
            }
            None => "the browser is not running".into(),
        }
    }

    /// Headless or with a window from the next start; a running browser restarts at its page.
    pub fn set_headless(
        &self,
        headless: bool,
        downloads: &std::path::Path,
    ) -> Result<String, String> {
        self.headless.store(headless, Ordering::Relaxed);
        let mut guard = self
            .session
            .lock()
            .map_err(|_| "the browser state is broken".to_owned())?;
        let Some(session) = guard.take() else {
            return Ok(if headless {
                "the browser will start headless".into()
            } else {
                "the browser will start with a window".into()
            });
        };
        let url = session.tabs.get(session.active).map(|tab| tab.url.clone());
        session.close();
        let mut session = self.start(downloads)?;
        if let Some(url) = url.filter(|url| !url.is_empty() && url != "about:blank") {
            session.open(&url)?;
        }
        *guard = Some(session);
        Ok(if headless {
            "the browser runs headless now".into()
        } else {
            "the browser window is open".into()
        })
    }

    /// A window to watch: starts the browser with one, or restarts a headless one at its page.
    pub fn show(&self, downloads: &std::path::Path) -> Result<String, String> {
        let running_headed = self
            .session
            .lock()
            .map_err(|_| "the browser state is broken".to_owned())?
            .as_ref()
            .map(|session| !session.headless);
        match running_headed {
            Some(true) => Ok("the browser window is already open".into()),
            Some(false) => self.set_headless(false, downloads),
            None => {
                self.headless.store(false, Ordering::Relaxed);
                let session = self.start(downloads)?;
                if let Ok(mut guard) = self.session.lock() {
                    *guard = Some(session);
                }
                Ok("opened the browser window".into())
            }
        }
    }

    fn start(&self, downloads: &std::path::Path) -> Result<Session, String> {
        let program = self
            .program
            .as_ref()
            .ok_or_else(|| format!("no browser found: {}", install_hint()))?;
        Session::start(program, &self.settings.profile, self.headless(), downloads)
    }

    fn remember_site(&self, host: &str) {
        if let (false, Ok(mut visited)) = (host.is_empty(), self.visited.lock()) {
            visited.insert(host.to_owned());
        }
    }

    fn knows_site(&self, host: &str) -> bool {
        self.visited
            .lock()
            .is_ok_and(|visited| visited.contains(host))
    }
}

impl crate::jobs::Resource for Browser {
    fn view(&self) -> Option<crate::JobView> {
        let status = self.status();
        if !status.running {
            return None;
        }
        let name = self
            .program
            .as_ref()
            .and_then(|path| path.file_stem())
            .map_or_else(
                || "browser".to_owned(),
                |stem| stem.to_string_lossy().into_owned(),
            );
        let mode = if status.headless {
            "headless"
        } else {
            "window"
        };
        Some(crate::JobView {
            id: NAME.into(),
            command: match status.tabs {
                1 => format!("{name} · {mode} · 1 tab"),
                tabs => format!("{name} · {mode} · {tabs} tabs"),
            },
            state: "running".into(),
            seconds: status.seconds,
            last_line: if status.title.is_empty() {
                status.url
            } else {
                format!("{} — {}", status.title, status.url)
            },
        })
    }

    fn stop(&self) -> String {
        self.close()
    }

    fn tail(&self) -> String {
        let status = self.status();
        format!(
            "{} — {}\n/browser show opens the window, /browser close closes it",
            status.title, status.url
        )
    }
}

/// The action a call asks for; models that leave it out mean `open` when they give a URL and
/// `fill` when they give fields.
pub fn action_of(arguments: &serde_json::Value) -> &str {
    match arguments["action"]
        .as_str()
        .filter(|action| !action.is_empty())
    {
        Some(action) => action,
        None if arguments["url"].is_string() => "open",
        None if arguments["fields"].is_object() => "fill",
        None => "snapshot",
    }
}

/// The host of a URL in lowercase, without user or port.
pub fn host_of(url: &str) -> String {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host.starts_with('[') {
        host.split(']')
            .next()
            .unwrap_or(host)
            .trim_start_matches('[')
    } else {
        host.split(':').next().unwrap_or(host)
    };
    host.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_action_follows_the_arguments() {
        assert_eq!(action_of(&json!({"url": "example.com"})), "open");
        assert_eq!(action_of(&json!({"fields": {"e1": "a"}})), "fill");
        assert_eq!(action_of(&json!({})), "snapshot");
        assert_eq!(action_of(&json!({"action": "click", "url": "x"})), "click");
        assert_eq!(host_of("https://User@Example.com:8080/a"), "example.com");
    }
}
