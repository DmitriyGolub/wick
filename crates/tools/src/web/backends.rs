//! Search APIs: one request and one result shape per backend, nothing scraped.

use std::time::Duration;

use serde_json::{Value, json};
use ureq::Agent;

use super::html::{Token, tokens};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Brave,
    Tavily,
    Exa,
    Searxng,
    Jina,
    Parallel,
}

impl Backend {
    pub const ALL: [Self; 6] = [
        Self::Brave,
        Self::Tavily,
        Self::Exa,
        Self::Parallel,
        Self::Jina,
        Self::Searxng,
    ];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|backend| backend.name() == name.trim().to_ascii_lowercase())
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Brave => "brave",
            Self::Tavily => "tavily",
            Self::Exa => "exa",
            Self::Searxng => "searxng",
            Self::Jina => "jina",
            Self::Parallel => "parallel",
        }
    }

    /// The environment variable with the API key; `SearXNG` runs without one.
    pub fn key_variable(self) -> Option<&'static str> {
        match self {
            Self::Brave => Some("BRAVE_API_KEY"),
            Self::Tavily => Some("TAVILY_API_KEY"),
            Self::Exa => Some("EXA_API_KEY"),
            Self::Searxng => None,
            Self::Jina => Some("JINA_API_KEY"),
            Self::Parallel => Some("PARALLEL_API_KEY"),
        }
    }

    fn default_url(self) -> &'static str {
        match self {
            Self::Brave => "https://api.search.brave.com/res/v1/web/search",
            Self::Tavily => "https://api.tavily.com/search",
            Self::Exa => "https://api.exa.ai/search",
            Self::Searxng => "",
            Self::Jina => "https://s.jina.ai/",
            Self::Parallel => "https://api.parallel.ai/v1/search",
        }
    }
}

/// The backend, its key, and its address: needed for `SearXNG`, optional for the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSettings {
    pub backend: Backend,
    pub key: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub date: String,
    /// Page text the backend sent along, so the page need not be fetched.
    pub content: Option<String>,
}

pub struct Query<'text> {
    pub text: &'text str,
    pub count: usize,
    pub with_content: bool,
}

pub fn search(
    agent: &Agent,
    settings: &SearchSettings,
    query: &Query<'_>,
    timeout: Duration,
) -> Result<Vec<Hit>, String> {
    let backend = settings.backend;
    let url = settings
        .url
        .as_deref()
        .filter(|url| !url.is_empty())
        .unwrap_or(backend.default_url());
    if url.is_empty() {
        return Err(format!("set url under [web] for {}", backend.name()));
    }
    let key = settings.key.clone().unwrap_or_default();
    if key.is_empty() && backend.key_variable().is_some() {
        return Err(format!(
            "no API key for {0}; run wick login {0} or set {1}",
            backend.name(),
            backend.key_variable().unwrap_or_default()
        ));
    }
    let body = send(agent, backend, url, &key, query, timeout)?;
    let json: Value = serde_json::from_str(&body).map_err(|error| {
        format!(
            "{} sent something that is not JSON: {error}",
            backend.name()
        )
    })?;
    let mut hits = parse(backend, &json);
    hits.truncate(query.count);
    Ok(hits)
}

/// A request header: its name and value.
type Header<'value> = (&'static str, &'value str);

fn send(
    agent: &Agent,
    backend: Backend,
    url: &str,
    key: &str,
    query: &Query<'_>,
    timeout: Duration,
) -> Result<String, String> {
    let count = query.count.to_string();
    let get = |url: &str| {
        agent
            .get(url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("accept", "application/json")
    };
    let post = |headers: &[Header<'_>], body: Value| {
        let mut request = agent
            .post(url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("accept", "application/json")
            .header("content-type", "application/json");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.send(body.to_string())
    };
    let bearer = format!("Bearer {key}");
    let respond = if query.with_content {
        "markdown"
    } else {
        "no-content"
    };
    let response = match backend {
        Backend::Brave => get(url)
            .header("x-subscription-token", key)
            .query("q", query.text)
            .query("count", &count)
            .call(),
        Backend::Searxng => get(&format!("{}/search", url.trim_end_matches('/')))
            .query("q", query.text)
            .query("format", "json")
            .call(),
        Backend::Tavily => post(&[("authorization", &bearer)], tavily_body(query)),
        Backend::Exa => post(&[("x-api-key", key)], exa_body(query)),
        Backend::Parallel => post(&[("x-api-key", key)], parallel_body(query)),
        Backend::Jina => post(
            &[("authorization", &bearer), ("x-respond-with", respond)],
            json!({"q": query.text, "num": query.count}),
        ),
    };
    let response =
        response.map_err(|error| format!("{} search failed: {error}", backend.name()))?;
    answer(response, backend)
}

fn answer(response: ureq::http::Response<ureq::Body>, backend: Backend) -> Result<String, String> {
    let status = response.status().as_u16();
    let text = response
        .into_body()
        .read_to_string()
        .map_err(|error| format!("{} search failed: {error}", backend.name()))?;
    if status >= 400 {
        let hint = match status {
            401 | 403 => "; check the API key",
            429 => "; the plan's limit is reached",
            _ => "",
        };
        let short: String = text.chars().take(300).collect();
        return Err(format!(
            "{} search: HTTP {status}{hint}: {short}",
            backend.name()
        ));
    }
    Ok(text)
}

fn tavily_body(query: &Query<'_>) -> Value {
    let mut body =
        json!({"query": query.text, "max_results": query.count, "search_depth": "basic"});
    if query.with_content {
        body["include_raw_content"] = json!("markdown");
    }
    body
}

fn exa_body(query: &Query<'_>) -> Value {
    let mut contents = json!({"highlights": true});
    if query.with_content {
        contents["text"] = json!({"maxCharacters": 20_000});
    }
    json!({"query": query.text, "numResults": query.count, "type": "auto", "contents": contents})
}

fn parallel_body(query: &Query<'_>) -> Value {
    json!({
        "objective": query.text,
        "search_queries": [query.text],
        "mode": "fast",
        "advanced_settings": {"max_results": query.count},
    })
}

/// Field names per backend: title, URL, snippet, date, page text.
fn fields(backend: Backend) -> (&'static str, [&'static str; 5]) {
    match backend {
        Backend::Brave => (
            "/web/results",
            ["title", "url", "description", "page_age", ""],
        ),
        Backend::Tavily => (
            "/results",
            ["title", "url", "content", "published_date", "raw_content"],
        ),
        Backend::Exa => (
            "/results",
            ["title", "url", "highlights", "publishedDate", "text"],
        ),
        Backend::Searxng => ("/results", ["title", "url", "content", "publishedDate", ""]),
        Backend::Jina => ("/data", ["title", "url", "description", "date", "content"]),
        Backend::Parallel => (
            "/results",
            ["title", "url", "excerpts", "publish_date", "excerpts"],
        ),
    }
}

pub fn parse(backend: Backend, json: &Value) -> Vec<Hit> {
    let (list, [title, url, snippet, date, content]) = fields(backend);
    let Some(results) = json.pointer(list).and_then(Value::as_array) else {
        return Vec::new();
    };
    results
        .iter()
        .filter_map(|result| {
            let url = result[url].as_str()?.to_owned();
            let content = Some(text_of(&result[content]))
                .filter(|text| !content.is_empty() && !text.trim().is_empty());
            let mut snippet = plain(&text_of(&result[snippet]));
            if snippet.is_empty() && backend == Backend::Brave {
                snippet = plain(&text_of(&result["age"]));
            }
            Some(Hit {
                title: plain(result[title].as_str().unwrap_or_default()),
                url,
                snippet: shorten(&snippet, 400),
                date: day(result[date].as_str().unwrap_or_default()),
                content,
            })
        })
        .collect()
}

/// A string, or the strings of an array joined, as Exa and Parallel send passages.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

/// Snippet text without the `<strong>` marks some APIs add, on one line.
fn plain(text: &str) -> String {
    let joined: String = tokens(text)
        .filter_map(|token| match token {
            Token::Text(text) => Some(super::html::decode(text).into_owned()),
            _ => None,
        })
        .collect();
    joined.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let short: String = text.chars().take(limit).collect();
    format!("{}…", short.trim_end())
}

/// `2026-03-01T10:00:00Z` becomes `2026-03-01`; other dates stay as the API wrote them.
fn day(date: &str) -> String {
    let date = date.trim();
    let iso = date.len() >= 10
        && date.as_bytes()[4] == b'-'
        && date.as_bytes()[7] == b'-'
        && date[..4].bytes().all(|byte| byte.is_ascii_digit());
    if iso {
        date[..10].to_owned()
    } else {
        date.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_each_result_shape() {
        let brave = json!({"web": {"results": [{"title": "Rust", "url": "https://rust-lang.org",
            "description": "A <strong>language</strong> &amp; more", "page_age": "2026-01-02T03:04:05"}]}});
        let hit = &parse(Backend::Brave, &brave)[0];
        assert_eq!(
            (hit.snippet.as_str(), hit.date.as_str()),
            ("A language & more", "2026-01-02")
        );
        assert_eq!(hit.content, None);
        let exa = json!({"results": [{"title": "T", "url": "https://a.example", "highlights": ["one", "two"],
            "publishedDate": "2025-12-31T00:00:00.000Z", "text": "full page"}]});
        let hit = &parse(Backend::Exa, &exa)[0];
        assert_eq!(hit.snippet, "one two");
        assert_eq!(hit.content.as_deref(), Some("full page"));
        let parallel =
            json!({"results": [{"title": null, "url": "https://b.example", "excerpts": ["x"]}]});
        assert_eq!(parse(Backend::Parallel, &parallel)[0].title, "");
        assert_eq!(parse(Backend::Searxng, &json!({"error": "no"})), Vec::new());
    }

    #[test]
    fn names_round_trip_and_keys_are_named() {
        for backend in Backend::ALL {
            assert_eq!(Backend::parse(backend.name()), Some(backend));
        }
        assert_eq!(Backend::Searxng.key_variable(), None);
        assert_eq!(Backend::parse("Brave"), Some(Backend::Brave));
    }
}
