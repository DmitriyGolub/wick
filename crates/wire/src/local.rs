use std::time::Duration;

use serde_json::Value;

use crate::Client;

/// Ports of Ollama, LM Studio, Lemonade, llama-server and vLLM, in that order.
pub const LOCAL_PORTS: &[u16] = &[11434, 1234, 9931, 8080, 8000];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalServer {
    pub base_url: String,
    pub models: Vec<String>,
}

impl Client {
    /// Model ids from an OpenAI-compatible `/models` endpoint.
    pub fn list_models(
        &self,
        base_url: &str,
        api_key: Option<&str>,
        timeout: Duration,
    ) -> Option<Vec<String>> {
        let url = format!("{}/models", base_url.trim_end_matches('/'));
        let body = self.get_json(&url, api_key, timeout)?;
        Some(model_ids(&body))
    }

    /// What a local server says about a model: its context size, whether it takes images and
    /// how many requests it serves at once.
    pub fn model_facts(&self, base_url: &str, model: &str) -> ModelFacts {
        let root = base_url.trim_end_matches('/').trim_end_matches("/v1");
        let timeout = Duration::from_millis(800);
        if let Some(info) = self.get_json(&format!("{root}/api/v0/models/{model}"), None, timeout) {
            return ModelFacts {
                window: info["loaded_context_length"].as_u64(),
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
        let mut response = self
            .agent()
            .post(url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("content-type", "application/json")
            .send(body.to_string())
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

fn model_ids(body: &Value) -> Vec<String> {
    body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| model["id"].as_str().map(str::to_owned))
        .filter(|id| !id.contains("embed"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_openai_style_model_list() {
        let body = json!({"object": "list", "data": [{"id": "qwen3-coder"}, {"id": "nomic-embed-text"}, {"id": "gemma"}]});
        assert_eq!(model_ids(&body), ["qwen3-coder", "gemma"]);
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

/// Facts about a model; `None` where the server does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModelFacts {
    pub window: Option<u64>,
    pub sees_images: Option<bool>,
    /// Requests the server runs at once; llama-server says, LM Studio and Ollama do not.
    pub slots: Option<usize>,
}
