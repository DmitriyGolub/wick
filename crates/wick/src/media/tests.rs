use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;

use serde_json::{Value, json};

use super::*;

/// The config, with Draw Things looked for where nothing answers, whatever runs on this machine.
fn config(text: &str) -> Config {
    let mut parsed: Config = toml::from_str(text).unwrap();
    if parsed.images.base_url.is_none() {
        parsed.images.base_url = Some(closed_address());
    }
    parsed
}

fn local_chat() -> Chat {
    Chat {
        provider: "lmstudio".into(),
        model: "qwen".into(),
    }
}

fn closed_address() -> String {
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", closed.local_addr().unwrap())
}

/// Answers each GET with the next JSON body and hands back the request lines.
fn fake_lists(answers: Vec<Value>) -> (String, JoinHandle<Vec<String>>) {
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
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                }
                let text = answer.to_string();
                let mut stream = stream;
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                    text.len()
                )
                .unwrap();
                request_line.trim().to_owned()
            })
            .collect()
    });
    (address, server)
}

fn choose_with(
    settings: &Config,
    chat: &Chat,
    key: Option<&str>,
    cache: &std::path::Path,
) -> Media {
    let mut lists = Lists::new(Client::new(), cache.join("media-models.json"));
    let keys = |_: &str| key.map(str::to_owned);
    choose(settings, chat, &mut lists, &keys)
}

#[test]
fn nothing_set_and_nothing_running_offers_nothing() {
    let cache = tempfile::tempdir().unwrap();
    let settings = config("");
    let media = choose_with(&settings, &local_chat(), None, cache.path());
    assert!(media.image.is_none() && media.video.is_none());
    assert_eq!(media.notes, Vec::<String>::new());
    let slot = OnceLock::from(media);
    let lines = status_lines(&slot);
    assert!(
        lines.len() == 1 && lines[0].starts_with("media    none · [media] image and video in "),
        "{lines:?}"
    );
}

#[test]
fn a_missing_key_leaves_the_tool_out_with_one_note() {
    let cache = tempfile::tempdir().unwrap();
    let settings = config("[media]\nimage = \"openai/gpt-image-2\"\n");
    let media = choose_with(&settings, &local_chat(), None, cache.path());
    assert!(media.image.is_none());
    assert_eq!(
        media.notes,
        ["image via openai/gpt-image-2 — no key: wick login openai or set OPENAI_API_KEY"]
    );
    assert_eq!(media.specs(), []);
}

#[test]
fn models_that_do_not_make_the_kind_get_no_tool() {
    let cache = tempfile::tempdir().unwrap();
    let settings = config("[media]\nimage = \"openai/gpt-5.5\"\nvideo = \"openai/sora-2\"\n");
    let media = choose_with(&settings, &local_chat(), Some("key"), cache.path());
    assert!(media.image.is_none() && media.video.is_none());
    assert!(
        media.notes[0].starts_with("image via openai/gpt-5.5 — this model does not make images")
    );
    assert!(
        media.notes[1].starts_with("video via openai/sora-2 — this model does not make videos")
    );
}

#[test]
fn openrouter_lists_are_asked_once_and_kept_for_a_day() {
    let cache = tempfile::tempdir().unwrap();
    let (address, server) = fake_lists(vec![
        json!({"data": [{"id": "google/gemini-3.1-flash-image"}]}),
        json!({"data": [{"id": "google/veo-3.1", "pricing_skus": {"duration_seconds_with_audio": "0.40"}}]}),
    ]);
    let text = format!(
        "[media]\nimage = {{ model = \"openrouter/google/gemini-3.1-flash-image\", base_url = \"{address}\" }}\n\
         [media.video]\nmodel = \"openrouter/google/veo-3.1\"\nbase_url = \"{address}\"\nseconds = 4\n"
    );
    let media = choose_with(&config(&text), &local_chat(), Some("key"), cache.path());
    assert_eq!(server.join().unwrap().len(), 2);
    assert_eq!(media.notes, Vec::<String>::new());
    let video = media.video.unwrap();
    assert_eq!(video.label(), "openrouter/google/veo-3.1");
    assert_eq!((video.price, video.seconds), (Some(0.4), Some(4)));
    assert!(media.image.is_some());
    let again = choose_with(&config(&text), &local_chat(), Some("key"), cache.path());
    assert!(
        again.image.is_some() && again.video.is_some(),
        "{:?}",
        again.notes
    );
}

#[test]
fn a_model_missing_from_the_list_or_a_failed_check_is_a_note() {
    let cache = tempfile::tempdir().unwrap();
    let text = format!(
        "[media]\nimage = {{ model = \"openrouter/qwen/qwen3-coder\", base_url = \"{}\" }}\n",
        closed_address()
    );
    let media = choose_with(&config(&text), &local_chat(), Some("key"), cache.path());
    assert!(media.image.is_none());
    assert!(
        media.notes[0]
            .starts_with("image via openrouter/qwen/qwen3-coder — could not check its models"),
        "{:?}",
        media.notes
    );
}

#[test]
fn the_chat_provider_draws_without_a_section() {
    let cache = tempfile::tempdir().unwrap();
    let chat = Chat {
        provider: "gemini".into(),
        model: "gemini-3.1-flash-image".into(),
    };
    let settings = config("[media]\nvideo = \"off\"\n");
    let media = choose_with(&settings, &chat, Some("key"), cache.path());
    let image = media.image.unwrap();
    assert_eq!(image.label(), "gemini/gemini-3.1-flash-image");
    assert_eq!(image.price, Some(0.067));
    assert!(media.video.is_none());
    let without_key = choose_with(&settings, &chat, None, cache.path());
    assert!(without_key.image.is_none());
}

#[test]
fn capabilities_trust_the_chosen_model() {
    let cache = tempfile::tempdir().unwrap();
    let settings = config(
        "[media]\nvideo = { model = \"openrouter/new/clip\", price = 0.1 }\ncapabilities = [\"video\"]\n",
    );
    let media = choose_with(&settings, &local_chat(), Some("key"), cache.path());
    let video = media.video.unwrap();
    assert_eq!(video.model, "new/clip");
    assert_eq!(video.price, Some(0.1));
    assert_eq!(video.max_wait, Duration::from_mins(15));
}

#[test]
fn the_images_section_still_works() {
    let cache = tempfile::tempdir().unwrap();
    let settings = config(
        "[images]\nprovider = \"drawthings\"\nsize = \"768x1024\"\nstrength = 0.7\nbase_url = \"http://box:7860\"\n",
    );
    let media = choose_with(&settings, &local_chat(), None, cache.path());
    let image = media.image.unwrap();
    assert_eq!(image.api, MediaApi::DrawThings);
    assert_eq!(image.base_url, "http://box:7860");
    assert_eq!(image.size.to_string(), "768x1024");
    assert_eq!(image.strength, Some(0.7));
    assert_eq!(image.timeout, Duration::from_secs(600));
    let off = choose_with(
        &config("[images]\nprovider = \"off\"\n"),
        &local_chat(),
        None,
        cache.path(),
    );
    assert!(off.image.is_none() && off.notes.is_empty());
    let unknown = choose_with(
        &config("[images]\nprovider = \"paint\"\n"),
        &local_chat(),
        None,
        cache.path(),
    );
    assert!(
        unknown.notes[0].contains("unknown provider"),
        "{:?}",
        unknown.notes
    );
    let size = choose_with(
        &config("[images]\nprovider = \"drawthings\"\nsize = \"huge\"\n"),
        &local_chat(),
        None,
        cache.path(),
    );
    assert!(
        size.notes[0].starts_with("image via drawthings — size"),
        "{:?}",
        size.notes
    );
}

#[test]
fn draw_things_makes_no_videos() {
    let cache = tempfile::tempdir().unwrap();
    let settings = config("[media]\nvideo = \"drawthings\"\ncapabilities = [\"video\"]\n");
    let media = choose_with(&settings, &local_chat(), None, cache.path());
    assert!(media.video.is_none());
    assert!(
        media.notes[0].contains("not drawthings"),
        "{:?}",
        media.notes
    );
}

#[test]
fn the_chat_key_picks_an_image_model_but_never_a_video_model() {
    let cache = tempfile::tempdir().unwrap();
    let (address, server) = fake_lists(vec![json!({"models": [
        {"name": "models/gemini-3-pro"},
        {"name": "models/gemini-3.1-flash-image"},
        {"name": "models/gemini-omni-1.2-flash"},
    ]})]);
    let chat = Chat {
        provider: "gemini".into(),
        model: "gemini-3-pro".into(),
    };
    let settings = config(&format!("[media.image]\nbase_url = \"{address}\"\n"));
    let media = choose_with(&settings, &chat, Some("key"), cache.path());
    server.join().unwrap();
    assert_eq!(
        media.image.unwrap().label(),
        "gemini/gemini-3.1-flash-image"
    );
    assert!(media.video.is_none());
    assert_eq!(media.notes, Vec::<String>::new());
}

#[test]
fn offering_the_same_generation_tools_again_keeps_the_order() {
    let spec = |name: &str| wick_wire::ToolSpec {
        name: name.into(),
        description: String::new(),
        parameters: json!({}),
    };
    let mut tools = vec![spec("read")];
    merge_tools(&mut tools, vec![spec(wick_tools::IMAGE_TOOL)]);
    tools.push(spec("mcp__docs__find"));
    merge_tools(&mut tools, vec![spec(wick_tools::IMAGE_TOOL)]);
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(names, ["read", wick_tools::IMAGE_TOOL, "mcp__docs__find"]);
    merge_tools(&mut tools, Vec::new());
    assert_eq!(tools.len(), 2);
}
