use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x02\0\0\0\x01\x80rest";

struct Seen {
    request_line: String,
    headers: Vec<String>,
    body: Value,
}

/// A server that reads one JSON request and answers with `status` and `answer`.
fn fake_server(status: u16, answer: Value) -> (String, JoinHandle<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let mut headers = Vec::new();
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            let lower = line.trim().to_lowercase();
            if let Some(value) = lower.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            headers.push(lower);
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let text = answer.to_string();
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        )
        .unwrap();
        Seen {
            request_line: request_line.trim().to_owned(),
            headers,
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
        }
    });
    (address, server)
}

fn backend(api: MediaApi, base_url: &str, model: Option<&str>) -> ImageBackend {
    ImageBackend {
        api,
        base_url: base_url.to_owned(),
        api_key: api.needs_key().then(|| "secret".to_owned()),
        model: model.map(str::to_owned),
        size: Size::DEFAULT,
        strength: None,
        timeout: Duration::from_secs(5),
        price: None,
    }
}

fn input() -> Vec<InputImage> {
    vec![InputImage {
        media_type: "image/png",
        bytes: PNG.to_vec(),
    }]
}

fn generate(backend: &ImageBackend, size: Size, inputs: &[InputImage]) -> Result<Vec<u8>, String> {
    Client::new().generate_image(
        backend,
        &ImageRequest {
            prompt: "a red fox",
            size,
            inputs,
        },
    )
}

#[test]
fn openai_generates_and_edits_with_json_bodies() {
    let (address, server) = fake_server(200, json!({"data": [{"b64_json": STANDARD.encode(PNG)}]}));
    let openai = backend(MediaApi::OpenAi, &format!("{address}/v1"), None);
    let size = Size::parse("1536x1024").unwrap();
    assert_eq!(generate(&openai, size, &[]).unwrap(), PNG);
    let seen = server.join().unwrap();
    assert_eq!(seen.request_line, "POST /v1/images/generations HTTP/1.1");
    assert!(
        seen.headers
            .contains(&"authorization: bearer secret".into())
    );
    assert_eq!(
        seen.body,
        json!({"model": "gpt-image-2.6-sunburst", "prompt": "a red fox", "size": "1536x1024", "n": 1})
    );

    let (address, server) = fake_server(200, json!({"data": [{"b64_json": STANDARD.encode(PNG)}]}));
    let openai = backend(MediaApi::OpenAi, &address, Some("gpt-image-2.5-flare"));
    generate(&openai, Size::DEFAULT, &input()).unwrap();
    let seen = server.join().unwrap();
    assert_eq!(seen.request_line, "POST /images/edits HTTP/1.1");
    let url = seen.body["images"][0]["image_url"].as_str().unwrap();
    assert!(url.starts_with("data:image/png;base64,iVBORw0KGgo"));
    assert_eq!(seen.body["model"], "gpt-image-2.5-flare");
}

#[test]
fn openrouter_sends_a_ratio_and_a_tier() {
    let data_url = format!("data:image/png;base64,{}", STANDARD.encode(PNG));
    let (address, server) =
        fake_server(200, json!({"created": 1, "data": [{"b64_json": data_url}]}));
    let openrouter = backend(
        MediaApi::OpenRouter,
        &address,
        Some("google/gemini-3.1-flash-image"),
    );
    let size = Size::parse("1920x1080").unwrap();
    assert_eq!(generate(&openrouter, size, &input()).unwrap(), PNG);
    let seen = server.join().unwrap();
    assert_eq!(seen.request_line, "POST /images HTTP/1.1");
    assert_eq!(seen.body["aspect_ratio"], "16:9");
    assert_eq!(seen.body["resolution"], "2K");
    assert_eq!(seen.body["input_references"][0]["type"], "image_url");
}

#[test]
fn openrouter_without_a_model_says_what_to_set() {
    let openrouter = backend(MediaApi::OpenRouter, "http://127.0.0.1:9", None);
    let error = generate(&openrouter, Size::DEFAULT, &[]).unwrap_err();
    assert!(error.contains("[images] model"), "{error}");
}

#[test]
fn gemini_uses_its_key_header_and_skips_thoughts() {
    let answer = json!({"candidates": [{"content": {"parts": [
        {"text": "drafting"},
        {"inlineData": {"mimeType": "image/png", "data": "AAAA"}, "thought": true},
        {"inlineData": {"mimeType": "image/png", "data": STANDARD.encode(PNG)}},
    ]}}]});
    let (address, server) = fake_server(200, answer);
    let gemini = backend(MediaApi::Gemini, &address, None);
    let size = Size::parse("768x1024").unwrap();
    assert_eq!(generate(&gemini, size, &input()).unwrap(), PNG);
    let seen = server.join().unwrap();
    assert_eq!(
        seen.request_line,
        "POST /models/gemini-3.1-flash-image:generateContent HTTP/1.1"
    );
    assert!(seen.headers.contains(&"x-goog-api-key: secret".into()));
    let config = &seen.body["generationConfig"];
    assert_eq!(config["responseModalities"], json!(["IMAGE"]));
    assert_eq!(config["imageConfig"]["aspectRatio"], "3:4");
    assert_eq!(config["imageConfig"]["imageSize"], "1K");
    let parts = &seen.body["contents"][0]["parts"];
    assert_eq!(parts[1]["inlineData"]["mimeType"], "image/png");
}

#[test]
fn gemini_refusal_is_reported() {
    let answer = json!({"promptFeedback": {"blockReason": "SAFETY"}});
    let error = decode(MediaApi::Gemini, &answer).unwrap_err();
    assert_eq!(error, "gemini returned no image: SAFETY");
}

#[test]
fn drawthings_txt2img_rounds_sides_and_uses_full_strength() {
    let (address, server) = fake_server(200, json!({"images": [STANDARD.encode(PNG)]}));
    let drawthings = backend(MediaApi::DrawThings, &address, None);
    let size = Size::parse("1000x700").unwrap();
    assert_eq!(generate(&drawthings, size, &[]).unwrap(), PNG);
    let seen = server.join().unwrap();
    assert_eq!(seen.request_line, "POST /sdapi/v1/txt2img HTTP/1.1");
    assert!(
        !seen
            .headers
            .iter()
            .any(|header| header.starts_with("authorization"))
    );
    assert_eq!(seen.body["width"], 1024);
    assert_eq!(seen.body["height"], 704);
    assert_eq!(seen.body["strength"], 1.0);
    assert!(seen.body.get("model").is_none());
    assert!(seen.body.get("init_images").is_none());
}

#[test]
fn drawthings_img2img_picks_strength_from_the_model() {
    let (address, server) = fake_server(200, json!({"images": [STANDARD.encode(PNG)]}));
    let mut drawthings = backend(MediaApi::DrawThings, &address, Some("z_image_turbo.ckpt"));
    generate(&drawthings, Size::DEFAULT, &input()).unwrap();
    let seen = server.join().unwrap();
    assert_eq!(seen.request_line, "POST /sdapi/v1/img2img HTTP/1.1");
    assert_eq!(seen.body["strength"], 0.8);
    assert_eq!(seen.body["model"], "z_image_turbo.ckpt");
    assert_eq!(seen.body["init_images"][0], STANDARD.encode(PNG));

    drawthings.model = Some("flux_2_klein_4b_q8p.ckpt".into());
    let call = build(
        &drawthings,
        &ImageRequest {
            prompt: "x",
            size: Size::DEFAULT,
            inputs: &input(),
        },
        strength_for("flux_2_klein_4b_q8p.ckpt"),
        7,
    )
    .unwrap();
    assert_eq!(call.body["strength"], 1.0);
    let two = [input(), input()].concat();
    let request = ImageRequest {
        prompt: "x",
        size: Size::DEFAULT,
        inputs: &two,
    };
    assert!(build(&drawthings, &request, 1.0, 7).is_err());
}

#[test]
fn errors_carry_the_providers_message() {
    let (address, server) = fake_server(401, json!({"error": {"message": "Incorrect API key"}}));
    let openai = backend(MediaApi::OpenAi, &address, None);
    let error = generate(&openai, Size::DEFAULT, &[]).unwrap_err();
    assert_eq!(error, "openai answered 401: Incorrect API key");
    server.join().unwrap();
}

#[test]
fn finds_drawthings_by_its_options() {
    let (address, server) = fake_server(200, json!({"model": "flux_2_klein_4b_q8p.ckpt"}));
    assert!(Client::new().finds_drawthings(&address));
    server.join().unwrap();
}

#[test]
fn reads_sizes_and_image_types() {
    assert_eq!(
        Size::parse("1536 x 1024").unwrap(),
        Size {
            width: 1536,
            height: 1024
        }
    );
    assert!(Size::parse("big").is_err());
    assert!(Size::parse("10x10").is_err());
    assert_eq!(media_type(PNG), Some("image/png"));
    assert_eq!(media_type(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
    assert_eq!(media_type(b"plain text"), None);
    assert_eq!(
        png_size(PNG),
        Some(Size {
            width: 512,
            height: 384
        })
    );
}
