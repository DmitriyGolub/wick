use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::*;
use crate::{ToolContext, run};

struct Server {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

fn reply(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    head.push_str("\r\n");
    let mut bytes = head.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

fn html(body: &str) -> Vec<u8> {
    reply(
        "200 OK",
        &[("content-type", "text/html; charset=utf-8")],
        body.as_bytes(),
    )
}

/// A local HTTP server that answers each path with a fixed response and logs every request.
fn serve(routes: Vec<(&'static str, Vec<u8>)>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&requests);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            while reader.read_line(&mut request).is_ok_and(|read| read > 2) {}
            let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
            let path = path.split('?').next().unwrap_or("/").to_owned();
            log.lock().unwrap().push(request.clone());
            let response = routes.iter().find(|(route, _)| *route == path).map_or_else(
                || reply("404 Not Found", &[], b"missing"),
                |(_, response)| response.clone(),
            );
            let _ = stream.write_all(&response);
        }
    });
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
            .to_lowercase()
            .contains("accept-encoding: gzip")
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
        ("/old", reply("301 Moved", &[("location", "/guide")], b"")),
        ("/away", reply("302 Found", &[("location", &away)], b"")),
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
fn reads_gzip_text_json_and_refuses_pdf() {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"plain words").unwrap();
    let gzip = encoder.finish().unwrap();
    let server = serve(vec![
        (
            "/gzip",
            reply(
                "200 OK",
                &[("content-type", "text/plain"), ("content-encoding", "gzip")],
                &gzip,
            ),
        ),
        (
            "/json",
            reply(
                "200 OK",
                &[("content-type", "application/json")],
                b"{\"a\":1}",
            ),
        ),
        (
            "/pdf",
            reply(
                "200 OK",
                &[("content-type", "application/pdf")],
                b"%PDF-1.7",
            ),
        ),
        (
            "/png",
            reply("200 OK", &[("content-type", "image/png")], b"\x89PNG\0"),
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
        reply("200 OK", &[("content-type", "text/plain")], &big),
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
            "200 OK",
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
    assert!(api.requests.lock().unwrap()[0].contains("format=json"));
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
