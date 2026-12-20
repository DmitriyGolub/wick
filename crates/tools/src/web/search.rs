use std::fmt::Write;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::backends::{self, Hit, Query};
use super::fetch::{Loaded, load};
use super::{MARKER, Readable, Web, address, rank, wrap};
use crate::{ToolContext, ToolOutput};

const DEFAULT_COUNT: u64 = 5;
const MAX_COUNT: u64 = 10;
const MAX_READ: u64 = 5;
/// Characters of passages returned across all pages read.
const READ_BUDGET: usize = 8_000;
/// One slow site must not hold up the others for long.
const PAGE_TIMEOUT: Duration = Duration::from_secs(10);

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let web = &context.web;
    let Some(settings) = &web.settings.search else {
        return ToolOutput::error("web search is not set up; set search under [web] in the config");
    };
    let Some(text) = arguments["query"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    else {
        return ToolOutput::error("query is required");
    };
    let count = arguments["count"]
        .as_u64()
        .unwrap_or(DEFAULT_COUNT)
        .clamp(1, MAX_COUNT);
    let read = arguments["read"]
        .as_u64()
        .unwrap_or(0)
        .min(MAX_READ)
        .min(count);
    let query = Query {
        text,
        count: usize::try_from(count).unwrap_or(5),
        with_content: read > 0,
    };
    let timeout = Duration::from_secs(context.limits.web_timeout_secs);
    let hits = match backends::search(web.apis(), settings, &query, timeout) {
        Ok(hits) => hits,
        Err(error) => return ToolOutput::error(error),
    };
    if hits.is_empty() {
        return ToolOutput::ok(format!("no results for \"{text}\""));
    }
    let mut output = list(&hits, text);
    let read = usize::try_from(read).unwrap_or(0).min(hits.len());
    if read > 0 {
        output.push_str("\n\n");
        output.push_str(&read_top(web, &hits[..read], text));
    }
    ToolOutput::ok(output)
}

fn list(hits: &[Hit], query: &str) -> String {
    let mut text = format!(
        "<{MARKER} source=\"search: {}\">\n",
        query.replace('"', "'")
    );
    for (index, hit) in hits.iter().enumerate() {
        let title = if hit.title.is_empty() {
            &hit.url
        } else {
            &hit.title
        };
        let _ = write!(text, "{}. {title}\n   {}\n", index + 1, hit.url);
        let details: Vec<&str> = [hit.date.as_str(), hit.snippet.as_str()]
            .into_iter()
            .filter(|detail| !detail.is_empty())
            .collect();
        if !details.is_empty() {
            let _ = writeln!(text, "   {}", details.join(" · "));
        }
    }
    let _ = write!(text, "</{MARKER}>");
    text
}

/// Reads the pages in parallel, then keeps the passages that best answer the query across all
/// of them.
fn read_top(web: &Web, hits: &[Hit], query: &str) -> String {
    let pages: Vec<Result<Arc<Readable>, String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = hits
            .iter()
            .map(|hit| scope.spawn(move || page_for(web, hit)))
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err("the reader thread failed".into()))
            })
            .collect()
    });
    let mut pool = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        if let Ok(page) = page {
            pool.extend(rank::passages(&page.text, index));
        }
    }
    let chosen = rank::best(&pool, query, READ_BUDGET);
    let mut sections = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        match page {
            Ok(page) => {
                let own: Vec<_> = chosen
                    .iter()
                    .filter(|passage| passage.page == index)
                    .cloned()
                    .collect();
                if !own.is_empty() {
                    sections.push(wrap(page, &rank::render(&own, READ_BUDGET)));
                }
            }
            Err(error) => sections.push(format!("could not read {}: {error}", hits[index].url)),
        }
    }
    if sections.is_empty() {
        return "the pages read have no passage about the query".into();
    }
    sections.join("\n\n")
}

fn page_for(web: &Web, hit: &Hit) -> Result<Arc<Readable>, String> {
    if let Some(content) = &hit.content {
        return Ok(Arc::new(Readable {
            url: hit.url.clone(),
            title: hit.title.clone(),
            text: content.clone(),
            truncated: false,
        }));
    }
    let address = address::parse(&address::raw_github(&hit.url))?;
    match load(web, &address, true, PAGE_TIMEOUT)? {
        Loaded::Page(page) => Ok(page),
        Loaded::Moved { to, .. } => Err(format!("moved to {to}")),
    }
}
