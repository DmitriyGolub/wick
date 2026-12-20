use serde_json::json;

use super::listing::price_per_second;
use super::*;
use crate::fake_server::{Response, serve};

#[test]
fn families_decide_without_a_list() {
    let image = |api: MediaApi, model: &str| api.makes_by_name(model, MediaKind::Image);
    let video = |api: MediaApi, model: &str| api.makes_by_name(model, MediaKind::Video);
    assert_eq!(image(MediaApi::OpenAi, "gpt-image-2"), Some(true));
    assert_eq!(image(MediaApi::OpenAi, "gpt-5.5"), Some(false));
    assert_eq!(video(MediaApi::OpenAi, "sora-2"), Some(false));
    assert_eq!(
        image(MediaApi::Gemini, "gemini-3.1-flash-image"),
        Some(true)
    );
    assert_eq!(
        image(MediaApi::Gemini, "models/gemini-nano-banana-3"),
        Some(true)
    );
    assert_eq!(image(MediaApi::Gemini, "gemini-3-pro"), Some(false));
    assert_eq!(video(MediaApi::Gemini, "gemini-omni-1.2-flash"), Some(true));
    assert_eq!(
        video(MediaApi::Gemini, "veo-3.1-generate-preview"),
        Some(false)
    );
    assert_eq!(image(MediaApi::DrawThings, ""), Some(true));
    assert_eq!(video(MediaApi::DrawThings, ""), Some(false));
    assert_eq!(
        image(MediaApi::OpenRouter, "google/gemini-3.1-flash-image"),
        None
    );
}

#[test]
fn openrouter_lists_image_and_video_models_with_prices() {
    let (address, server) = serve(vec![
        Response::json(
            200,
            &json!({"data": [{"id": "google/gemini-3.1-flash-image"}, {"id": "openai/gpt-image-2"}]}),
        ),
        Response::json(
            200,
            &json!({"data": [
                {"id": "google/veo-3.1", "pricing_skus": {"duration_seconds_with_audio": "0.40"}},
                {"id": "cheap/clip", "pricing_skus": {"cents_per_second_output": 3}},
                {"id": "free/clip"},
            ]}),
        ),
    ]);
    let models = Client::new()
        .list_media_models(MediaApi::OpenRouter, &address, Some("secret"))
        .unwrap();
    let seen = server.join().unwrap();
    assert_eq!(
        seen[0].request_line,
        "GET /models?output_modalities=image HTTP/1.1"
    );
    assert_eq!(seen[1].request_line, "GET /videos/models HTTP/1.1");
    assert!(
        seen[0]
            .headers
            .contains(&"authorization: bearer secret".to_owned())
    );
    assert!(
        models
            .find(MediaKind::Image, "openai/gpt-image-2")
            .is_some()
    );
    assert!(models.find(MediaKind::Image, "google/veo-3.1").is_none());
    assert_eq!(
        models
            .find(MediaKind::Video, "google/veo-3.1")
            .unwrap()
            .price,
        Some(0.4)
    );
    assert_eq!(
        models.find(MediaKind::Video, "cheap/clip").unwrap().price,
        Some(0.03)
    );
    assert_eq!(
        models.find(MediaKind::Video, "free/clip").unwrap().price,
        None
    );
}

#[test]
fn gemini_follows_pages_and_sorts_by_family() {
    let (address, server) = serve(vec![
        Response::json(
            200,
            &json!({"models": [{"name": "models/gemini-3-pro"}, {"name": "models/gemini-3.1-flash-image"}], "nextPageToken": "two"}),
        ),
        Response::json(
            200,
            &json!({"models": [{"name": "models/gemini-omni-1.2-flash"}]}),
        ),
    ]);
    let models = Client::new()
        .list_media_models(MediaApi::Gemini, &address, Some("secret"))
        .unwrap();
    let seen = server.join().unwrap();
    assert!(seen[1].request_line.contains("pageToken=two"));
    assert!(
        seen[0]
            .headers
            .contains(&"x-goog-api-key: secret".to_owned())
    );
    let image = models.pick(MediaApi::Gemini, MediaKind::Image).unwrap();
    assert_eq!(image.id, "gemini-3.1-flash-image");
    assert_eq!(image.price, Some(0.067));
    assert_eq!(
        models.pick(MediaApi::Gemini, MediaKind::Video).unwrap().id,
        "gemini-omni-1.2-flash"
    );
}

#[test]
fn openai_picks_the_newest_image_model_when_the_default_is_missing() {
    let (address, server) = serve(vec![Response::json(
        200,
        &json!({"data": [{"id": "gpt-5.5"}, {"id": "gpt-image-1"}, {"id": "gpt-image-2"}, {"id": "sora-2"}]}),
    )]);
    let models = Client::new()
        .list_media_models(MediaApi::OpenAi, &address, Some("secret"))
        .unwrap();
    server.join().unwrap();
    assert_eq!(
        models.pick(MediaApi::OpenAi, MediaKind::Image).unwrap().id,
        "gpt-image-2"
    );
    assert_eq!(models.video, []);
}

#[test]
fn a_refused_list_names_the_provider_and_its_words() {
    let (address, server) = serve(vec![Response::json(
        401,
        &json!({"error": {"message": "bad key"}}),
    )]);
    let error = Client::new()
        .list_media_models(MediaApi::OpenAi, &address, Some("wrong"))
        .unwrap_err();
    server.join().unwrap();
    assert_eq!(error, "openai answered 401: bad key");
}

#[test]
fn prices_read_per_unit() {
    assert_eq!(price_label(0.07, MediaKind::Video), "$0.070/s");
    assert_eq!(price_label(0.4, MediaKind::Video), "$0.40/s");
    assert_eq!(price_label(0.039, MediaKind::Image), "$0.039/image");
}

#[test]
fn video_prices_come_from_the_720p_output_tier() {
    let price = |skus: serde_json::Value| price_per_second(&skus);
    assert_eq!(
        price(json!({"duration_seconds_with_audio": "0.40"})),
        Some(0.4)
    );
    let tiers = json!({"duration_seconds_480p": "0.05", "duration_seconds_720p": "0.1", "input_video_seconds_720p": "0.01"});
    assert_eq!(price(tiers), Some(0.1));
    let cents = json!({"cents_per_second_output_low_720p": "10", "cents_per_second_output_high_720p": "12", "cents_per_second_reference_low_720p": "1"});
    assert_eq!(price(cents), Some(0.1));
    assert_eq!(
        price(json!({"video_output_seconds_720p": "0.08", "video_input_seconds": "0.01"})),
        Some(0.08)
    );
    assert_eq!(price(json!({"video_tokens": "0.0000117"})), None);
    assert_eq!(price(json!(null)), None);
}
