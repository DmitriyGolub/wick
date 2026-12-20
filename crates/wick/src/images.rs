//! The backend for `image_generate`, from the `[images]` config or a running Draw Things.

use std::time::Duration;

use wick_wire::{Client, ImageApi, ImageBackend, Size};

use crate::config::Config;
use crate::providers;

const TIMEOUT_SECS: u64 = 600;

/// The backend to offer the tool with, or `None` to leave the tool out.
pub fn backend(config: &Config, client: &Client) -> Result<Option<ImageBackend>, String> {
    let settings = &config.images;
    let api = match settings.provider.as_deref() {
        Some("off") => return Ok(None),
        Some(name) => ImageApi::parse(name).ok_or_else(|| {
            format!(
                "[images] provider '{name}' is unknown; use {} or off",
                ImageApi::NAMES
            )
        })?,
        None => {
            let base_url = settings
                .base_url
                .as_deref()
                .unwrap_or(ImageApi::DrawThings.default_base_url());
            if !client.finds_drawthings(base_url) {
                return Ok(None);
            }
            ImageApi::DrawThings
        }
    };
    let size = match settings.size.as_deref() {
        Some(text) => Size::parse(text).map_err(|error| format!("[images] {error}"))?,
        None => Size::DEFAULT,
    };
    Ok(Some(ImageBackend {
        api,
        base_url: settings
            .base_url
            .clone()
            .unwrap_or_else(|| api.default_base_url().to_owned()),
        api_key: key(api, config)?,
        model: settings.model.clone(),
        size,
        strength: settings.strength,
        timeout: Duration::from_secs(settings.timeout_secs.unwrap_or(TIMEOUT_SECS)),
    }))
}

fn key(api: ImageApi, config: &Config) -> Result<Option<String>, String> {
    if !api.needs_key() {
        return Ok(None);
    }
    let name = api.name();
    providers::key_for(name, config).map(Some).ok_or_else(|| {
        let variable = providers::key_variable(name, config)
            .map_or_default(|variable| format!(" or set {variable}"));
        format!("[images] no key for {name}: run `wick login {name}`{variable}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(text: &str) -> Config {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn reads_the_images_section() {
        let drawthings = config(
            "[images]\nprovider = \"drawthings\"\nsize = \"768x1024\"\nstrength = 0.7\nbase_url = \"http://box:7860\"\n",
        );
        let backend = backend(&drawthings, &Client::new()).unwrap().unwrap();
        assert_eq!(backend.api, ImageApi::DrawThings);
        assert_eq!(backend.base_url, "http://box:7860");
        assert_eq!(backend.size.to_string(), "768x1024");
        assert_eq!(backend.strength, Some(0.7));
        assert_eq!(backend.api_key, None);
        assert_eq!(backend.timeout, Duration::from_secs(600));
    }

    #[test]
    fn off_and_unknown_providers() {
        let client = Client::new();
        assert!(
            backend(&config("[images]\nprovider = \"off\"\n"), &client)
                .unwrap()
                .is_none()
        );
        let unknown = backend(&config("[images]\nprovider = \"paint\"\n"), &client).unwrap_err();
        assert!(unknown.contains("openai, openrouter"), "{unknown}");
        let size = backend(
            &config("[images]\nprovider = \"drawthings\"\nsize = \"huge\"\n"),
            &client,
        );
        assert!(size.unwrap_err().starts_with("[images] size"));
    }

    #[test]
    fn nothing_running_and_nothing_set_leaves_the_tool_out() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        let settings = config(&format!("[images]\nbase_url = \"{address}\"\n"));
        assert!(backend(&settings, &Client::new()).unwrap().is_none());
    }
}
