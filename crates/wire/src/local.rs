//! Local model servers and OpenAI-compatible model lists: what runs where, and what each
//! server says about a model.

use std::time::Duration;

use serde_json::Value;

use crate::Client;

/// Ports of Ollama, LM Studio, Lemonade, llama-server and vLLM, in that order.
const LOCAL_PORTS: &[u16] = &[11434, 1234, 9931, 8080, 8000];

/// Words in the names of models that draw, speak, listen or rank instead of chatting.
const NOT_CHAT_WORDS: &[&str] = &[
    "embed",
    "image",
    "video",
    "tts",
    "whisper",
    "rerank",
    "dall-e",
    "transcribe",
    "moderation",
    "banana",
    "flux",
    "imagen",
    "seedream",
    "stable-diffusion",
    "sdxl",
    "midjourney",
    "sora",
    "veo-",
    "kling",
];
/// Fields of a `/models` entry that hold the context size, as providers name it: `OpenRouter`
/// and most proxies, vLLM (`max_model_len`) and other gateways.
const WINDOW_FIELDS: &[&str] = &[
    "loaded_context_length",
    "context_length",
    "max_model_len",
    "context_window",
    "max_context_length",
    "max_input_tokens",
];

/// One model from a `/models` list: its id, its context size when listed and whether it chats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEntry {
    pub id: String,
    pub window: Option<u64>,
    pub chats: bool,
    /// Whether the model sits in memory now, where the server says (LM Studio).
    pub loaded: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalServer {
    pub base_url: String,
    pub models: Vec<String>,
}

/// Facts about a model; `None` where the server does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModelFacts {
    pub window: Option<u64>,
    pub sees_images: Option<bool>,
    /// Requests the server runs at once; llama-server says, LM Studio and Ollama do not.
    pub slots: Option<usize>,
}

impl Client {
    /// Model ids from an OpenAI-compatible `/models` endpoint.
    fn list_models(
        &self,
        base_url: &str,
        api_key: Option<&str>,
        timeout: Duration,
    ) -> Option<Vec<String>> {
        let mut entries = self.list_model_entries(base_url, api_key, timeout)?;
        entries.sort_by_key(|entry| entry.loaded != Some(true));
        Some(
            entries
                .into_iter()
                .filter(|entry| entry.chats)
                .map(|entry| entry.id)
                .collect(),
        )
    }

    /// Every model of an OpenAI-compatible `/models` endpoint, with what the list says of it.
    /// LM Studio's own list is read first on a local server: it adds the context size, the
    /// kind and whether the model is loaded.
    pub fn list_model_entries(
        &self,
        base_url: &str,
        api_key: Option<&str>,
        timeout: Duration,
    ) -> Option<Vec<ModelEntry>> {
        let base = base_url.trim_end_matches('/');
        if is_local(base) {
            let root = base.trim_end_matches("/v1");
            if let Some(body) = self.get_json(&format!("{root}/api/v0/models"), None, timeout) {
                return Some(model_entries(&body));
            }
        }
        let url = format!("{base}/models");
        let body = self.get_json(&url, api_key, timeout)?;
        Some(model_entries(&body))
    }

    /// What the server says about a model: its context size, whether it takes images and how
    /// many requests it serves at once. Local servers are asked first; the model list answers
    /// for vLLM, `OpenRouter` and gateways that put the context size there.
    pub fn model_facts(&self, base_url: &str, api_key: Option<&str>, model: &str) -> ModelFacts {
        let mut facts = self.local_facts(base_url, model);
        if facts.window.is_none() {
            facts.window = self
                .list_model_entries(base_url, api_key, Duration::from_secs(5))
                .and_then(|entries| entries.into_iter().find(|entry| entry.id == model))
                .and_then(|entry| entry.window);
        }
        facts
    }

    fn local_facts(&self, base_url: &str, model: &str) -> ModelFacts {
        let root = base_url.trim_end_matches('/').trim_end_matches("/v1");
        let timeout = Duration::from_millis(800);
        if let Some(info) = self.get_json(&format!("{root}/api/v0/models/{model}"), None, timeout) {
            return ModelFacts {
                window: info["loaded_context_length"]
                    .as_u64()
                    .or_else(|| info["max_context_length"].as_u64()),
                sees_images: info["type"].as_str().map(|kind| kind == "vlm"),
                slots: None,
            };
        }
        if let Some(props) = self.get_json(&format!("{root}/props"), None, timeout) {
            return llama_facts(&props);
        }
        let window = self
            .get_json(&format!("{root}/api/ps"), None, timeout)
            .and_then(|running| {
                running["models"]
                    .as_array()?
                    .iter()
                    .find(|entry| entry["name"] == model || entry["model"] == model)?["context_length"]
                    .as_u64()
            });
        ModelFacts {
            window,
            sees_images: None,
            slots: None,
        }
    }

    /// A JSON document from a plain GET, or nothing on any error or a status other than 200.
    pub fn get_json(&self, url: &str, api_key: Option<&str>, timeout: Duration) -> Option<Value> {
        serde_json::from_str(&self.get_text(url, api_key, timeout)?).ok()
    }

    /// The body of a plain GET, or nothing on any error or a status other than 200.
    pub fn get_text(&self, url: &str, api_key: Option<&str>, timeout: Duration) -> Option<String> {
        let mut request = self
            .agent()
            .get(url)
            .config()
            .timeout_global(Some(timeout))
            .build();
        if let Some(key) = api_key {
            request = request.header("authorization", format!("Bearer {key}"));
        }
        let mut response = request.call().ok()?;
        if response.status().as_u16() != 200 {
            return None;
        }
        response.body_mut().read_to_string().ok()
    }

    /// The JSON answer to a POST with a JSON body, whatever its status, for APIs such as
    /// Telegram's that explain errors in the body.
    pub fn post_json(&self, url: &str, body: &Value, timeout: Duration) -> Result<Value, String> {
        let text = body.to_string();
        self.post_bytes(url, "application/json", text.as_bytes(), timeout)
    }

    /// The JSON answer to a POST of `body` as `content_type`, such as a multipart form with a
    /// file, whatever its status.
    pub fn post_bytes(
        &self,
        url: &str,
        content_type: &str,
        body: &[u8],
        timeout: Duration,
    ) -> Result<Value, String> {
        let mut response = self
            .agent()
            .post(url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("content-type", content_type)
            .send(body)
            .map_err(|error| error.to_string())?;
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|error| error.to_string())?;
        serde_json::from_str(&text).map_err(|_| format!("HTTP {}: not JSON", response.status()))
    }

    /// The first local server that answers, checked port by port.
    pub fn find_local_server(&self) -> Option<LocalServer> {
        LOCAL_PORTS.iter().find_map(|port| {
            let base_url = format!("http://127.0.0.1:{port}/v1");
            let models = self.list_models(&base_url, None, Duration::from_millis(300))?;
            (!models.is_empty()).then_some(LocalServer { base_url, models })
        })
    }
}

/// llama-server's `/props`: `total_slots` is its `--parallel`, and the window is per slot.
fn llama_facts(props: &Value) -> ModelFacts {
    let settings = &props["default_generation_settings"];
    ModelFacts {
        window: settings["n_ctx"]
            .as_u64()
            .or_else(|| props["n_ctx"].as_u64()),
        sees_images: props["modalities"]["vision"].as_bool(),
        slots: props["total_slots"]
            .as_u64()
            .and_then(|slots| usize::try_from(slots).ok()),
    }
}

fn model_entries(body: &Value) -> Vec<ModelEntry> {
    body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model["id"].as_str()?.to_owned();
            let embeds = model["type"] == "embeddings";
            Some(ModelEntry {
                window: listed_window(model),
                chats: !embeds && chats(&id, &model["architecture"]["output_modalities"]),
                loaded: model["state"].as_str().map(|state| state == "loaded"),
                id,
            })
        })
        .collect()
}

/// Whether `base_url` points at this machine.
pub fn is_local(base_url: &str) -> bool {
    ["//127.0.0.1", "//localhost", "//[::1]"]
        .iter()
        .any(|host| base_url.contains(host))
}

fn listed_window(model: &Value) -> Option<u64> {
    WINDOW_FIELDS
        .iter()
        .find_map(|field| model[field].as_u64())
        .or_else(|| model["top_provider"]["context_length"].as_u64())
        .filter(|window| *window > 0)
}

/// Whether a model answers in text: the name of an image or video family says no, since some
/// proxies list those as text models; otherwise the output modalities when listed.
fn chats(id: &str, output_modalities: &Value) -> bool {
    let name = id.to_ascii_lowercase();
    if NOT_CHAT_WORDS.iter().any(|word| name.contains(word)) {
        return false;
    }
    output_modalities
        .as_array()
        .is_none_or(|modalities| modalities.iter().any(|modality| modality == "text"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_server::{Response, routes};
    use serde_json::json;

    #[test]
    fn reads_openai_style_model_list() {
        let body = json!({"object": "list", "data": [{"id": "qwen3-coder"}, {"id": "nomic-embed-text"}, {"id": "gemma"}]});
        let chatting: Vec<String> = model_entries(&body)
            .into_iter()
            .filter(|entry| entry.chats)
            .map(|entry| entry.id)
            .collect();
        assert_eq!(chatting, ["qwen3-coder", "gemma"]);
    }

    #[test]
    fn keeps_the_window_and_hides_models_that_cannot_chat() {
        let body = json!({"data": [
            {"id": "x/coder", "context_length": 262_144, "architecture": {"output_modalities": ["text"]}},
            {"id": "x/painter", "architecture": {"output_modalities": ["image"]}},
            {"id": "llama-3.3-70b", "context_window": 131_072},
            {"id": "gpt-image-1"},
            {"id": "whisper-large-v3"},
            {"id": "tts-1-hd"},
            {"id": "jina-reranker-v2"},
            {"id": "deep", "top_provider": {"context_length": 64_000}}
        ]});
        let entries = model_entries(&body);
        let chatting: Vec<&str> = entries
            .iter()
            .filter(|entry| entry.chats)
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(chatting, ["x/coder", "llama-3.3-70b", "deep"]);
        assert_eq!(entries[0].window, Some(262_144));
        assert_eq!(entries[2].window, Some(131_072));
        assert_eq!(entries[7].window, Some(64_000));
        assert_eq!(entries[1].window, None);
    }

    #[test]
    fn a_vllm_server_gives_its_window_in_the_model_list() {
        let (address, _requests) = routes(vec![(
            "/v1/models",
            Response::json(
                200,
                &json!({"data": [{"id": "qwen", "max_model_len": 32_768}]}),
            ),
        )]);
        let facts = Client::new().model_facts(&format!("{address}/v1"), None, "qwen");
        assert_eq!(facts.window, Some(32_768));
    }

    #[test]
    fn reads_slots_and_window_from_llama_server_props() {
        let props = json!({"total_slots": 4, "default_generation_settings": {"n_ctx": 8192}, "modalities": {"vision": false}});
        assert_eq!(
            llama_facts(&props),
            ModelFacts {
                window: Some(8192),
                sees_images: Some(false),
                slots: Some(4)
            }
        );
    }
}
