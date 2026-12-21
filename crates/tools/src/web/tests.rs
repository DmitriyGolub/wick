use std::fmt::Write as _;
use std::io::Write;
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::*;
use crate::{ToolContext, run};
use wick_wire::fake_server::{Response, Seen, routes};

struct Server {
    url: String,
    requests: Arc<Mutex<Vec<Seen>>>,
}

fn reply(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Response {
    headers.iter().fold(
        Response::new(status, "text/plain", body.to_vec()),
        |answer, (name, value)| answer.with_header(name, value),
    )
}

fn html(body: &str) -> Response {
    Response::new(200, "text/html; charset=utf-8", body)
}

/// A local HTTP server that answers each path with a fixed response and logs every request.
fn serve(paths: Vec<(&'static str, Response)>) -> Server {
    let (url, requests) = routes(paths);
    Server { url, requests }
}

fn context(settings: WebSettings) -> (tempfile::TempDir, ToolContext) {
    let directory = tempfile::tempdir().unwrap();
    let context = ToolContext::new(
        directory.path().to_path_buf(),
        directory.path().join("spill"),
    )
    .with_web(Arc::new(Web::new(settings)));
    (directory, context)
}

fn local() -> WebSettings {
    WebSettings {
        fetch: true,
        allow_private: true,
        search: None,
    }
}

const ARTICLE: &str = "<html><head><title>Guide</title></head><body><nav>Menu</nav><main>\
    <h1>Guide</h1><h2>Install</h2><p>Download the binary from the releases page.</p>\
    <h2>Cache</h2><p>The cache keeps pages for fifteen minutes; set cache_size to change it.</p>\
    <h2>License</h2><p>Apache.</p></main></body></html>";

#[test]
fn fetches_html_as_markdown_once_per_session() {
    let server = serve(vec![("/guide", html(ARTICLE))]);
    let (_directory, context) = context(local());
    let url = format!("{}/guide", server.url);
    let first = run("web_fetch", &json!({"url": url}), &context);
    assert!(!first.is_error, "{}", first.text);
    assert!(
        first
            .text
            .starts_with(&format!("<web-content source=\"{url}\" title=\"Guide\">"))
    );
    assert!(first.text.contains("## Install\n\nDownload the binary"));
    assert!(!first.text.contains("Menu"));
    let second = run("web_fetch", &json!({"url": url}), &context);
    assert_eq!(first, second);
    assert_eq!(server.requests.lock().unwrap().len(), 1);
    assert!(
        server.requests.lock().unwrap()[0]
            .headers
            .iter()
            .any(|header| header.starts_with("accept-encoding:") && header.contains("gzip"))
    );
}

#[test]
fn returns_only_passages_about_the_query() {
    let server = serve(vec![("/guide", html(ARTICLE))]);
    let (_directory, context) = context(local());
    let output = run(
        "web_fetch",
        &json!({"url": format!("{}/guide", server.url), "query": "cache size"}),
        &context,
    );
    assert!(output.text.contains("fifteen minutes"), "{}", output.text);
    assert!(!output.text.contains("Download") && !output.text.contains("Apache"));
}

#[test]
fn refuses_private_addresses_unless_allowed() {
    let server = serve(vec![("/guide", html(ARTICLE))]);
    let (_directory, context) = context(WebSettings {
        allow_private: false,
        ..local()
    });
    let output = run(
        "web_fetch",
        &json!({"url": format!("{}/guide", server.url)}),
        &context,
    );
    assert!(
        output.is_error && output.text.contains("private"),
        "{}",
        output.text
    );
    assert!(server.requests.lock().unwrap().is_empty());
    let file = run("web_fetch", &json!({"url": "file:///etc/passwd"}), &context);
    assert!(file.is_error && file.text.contains("only http"));
}

#[test]
fn follows_redirects_on_the_same_site_only() {
    let port_free = serve(vec![]);
    let away = format!("{}/x", port_free.url.replace("127.0.0.1", "localhost"));
    let server = serve(vec![
        ("/old", reply(301, &[("location", "/guide")], b"")),
        ("/away", reply(302, &[("location", &away)], b"")),
        ("/guide", html(ARTICLE)),
    ]);
    let (_directory, context) = context(local());
    let moved = run(
        "web_fetch",
        &json!({"url": format!("{}/old", server.url)}),
        &context,
    );
    assert!(moved.text.contains("Download the binary"), "{}", moved.text);
    let other = run(
        "web_fetch",
        &json!({"url": format!("{}/away", server.url)}),
        &context,
    );
    assert!(other.text.contains("redirects to another site") && other.text.contains(&away));
}

#[test]
fn reads_gzip_text_json_and_markdown_files_and_refuses_pdf() {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"plain words").unwrap();
    let gzip = encoder.finish().unwrap();
    let server = serve(vec![
        (
            "/gzip",
            reply(
                200,
                &[("content-type", "text/plain"), ("content-encoding", "gzip")],
                &gzip,
            ),
        ),
        (
            "/json",
            reply(200, &[("content-type", "application/json")], b"{\"a\":1}"),
        ),
        (
            "/pdf",
            reply(200, &[("content-type", "application/pdf")], b"%PDF-1.7"),
        ),
        (
            "/png",
            reply(200, &[("content-type", "image/png")], b"\x89PNG\0"),
        ),
        (
            "/docs/scene.Graphics.html.md",
            reply(
                200,
                &[("content-type", "binary/octet-stream")],
                b"# Graphics",
            ),
        ),
        (
            "/blob",
            reply(
                200,
                &[("content-type", "application/octet-stream")],
                b"# Not named",
            ),
        ),
    ]);
    let (_directory, context) = context(local());
    let fetch = |path: &str| {
        run(
            "web_fetch",
            &json!({"url": format!("{}{path}", server.url)}),
            &context,
        )
    };
    assert!(fetch("/gzip").text.contains("\nplain words\n"));
    assert!(fetch("/json").text.contains("{\"a\":1}"));
    assert!(fetch("/pdf").text.contains("not supported yet"));
    assert!(fetch("/png").is_error);
    assert!(
        fetch("/docs/scene.Graphics.html.md")
            .text
            .contains("\n# Graphics\n")
    );
    assert!(fetch("/blob").is_error);
}

#[test]
fn cuts_long_pages_and_spills_the_whole_text() {
    let mut paragraphs = String::new();
    for index in 0..3000 {
        let _ = write!(paragraphs, "<p>Paragraph number {index}.</p>");
    }
    let server = serve(vec![("/long", html(&paragraphs))]);
    let (_directory, context) = context(local());
    let output = run(
        "web_fetch",
        &json!({"url": format!("{}/long", server.url)}),
        &context,
    );
    assert!(
        output.text.contains("Paragraph number 0.")
            && output.text.contains("Paragraph number 2999.")
    );
    let path = output
        .text
        .split("full output in ")
        .nth(1)
        .unwrap()
        .split(',')
        .next()
        .unwrap();
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .contains("Paragraph number 1500.")
    );
}

#[test]
fn caps_downloads_at_five_megabytes() {
    let big = vec![b'a'; 6 * 1024 * 1024];
    let server = serve(vec![(
        "/big",
        reply(200, &[("content-type", "text/plain")], &big),
    )]);
    let (_directory, context) = context(local());
    let output = run(
        "web_fetch",
        &json!({"url": format!("{}/big", server.url)}),
        &context,
    );
    assert!(
        output.text.contains("larger than 5 MB"),
        "{}",
        &output.text[output.text.len() - 200..]
    );
}

#[test]
fn searches_and_reads_the_top_results_in_one_call() {
    let pages = serve(vec![
        (
            "/one",
            html(
                "<main><h2>Setup</h2><p>Install it.</p><h2>Tuning</h2><p>Raise the cache size for speed.</p></main>",
            ),
        ),
        ("/two", html("<p>Nothing related here at all.</p>")),
    ]);
    let results = json!({"results": [
        {"title": "One", "url": format!("{}/one", pages.url), "content": "first <b>hit</b>", "publishedDate": "2026-05-01T00:00:00"},
        {"title": "Two", "url": format!("{}/two", pages.url), "content": "second"},
        {"title": "Gone", "url": format!("{}/gone", pages.url), "content": "third"},
    ]});
    let api = serve(vec![(
        "/search",
        reply(
            200,
            &[("content-type", "application/json")],
            results.to_string().as_bytes(),
        ),
    )]);
    let (_directory, context) = context(WebSettings {
        search: Some(SearchSettings {
            backend: Backend::Searxng,
            key: None,
            url: Some(api.url.clone()),
        }),
        ..local()
    });
    assert_eq!(context.web.specs().len(), 2);
    let output = run(
        "web_search",
        &json!({"query": "cache size", "read": 3}),
        &context,
    );
    assert!(
        output.text.contains("1. One\n") && output.text.contains("2026-05-01 · first hit"),
        "{}",
        output.text
    );
    assert!(
        output.text.contains("Raise the cache size") && !output.text.contains("Install it"),
        "{}",
        output.text
    );
    assert!(output.text.contains("could not read") && output.text.contains("/gone"));
    assert!(
        api.requests.lock().unwrap()[0]
            .request_line
            .contains("format=json")
    );
}

#[test]
fn offers_search_only_when_configured() {
    let names = |settings: WebSettings| {
        Web::new(settings)
            .specs()
            .into_iter()
            .map(|spec| spec.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(local()), ["web_fetch"]);
    assert_eq!(names(WebSettings::default()), Vec::<String>::new());
}
