use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;

use serde_json::json;
use wick_wire::MediaApi;

use super::*;
use crate::{Media, approval_note};

/// The start of an MP4: `ftyp`, then `mvhd` with 4000 ticks at 1000 a second.
fn mp4() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(16_u32.to_be_bytes());
    bytes.extend(b"ftypisom\0\0\0\0");
    bytes.extend(108_u32.to_be_bytes());
    bytes.extend(b"mvhd\0\0\0\0");
    bytes.extend([0; 8]);
    bytes.extend(1000_u32.to_be_bytes());
    bytes.extend(4000_u32.to_be_bytes());
    bytes.extend([0; 80]);
    bytes
}

/// An `OpenRouter` stand-in: answers each request in turn and hands back the request lines.
fn fake_openrouter(answers: Vec<Vec<u8>>) -> (String, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        answers
            .into_iter()
            .map(|answer| {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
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
                let mut stream = stream;
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    answer.len()
                )
                .unwrap();
                stream.write_all(&answer).unwrap();
                request_line.trim().to_owned()
            })
            .collect()
    });
    (address, server)
}

fn job_answers(video: Vec<u8>) -> Vec<Vec<u8>> {
    vec![
        json!({"id": "job1", "status": "pending"})
            .to_string()
            .into_bytes(),
        json!({"id": "job1", "status": "completed", "usage": {"cost": 0.4}})
            .to_string()
            .into_bytes(),
        video,
    ]
}

fn backend(base_url: &str) -> VideoBackend {
    VideoBackend {
        api: MediaApi::OpenRouter,
        base_url: base_url.to_owned(),
        api_key: Some("secret".into()),
        model: "google/veo-3.1".into(),
        size: None,
        seconds: Some(8),
        max_wait: Duration::from_secs(10),
        poll_every: Duration::from_millis(10),
        price: Some(0.4),
    }
}

fn setup(base_url: &str) -> (tempfile::TempDir, ToolContext) {
    let directory = tempfile::tempdir().unwrap();
    let media = Media {
        video: Some(Arc::new(backend(base_url))),
        ..Media::default()
    };
    let context = ToolContext::new(directory.path().to_path_buf(), directory.path().join(".s"))
        .with_media(
            Arc::new(OnceLock::from(media)),
            directory.path().join(".blobs"),
        );
    (directory, context)
}

#[test]
fn saves_the_video_as_mp4_in_the_project() {
    let (address, server) = fake_openrouter(job_answers(mp4()));
    let (_directory, context) = setup(&address);
    let output = run(
        &json!({"prompt": "a fox runs", "path": "clips/fox.mov"}),
        &context,
    );
    let requests = server.join().unwrap();
    assert!(!output.is_error, "{}", output.text);
    assert_eq!(
        output.text,
        "created clips/fox.mp4 (4.0 s, 1 KB, openrouter/google/veo-3.1, $0.40)"
    );
    assert_eq!(
        std::fs::read(context.root.join("clips/fox.mp4")).unwrap(),
        mp4()
    );
    assert_eq!(requests[2], "GET /videos/job1/content?index=0 HTTP/1.1");
    assert_eq!(*context.progress.lock().unwrap(), "");
    assert_eq!(output.images, []);
}

#[test]
fn refuses_what_is_not_a_video() {
    let (address, server) = fake_openrouter(job_answers(b"<html>".to_vec()));
    let (_directory, context) = setup(&address);
    let output = run(&json!({"prompt": "a fox", "path": "fox.mp4"}), &context);
    server.join().unwrap();
    assert!(output.is_error);
    assert!(output.text.contains("not an MP4"), "{}", output.text);
    assert!(!context.root.join("fox.mp4").exists());
}

#[test]
fn keeps_videos_inside_the_project() {
    let (_directory, context) = setup("http://127.0.0.1:9");
    let output = run(&json!({"prompt": "a fox", "path": "../fox.mp4"}), &context);
    assert!(
        output.text.contains("outside the project"),
        "{}",
        output.text
    );
    let output = run(
        &json!({"prompt": "a fox", "path": "fox.mp4", "seconds": 600}),
        &context,
    );
    assert_eq!(output.text, "seconds goes from 1 to 60");
}

#[test]
fn says_where_to_look_without_a_backend() {
    let directory = tempfile::tempdir().unwrap();
    let context = ToolContext::new(directory.path().to_path_buf(), directory.path().join(".s"));
    let output = run(&json!({"prompt": "a fox", "path": "fox.mp4"}), &context);
    assert_eq!(
        output.text,
        "no backend that makes videos; /status says why"
    );
}

#[test]
fn escape_stops_the_wait() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (_directory, context) = setup(&format!("http://{}", listener.local_addr().unwrap()));
    context.cancel.store(true, Ordering::Relaxed);
    let output = run(&json!({"prompt": "a fox", "path": "fox.mp4"}), &context);
    assert_eq!(output.text, "cancelled; nothing was saved");
}

#[test]
fn approval_names_the_model_and_the_price() {
    let (_directory, context) = setup("http://127.0.0.1:9");
    let note = approval_note(NAME, &json!({"seconds": 5}), &context);
    assert_eq!(
        note.unwrap(),
        "openrouter/google/veo-3.1 · $0.40/s, about $2.00"
    );
    let default = approval_note(NAME, &json!({}), &context);
    assert_eq!(
        default.unwrap(),
        "openrouter/google/veo-3.1 · $0.40/s, about $3.20"
    );
    assert_eq!(approval_note("write", &json!({}), &context), None);
    let offered: Vec<String> = context
        .media
        .get()
        .unwrap()
        .specs()
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    assert_eq!(offered, [NAME]);
}
