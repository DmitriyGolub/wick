//! `/browser`: where the model's browser is, a window to watch it in, headless again, or closed.
//! Starting and stopping the browser takes a moment, so it happens off the interface thread.

use std::sync::Arc;

use wick_tools::browser::BrowserStatus;

use super::Interface;
use super::host::in_background;

pub fn command(interface: &mut Interface, word: Option<&str>) {
    let browser = Arc::clone(&interface.services.browser);
    let root = interface.root.clone();
    let work: Box<dyn FnOnce() -> Result<String, String> + Send> = match word {
        None | Some("status") => {
            interface.say(&status_line(&browser.status()));
            return;
        }
        Some("show" | "open" | "window") => Box::new(move || browser.show(&root)),
        Some("headless" | "hide") => Box::new(move || browser.set_headless(true, &root)),
        Some("close" | "stop") => Box::new(move || Ok(browser.close())),
        Some(other) => {
            interface.say(&format!(
                "/browser {other}? use /browser, show, headless or close"
            ));
            return;
        }
    };
    interface.say("browser…");
    in_background(&interface.sender, work, |interface, result| match result {
        Ok(text) | Err(text) => interface.say(&text),
    });
}

/// `Google Chrome · window · 2 tabs · Docs — https://…`, or why there is no browser.
pub fn status_line(status: &BrowserStatus) -> String {
    let Some(program) = &status.program else {
        return format!(
            "no browser found, so the model has no browser tool: {}",
            wick_tools::browser::install_hint()
        );
    };
    let name = program
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    let mode = if status.headless {
        "headless"
    } else {
        "window"
    };
    if !status.running {
        return format!(
            "{name} · {mode} · not running; it starts on the model's first page · \
             /browser show opens it now"
        );
    }
    let page = if status.url.is_empty() {
        "busy".to_owned()
    } else if status.title.is_empty() {
        status.url.clone()
    } else {
        format!("{} — {}", status.title, status.url)
    };
    let tabs = match status.tabs {
        1 => "1 tab".to_owned(),
        count => format!("{count} tabs"),
    };
    format!("{name} · {mode} · {tabs} · {page} · /browser close closes it")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn status(running: bool) -> BrowserStatus {
        BrowserStatus {
            program: Some(PathBuf::from(
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            )),
            running,
            headless: false,
            tabs: 2,
            url: "https://example.com/".into(),
            title: "Example".into(),
            seconds: 5,
        }
    }

    #[test]
    fn status_names_the_browser_and_the_page() {
        let line = status_line(&status(true));
        assert!(
            line.starts_with("Google Chrome · window · 2 tabs · Example — https://example.com/")
        );
        assert!(status_line(&status(false)).contains("not running"));
        let none = BrowserStatus {
            program: None,
            ..status(false)
        };
        assert!(status_line(&none).starts_with("no browser found"));
    }
}
