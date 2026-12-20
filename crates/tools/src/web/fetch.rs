use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::address::{self, Address};
use super::http::{self, Fetched};
use super::{Readable, Web, rank, readable, wrap};
use crate::{ToolContext, ToolOutput, shorten};

/// Characters of passages returned for a `query`.
const QUERY_BUDGET: usize = 6_000;
/// What a page without a matching passage shows instead.
const OPENING: usize = 2_000;

pub enum Loaded {
    Page(Arc<Readable>),
    Moved { from: String, to: String },
}

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let Some(url) = arguments["url"].as_str() else {
        return ToolOutput::error("url is required");
    };
    let query = arguments["query"]
        .as_str()
        .or_else(|| arguments["prompt"].as_str())
        .map(str::trim)
        .filter(|query| !query.is_empty());
    let address = match address::parse(url)
        .and_then(|address| address::parse(&address::raw_github(&address.url)))
    {
        Ok(address) => address,
        Err(error) => return ToolOutput::error(error),
    };
    let timeout = Duration::from_secs(context.limits.web_timeout_secs);
    let page = match load(&context.web, &address, false, timeout) {
        Ok(Loaded::Page(page)) => page,
        Ok(Loaded::Moved { from, to }) => {
            return ToolOutput::ok(format!(
                "{from} redirects to another site: {to}\nCall web_fetch with that URL to read it."
            ));
        }
        Err(error) => return ToolOutput::error(error),
    };
    if page.text.trim().is_empty() {
        return ToolOutput::ok(format!(
            "{} has no readable text; it may build its content with JavaScript",
            page.url
        ));
    }
    match query {
        Some(query) => focused(&page, query),
        None => whole(&page, context),
    }
}

/// The page from the session cache, or fetched and converted.
pub fn load(
    web: &Web,
    address: &Address,
    follow_other_sites: bool,
    timeout: Duration,
) -> Result<Loaded, String> {
    if let Some(page) = web.cached(&address.url) {
        return Ok(Loaded::Page(page));
    }
    let request = http::Request {
        address,
        timeout,
        follow_other_sites,
    };
    match http::get(web.pages(), &request, web.settings.allow_private)? {
        Fetched::Moved { from, to } => Ok(Loaded::Moved { from, to }),
        Fetched::Page(response) => {
            let page = Arc::new(readable(response)?);
            web.remember(&address.url, &page);
            Ok(Loaded::Page(page))
        }
    }
}

fn whole(page: &Readable, context: &ToolContext) -> ToolOutput {
    let limit = context.limits.web_output_chars;
    let text = shorten(&page.text, limit, "web", context);
    ToolOutput::ok(wrap(page, &text))
}

fn focused(page: &Readable, query: &str) -> ToolOutput {
    let passages = rank::passages(&page.text, 0);
    let chosen = rank::best(&passages, query, QUERY_BUDGET);
    if chosen.is_empty() {
        let opening: String = page.text.chars().take(OPENING).collect();
        return ToolOutput::ok(format!(
            "No passage of the page mentions \"{query}\"; its opening follows. Call web_fetch \
             without query for the whole page.\n{}",
            wrap(page, &opening)
        ));
    }
    let text = rank::render(&chosen, QUERY_BUDGET);
    ToolOutput::ok(format!(
        "{} of {} passages match \"{query}\" ({} of {} characters). Call web_fetch without query \
         for the whole page.\n{}",
        chosen.len(),
        passages.len(),
        text.len(),
        page.text.len(),
        wrap(page, &text)
    ))
}
