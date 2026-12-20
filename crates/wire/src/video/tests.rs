use std::sync::atomic::AtomicBool;

use serde_json::json;

use super::*;
use crate::fake_server::{Response, serve};

/// A tiny MP4: `ftyp`, then `mvhd` with 8000 ticks at 1000 a second and a 1280x720 `tkhd`.
fn mp4() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(16_u32.to_be_bytes());
    bytes.extend(b"ftypisom\0\0\0\0");
    bytes.extend(108_u32.to_be_bytes());
    bytes.extend(b"mvhd\0\0\0\0");
    bytes.extend([0; 8]);
    bytes.extend(1000_u32.to_be_bytes());
    bytes.extend(8000_u32.to_be_bytes());
    bytes.extend([0; 80]);
    bytes.extend(92_u32.to_be_bytes());
    bytes.extend(b"tkhd");
    bytes.extend([0; 76]);
    bytes.extend((1280_u32 << 16).to_be_bytes());
    bytes.extend((720_u32 << 16).to_be_bytes());
    bytes
}

fn backend(api: MediaApi, base_url: &str) -> VideoBackend {
    VideoBackend {
        api,
        base_url: base_url.to_owned(),
        api_key: Some("secret".into()),
        model: "maker/clip".into(),
        size: None,
        seconds: None,
        max_wait: Duration::from_secs(10),
        poll_every: Duration::from_millis(10),
        price: None,
    }
}

fn request(input: Option<&InputImage>) -> VideoRequest<'_> {
    VideoRequest {
        prompt: "a fox runs",
        seconds: Some(8),
        size: Some(Size {
            width: 720,
            height: 1280,
        }),
        input,
    }
}

fn run(backend: &VideoBackend, cancel_when_running: bool) -> (Result<Video, String>, Vec<String>) {
    let cancel = AtomicBool::new(false);
    let mut heard = Vec::new();
    let result = Client::new().generate_video(backend, &request(None), &cancel, &mut |text| {
        heard.push(text.to_owned());
        if cancel_when_running && text != "starting" {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    (result, heard)
}

#[test]
fn openrouter_job_is_polled_then_downloaded() {
    let (address, server) = serve(vec![
        Response::json(202, &json!({"id": "job1", "status": "pending"})),
        Response::json(
            200,
            &json!({"id": "job1", "status": "in_progress", "status_detail": "generating", "progress": 40}),
        ),
        Response::json(
            200,
            &json!({"id": "job1", "status": "completed", "usage": {"cost": 0.25}}),
        ),
        Response::new(200, "video/mp4", mp4()),
    ]);
    let image = InputImage {
        media_type: "image/png",
        bytes: b"png".to_vec(),
    };
    let cancel = AtomicBool::new(false);
    let mut heard = Vec::new();
    let video = Client::new()
        .generate_video(
            &backend(MediaApi::OpenRouter, &address),
            &request(Some(&image)),
            &cancel,
            &mut |text| {
                heard.push(text.to_owned());
            },
        )
        .unwrap();
    let seen = server.join().unwrap();
    assert_eq!(seen[0].request_line, "POST /videos HTTP/1.1");
    let body = seen[0].json();
    assert_eq!(body["duration"], 8);
    assert_eq!(body["size"], "720x1280");
    assert_eq!(body["frame_images"][0]["frame_type"], "first_frame");
    assert_eq!(
        body["frame_images"][0]["image_url"]["url"],
        "data:image/png;base64,cG5n"
    );
    assert_eq!(seen[1].request_line, "GET /videos/job1 HTTP/1.1");
    assert_eq!(
        seen[3].request_line,
        "GET /videos/job1/content?index=0 HTTP/1.1"
    );
    assert!(
        seen[3]
            .headers
            .contains(&"authorization: bearer secret".to_owned())
    );
    assert_eq!(
        heard,
        ["starting", "pending", "generating 40%", "downloading"]
    );
    assert_eq!(video.cost, Some(0.25));
    let facts = mp4_facts(&video.bytes).unwrap();
    assert_eq!(facts.seconds, Some(8.0));
    assert_eq!((facts.width, facts.height), (Some(1280), Some(720)));
}

#[test]
fn gemini_runs_a_background_interaction() {
    let video = STANDARD.encode(mp4());
    let (address, server) = serve(vec![
        Response::json(200, &json!({"id": "turn1", "status": "in_progress"})),
        Response::json(
            200,
            &json!({"id": "turn1", "status": "completed", "steps": [
                {"type": "model_output", "content": [{"type": "video", "mime_type": "video/mp4", "data": video}]}
            ]}),
        ),
    ]);
    let (result, _) = run(&backend(MediaApi::Gemini, &address), false);
    let seen = server.join().unwrap();
    assert_eq!(seen[0].request_line, "POST /interactions HTTP/1.1");
    assert!(
        seen[0]
            .headers
            .contains(&"x-goog-api-key: secret".to_owned())
    );
    let body = seen[0].json();
    assert_eq!(body["background"], true);
    assert_eq!(body["input"][0]["text"], "a fox runs");
    assert_eq!(body["response_format"]["duration"], "8s");
    assert_eq!(body["response_format"]["aspect_ratio"], "9:16");
    assert_eq!(body["response_format"]["resolution"], "720p");
    assert_eq!(seen[1].request_line, "GET /interactions/turn1 HTTP/1.1");
    assert_eq!(result.unwrap().bytes, mp4());
}

#[test]
fn escape_cancels_the_gemini_job() {
    let (address, server) = serve(vec![
        Response::json(200, &json!({"id": "turn1", "status": "in_progress"})),
        Response::json(200, &json!({"id": "turn1", "status": "cancelled"})),
    ]);
    let (result, _) = run(&backend(MediaApi::Gemini, &address), true);
    let seen = server.join().unwrap();
    assert_eq!(
        seen[1].request_line,
        "POST /interactions/turn1/cancel HTTP/1.1"
    );
    assert_eq!(result.unwrap_err(), "cancelled; nothing was saved");
}

#[test]
fn waiting_stops_at_max_wait() {
    let (address, server) = serve(vec![Response::json(
        202,
        &json!({"id": "job1", "status": "pending"}),
    )]);
    let mut slow = backend(MediaApi::OpenRouter, &address);
    slow.max_wait = Duration::from_millis(30);
    slow.poll_every = Duration::from_secs(5);
    let started = Instant::now();
    let (result, _) = run(&slow, false);
    server.join().unwrap();
    assert!(result.unwrap_err().starts_with("gave up waiting"));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_failed_job_says_why() {
    let (address, server) = serve(vec![
        Response::json(202, &json!({"id": "job1", "status": "pending"})),
        Response::json(
            200,
            &json!({"id": "job1", "status": "failed", "error": "content policy"}),
        ),
    ]);
    let (result, _) = run(&backend(MediaApi::OpenRouter, &address), false);
    server.join().unwrap();
    assert_eq!(
        result.unwrap_err(),
        "openrouter: the video failed: content policy"
    );
}

#[test]
fn a_refused_start_names_the_provider() {
    let (address, server) = serve(vec![Response::json(
        400,
        &json!({"error": {"message": "duration 9 not supported"}}),
    )]);
    let (result, _) = run(&backend(MediaApi::OpenRouter, &address), false);
    server.join().unwrap();
    assert_eq!(
        result.unwrap_err(),
        "openrouter answered 400: duration 9 not supported"
    );
}

#[test]
fn not_an_mp4_has_no_facts() {
    assert_eq!(mp4_facts(b"<html>nope</html>"), None);
}
