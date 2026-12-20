use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread::JoinHandle;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;
use wick_wire::MediaApi;

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x04\0\0\0\x03\0rest";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0jpeg";

/// A Draw Things stand-in that answers one request with `image` and hands back the body.
fn fake_drawthings(image: &'static [u8]) -> (String, JoinHandle<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if line == "\r\n" {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let answer = json!({"images": [STANDARD.encode(image)]}).to_string();
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
            answer.len()
        )
        .unwrap();
        serde_json::from_slice(&body).unwrap()
    });
    (address, server)
}

fn setup(base_url: &str) -> (tempfile::TempDir, ToolContext) {
    let directory = tempfile::tempdir().unwrap();
    let backend = ImageBackend {
        api: MediaApi::DrawThings,
        base_url: base_url.to_owned(),
        api_key: None,
        model: None,
        size: Size::DEFAULT,
        strength: Some(0.9),
        timeout: Duration::from_secs(5),
        price: None,
    };
    let context = ToolContext::new(
        directory.path().to_path_buf(),
        directory.path().join(".spill"),
    )
    .with_media(media_with(backend), directory.path().join(".blobs"));
    (directory, context)
}

#[test]
fn saves_the_image_in_the_project_and_returns_it() {
    let (address, server) = fake_drawthings(PNG);
    let (directory, context) = setup(&address);
    let output = run(
        &json!({"prompt": "a fox", "path": "art/fox.png", "size": "512x512"}),
        &context,
    );
    assert!(!output.is_error, "{}", output.text);
    assert_eq!(
        output.text,
        "created art/fox.png (1024x768, 1 KB, drawthings)"
    );
    let saved = directory.path().join("art/fox.png");
    assert_eq!(std::fs::read(&saved).unwrap(), PNG);
    let [ContentBlock::Image { media_type, data }] = output.images.as_slice() else {
        panic!("one image for the model: {:?}", output.images);
    };
    assert_eq!(media_type, "image/png");
    let copy = directory.path().join(".blobs").join(&data.0);
    assert_eq!(std::fs::read(copy).unwrap(), PNG);
    assert_eq!(server.join().unwrap()["width"], 512);
}

#[test]
fn edits_a_project_image() {
    let (address, server) = fake_drawthings(PNG);
    let (directory, context) = setup(&address);
    std::fs::write(directory.path().join("in.png"), PNG).unwrap();
    let arguments =
        json!({"prompt": "make it blue", "path": "out.png", "input_images": ["in.png"]});
    let output = run(&arguments, &context);
    assert!(!output.is_error, "{}", output.text);
    let body = server.join().unwrap();
    assert_eq!(body["init_images"][0], STANDARD.encode(PNG));
    assert_eq!(body["strength"], 0.9);
}

#[test]
fn keeps_the_real_format_in_the_extension() {
    let (address, server) = fake_drawthings(JPEG);
    let (directory, context) = setup(&address);
    let output = run(&json!({"prompt": "a fox", "path": "fox.png"}), &context);
    server.join().unwrap();
    assert!(output.text.contains("created fox.jpg"), "{}", output.text);
    assert!(output.text.contains("saved as .jpg"));
    assert!(directory.path().join("fox.jpg").exists());
}

#[test]
fn refuses_paths_outside_the_project_and_inputs_that_are_not_images() {
    let (_directory, context) = setup("http://127.0.0.1:9");
    for path in ["../fox.png", "/tmp/fox.png", "art/../../fox.png"] {
        let output = run(&json!({"prompt": "a fox", "path": path}), &context);
        assert!(output.is_error);
        assert!(
            output.text.contains("outside the project"),
            "{}",
            output.text
        );
    }
    std::fs::write(context.root.join(".env"), "KEY=secret").unwrap();
    let output = run(
        &json!({"prompt": "a fox", "path": "fox.png", "input_images": [".env"]}),
        &context,
    );
    assert_eq!(output.text, ".env is not a PNG, JPEG, WebP or GIF image");
}

#[test]
fn says_how_to_set_it_up_when_there_is_no_backend() {
    let directory = tempfile::tempdir().unwrap();
    let context = ToolContext::new(directory.path().to_path_buf(), directory.path().join(".s"));
    let output = run(&json!({"prompt": "a fox", "path": "fox.png"}), &context);
    assert_eq!(
        output.text,
        "no backend that makes images; /status says why"
    );
}

#[test]
fn stops_waiting_when_cancelled() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (_directory, context) = setup(&format!("http://{}", listener.local_addr().unwrap()));
    context.cancel.store(true, Ordering::Relaxed);
    let output = run(&json!({"prompt": "a fox", "path": "fox.png"}), &context);
    assert_eq!(output.text, "cancelled; nothing was saved");
    assert!(!context.root.join("fox.png").exists());
}

fn media_with(backend: ImageBackend) -> Arc<std::sync::OnceLock<crate::Media>> {
    let media = crate::Media {
        image: Some(Arc::new(backend)),
        ..crate::Media::default()
    };
    Arc::new(std::sync::OnceLock::from(media))
}
