//! `web_fetch` and `web_search`: pages as compact markdown, cached for the session, and search
//! through an API the user chose.

mod address;
mod backends;
mod fetch;
mod html;
mod http;
mod markdown;
mod rank;
mod search;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;
use ureq::Agent;
use wick_wire::ToolSpec;

pub use backends::{Backend, SearchSettings};

/// Pages stay fresh this long, as in Claude Code.
const CACHE_LIFETIME: Duration = Duration::from_mins(15);
const CACHE_PAGES: usize = 64;
const MARKER: &str = "web-content";

const FETCH: &str = "Fetch a web page as markdown. With `query`, only the passages relevant to \
it; without, the page, cut when long, with the full text saved to a file you can `read`.";
const SEARCH: &str = "Search the web: title, URL, date and snippet per result. `read` also \
fetches that many top results and returns their passages relevant to the query.";

#[derive(Debug, Clone, Default)]
pub struct WebSettings {
    /// Offer `web_fetch` to the model.
    pub fetch: bool,
    /// Let `web_fetch` reach localhost and private networks.
    pub allow_private: bool,
    pub search: Option<SearchSettings>,
}

/// One readable page: markdown for HTML, the text itself for text formats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Readable {
    pub url: String,
    pub title: String,
    pub text: String,
    pub truncated: bool,
}

#[derive(Default)]
pub struct Web {
    pub settings: WebSettings,
    pages: OnceLock<Agent>,
    apis: OnceLock<Agent>,
    cache: Mutex<HashMap<String, (Instant, Arc<Readable>)>>,
}

impl Web {
    pub fn new(settings: WebSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    /// The web tools this session offers: `web_fetch` unless turned off, `web_search` only with a
    /// configured backend.
    pub fn specs(&self) -> Vec<ToolSpec> {
        let mut specs = Vec::new();
        if self.settings.fetch {
            specs.push(crate::spec::tool(
                "web_fetch",
                FETCH,
                &json!({"url": {"type": "string"}, "query": {"type": "string"}}),
                &["url"],
            ));
        }
        if self.settings.search.is_some() {
            specs.push(crate::spec::tool(
                "web_search",
                SEARCH,
                &json!({
                    "query": {"type": "string"},
                    "count": {"type": "integer", "minimum": 1, "maximum": 10},
                    "read": {"type": "integer", "minimum": 0, "maximum": 5},
                }),
                &["query"],
            ));
        }
        specs
    }

    fn pages(&self) -> &Agent {
        self.pages
            .get_or_init(|| http::agent(self.settings.allow_private))
    }

    fn apis(&self) -> &Agent {
        self.apis.get_or_init(|| http::agent(true))
    }

    fn cached(&self, url: &str) -> Option<Arc<Readable>> {
        let cache = self.cache.lock().ok()?;
        let (stored, page) = cache.get(url)?;
        (stored.elapsed() < CACHE_LIFETIME).then(|| Arc::clone(page))
    }

    fn remember(&self, url: &str, page: &Arc<Readable>) {
        let Ok(mut cache) = self.cache.lock() else {
            return;
        };
        cache.retain(|_, (stored, _)| stored.elapsed() < CACHE_LIFETIME);
        if cache.len() >= CACHE_PAGES
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (stored, _))| *stored)
                .map(|(key, _)| key.clone())
        {
            cache.remove(&oldest);
        }
        cache.insert(url.to_owned(), (Instant::now(), Arc::clone(page)));
    }
}

pub use fetch::run as run_fetch;

/// A page's HTML as the markdown `web_fetch` returns, for the browser's `read`.
pub(crate) fn markdown_of(html: &str, url: &str) -> String {
    let document = markdown::convert(html, url);
    if document.title.is_empty() {
        document.markdown
    } else {
        format!("# {}\n\n{}", document.title, document.markdown)
    }
}
pub use search::run as run_search;

const TEXT_FILE_ENDINGS: [&str; 4] = [".md", ".markdown", ".txt", ".mdx"];

/// Turns a response into text the model can read, or says why it cannot.
fn readable(response: http::Response) -> Result<Readable, String> {
    let kind = response
        .content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let text = String::from_utf8_lossy(&response.body);
    let looks_like_html = kind.is_empty()
        && text
            .trim_start()
            .get(..256)
            .unwrap_or(text.trim_start())
            .to_ascii_lowercase()
            .contains("<html");
    if kind == "text/html" || kind == "application/xhtml+xml" || looks_like_html {
        let document = markdown::convert(&text, &response.url);
        return Ok(Readable {
            url: response.url,
            title: document.title,
            text: document.markdown,
            truncated: response.truncated,
        });
    }
    if kind == "application/pdf" {
        return Err(format!(
            "{} is a PDF; reading PDFs is not supported yet",
            response.url
        ));
    }
    let textual = kind.is_empty()
        || kind.starts_with("text/")
        || kind.ends_with("json")
        || kind.ends_with("xml")
        || kind.contains("javascript")
        || kind.contains("yaml")
        || kind.contains("toml");
    let textual = textual || (is_unknown_binary(&kind) && names_text_file(&response.url));
    if !textual || response.body.contains(&0) {
        return Err(format!(
            "{} is {kind}, not text; wick reads only text pages",
            response.url
        ));
    }
    Ok(Readable {
        url: response.url,
        title: String::new(),
        text: text.into_owned(),
        truncated: response.truncated,
    })
}

/// A type servers send when they do not know better, such as for `.md` files.
fn is_unknown_binary(kind: &str) -> bool {
    matches!(kind, "application/octet-stream" | "binary/octet-stream")
}

/// Whether the address ends in a text file name, such as the `.html.md` pages of docs sites.
fn names_text_file(url: &str) -> bool {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    TEXT_FILE_ENDINGS
        .iter()
        .any(|ending| path.ends_with(ending))
}

/// Page text inside the marker, with any closing marker in the page itself broken up.
fn wrap(page: &Readable, body: &str) -> String {
    let title = page.title.replace('"', "'");
    let body = body.replace(&format!("</{MARKER}"), &format!("<\\/{MARKER}"));
    let cut = if page.truncated {
        "\n[the page was larger than 5 MB; only the start was read]"
    } else {
        ""
    };
    format!(
        "<{MARKER} source=\"{}\" title=\"{title}\">\n{body}{cut}\n</{MARKER}>",
        page.url
    )
}

#[cfg(test)]
mod tests;
