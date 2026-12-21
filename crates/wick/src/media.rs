//! The media layer: chooses the backends of `image_generate` and `video_generate` on a thread,
//! keeps a kind only when its model really makes it, and says once in `/status` why a kind was
//! left out. Nothing here stops wick from starting.

mod cache;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use wick_agent::Agent;
use wick_tools::{Media, is_media_tool};
use wick_wire::media::known_price;
use wick_wire::{Client, ImageBackend, MediaApi, MediaKind, Size, VideoBackend};

use crate::config::{Config, MediaChoice, MediaOptions};
use crate::providers;

pub use cache::Lists;

const IMAGE_TIMEOUT_SECS: u64 = 600;
const VIDEO_WAIT_SECS: u64 = 900;
const VIDEO_POLL_EVERY: Duration = Duration::from_secs(5);
/// Print mode has one turn, so it waits this long for the check before it.
const PRINT_WAIT: Duration = Duration::from_secs(20);

/// The chat model of the session, which may make media too.
#[derive(Debug, Clone)]
pub struct Chat {
    pub provider: String,
    pub model: String,
}

/// A backend picked for one kind: where, which model, and at what price.
struct Chosen {
    api: MediaApi,
    model: Option<String>,
    key: Option<String>,
    price: Option<f64>,
    options: MediaOptions,
}

/// Starts choosing on a thread; the tools appear at the first turn after the answer is in.
pub fn start(config: &Config, chat: Chat, cache_file: PathBuf) -> Arc<OnceLock<Media>> {
    let slot = Arc::new(OnceLock::new());
    let filler = Arc::clone(&slot);
    let config = config.clone();
    std::thread::spawn(move || {
        let mut lists = Lists::new(Client::new(), cache_file);
        let keys = |provider: &str| providers::key_for(provider, &config);
        let _ = filler.set(choose(&config, &chat, &mut lists, &keys));
    });
    slot
}

/// Print mode waits for the choice, up to a limit.
pub fn wait_chosen(media: &OnceLock<Media>) {
    let started = Instant::now();
    while media.get().is_none() && started.elapsed() < PRINT_WAIT {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Puts the generation tools after the agent's own, once the choice is in. The list changes
/// only then, so the start of the prompt stays cached otherwise.
pub fn offer_tools(agent: &mut Agent, media: &OnceLock<Media>) {
    if let Some(media) = media.get() {
        merge_tools(&mut agent.tools, media.specs());
    }
}

/// Adds `offered` at the end unless the list already has exactly these generation tools; MCP
/// tools added after them then keep their place.
fn merge_tools(tools: &mut Vec<wick_wire::ToolSpec>, offered: Vec<wick_wire::ToolSpec>) {
    let current = tools.iter().filter(|tool| is_media_tool(&tool.name));
    if current.eq(offered.iter()) {
        return;
    }
    tools.retain(|tool| !is_media_tool(&tool.name));
    tools.extend(offered);
}

/// The `/status` lines: what makes images and videos, or why nothing does.
pub fn status_lines(media: &OnceLock<Media>) -> Vec<String> {
    let lines = match media.get() {
        None => vec!["checking what the models can make…".to_owned()],
        Some(media) => media.status_lines(),
    };
    if lines.is_empty() {
        return vec![format!(
            "media    none · [media] image and video in {} turns them on",
            crate::paths::shown_config_file()
        )];
    }
    lines
        .into_iter()
        .map(|line| format!("media    {line}"))
        .collect()
}

/// The key lookup: the environment and `wick login` in a session, a table in tests.
pub type Keys<'a> = &'a dyn Fn(&str) -> Option<String>;

pub fn choose(config: &Config, chat: &Chat, lists: &mut Lists, keys: Keys) -> Media {
    let mut chooser = Chooser {
        config,
        chat,
        lists,
        keys,
    };
    let mut media = Media::default();
    for kind in MediaKind::ALL {
        let built = chooser
            .chosen(kind)
            .and_then(|chosen| chosen.map(|chosen| build(kind, chosen)).transpose());
        match built {
            Ok(Some(Backend::Image(backend))) => media.image = Some(Arc::new(backend)),
            Ok(Some(Backend::Video(backend))) => media.video = Some(Arc::new(backend)),
            Ok(None) => {}
            Err(note) => media.notes.push(note),
        }
    }
    media
}

struct Chooser<'a> {
    config: &'a Config,
    chat: &'a Chat,
    lists: &'a mut Lists,
    keys: Keys<'a>,
}

impl Chooser<'_> {
    /// The configured choice for `kind`, else the chat provider, else a running Draw Things.
    fn chosen(&mut self, kind: MediaKind) -> Result<Option<Chosen>, String> {
        let config = self.config;
        let configured = match kind {
            MediaKind::Image => config
                .media
                .image
                .as_ref()
                .map(MediaChoice::options)
                .or_else(|| config.images.as_options()),
            MediaKind::Video => config.media.video.as_ref().map(MediaChoice::options),
        }
        .unwrap_or_default();
        if configured.model.is_some() {
            return self.configured(kind, configured);
        }
        if let Some(chosen) = self.chat_choice(kind, &configured)? {
            return Ok(Some(chosen));
        }
        let drawthings = configured
            .base_url
            .clone()
            .or_else(|| config.images.base_url.clone())
            .unwrap_or_else(|| MediaApi::DrawThings.default_base_url().to_owned());
        let running = kind == MediaKind::Image && self.lists.client().finds_drawthings(&drawthings);
        Ok(running.then_some(Chosen {
            api: MediaApi::DrawThings,
            model: None,
            key: None,
            price: None,
            options: MediaOptions {
                base_url: Some(drawthings),
                ..configured
            },
        }))
    }

    fn configured(
        &mut self,
        kind: MediaKind,
        options: MediaOptions,
    ) -> Result<Option<Chosen>, String> {
        let name = options.model.clone().unwrap_or_default();
        if name == "off" {
            return Ok(None);
        }
        let (provider, model) = match name.split_once('/') {
            Some((provider, model)) => (provider, Some(model.to_owned())),
            None => (name.as_str(), None),
        };
        let api = MediaApi::parse(provider).ok_or_else(|| {
            format!(
                "{} via {provider} — unknown provider; use {} or off",
                kind.name(),
                MediaApi::NAMES
            )
        })?;
        let model = model.or_else(|| api.default_model(kind).map(str::to_owned));
        let left_out = |reason: &str| {
            format!(
                "{} via {} — {reason}",
                kind.name(),
                label(api, model.as_deref())
            )
        };
        let key = self.key(api).map_err(|reason| left_out(&reason))?;
        let Some(model) = model.clone().filter(|_| api != MediaApi::DrawThings) else {
            if api == MediaApi::DrawThings {
                return Ok(Some(Chosen {
                    api,
                    model,
                    key,
                    price: None,
                    options,
                }));
            }
            return Err(left_out(&format!(
                "set a model, such as {} = \"{}/…\" under [media]",
                kind.name(),
                api.name()
            )));
        };
        let base_url = options
            .base_url
            .clone()
            .unwrap_or_else(|| api.default_base_url().to_owned());
        let price = if trusted(kind, self.config) {
            known_price(&model)
        } else {
            check(kind, api, &model, &base_url, key.as_deref(), self.lists)
                .map_err(|reason| left_out(&reason))?
        };
        Ok(Some(Chosen {
            api,
            model: Some(model),
            key,
            price,
            options,
        }))
    }

    /// The chat provider's own model when it makes `kind`, else for images its default or newest
    /// image model; `OpenRouter` has too many to pick one the user did not name, and a video
    /// costs too much to pick a model the user did not name.
    fn chat_choice(
        &mut self,
        kind: MediaKind,
        options: &MediaOptions,
    ) -> Result<Option<Chosen>, String> {
        let chat = self.chat;
        let Some(api) = MediaApi::parse(&chat.provider).filter(|api| api.needs_key()) else {
            return Ok(None);
        };
        let Some(key) = (self.keys)(api.name()) else {
            return Ok(None);
        };
        let by_name = api.makes_by_name(&chat.model, kind);
        if by_name == Some(false) && kind == MediaKind::Video {
            return Ok(None);
        }
        let listed = if by_name == Some(true) {
            Some((chat.model.clone(), known_price(&chat.model)))
        } else {
            let base_url = options
                .base_url
                .as_deref()
                .unwrap_or(api.default_base_url());
            let models = self
                .lists
                .models(api, base_url, Some(&key))
                .map_err(|error| {
                    format!(
                        "{} via {} — could not check its models: {error}",
                        kind.name(),
                        api.name()
                    )
                })?;
            let own = models.find(kind, &chat.model);
            let picked = if by_name.is_none() || kind == MediaKind::Video {
                own
            } else {
                own.or_else(|| models.pick(api, kind))
            };
            picked.map(|model| (model.id.clone(), model.price))
        };
        Ok(listed.map(|(model, price)| Chosen {
            api,
            model: Some(model),
            key: Some(key),
            price,
            options: options.clone(),
        }))
    }

    fn key(&self, api: MediaApi) -> Result<Option<String>, String> {
        if !api.needs_key() {
            return Ok(None);
        }
        let name = api.name();
        (self.keys)(name).map(Some).ok_or_else(|| {
            let variable = providers::key_variable(name, self.config)
                .map_or_default(|variable| format!(" or set {variable}"));
            format!("no key: wick login {name}{variable}")
        })
    }
}

fn label(api: MediaApi, model: Option<&str>) -> String {
    model.map_or_else(
        || api.name().to_owned(),
        |model| format!("{}/{model}", api.name()),
    )
}

/// The price when `model` makes `kind`, or why it does not or could not be checked.
fn check(
    kind: MediaKind,
    api: MediaApi,
    model: &str,
    base_url: &str,
    key: Option<&str>,
    lists: &mut Lists,
) -> Result<Option<f64>, String> {
    let does_not = || {
        format!(
            "this model does not make {}s; capabilities = [\"{}\"] under [media] overrides",
            kind.name(),
            kind.name()
        )
    };
    match api.makes_by_name(model, kind) {
        Some(true) => Ok(known_price(model)),
        Some(false) => Err(does_not()),
        None => {
            let models = lists
                .models(api, base_url, key)
                .map_err(|error| format!("could not check its models: {error}"))?;
            models
                .find(kind, model)
                .map(|listed| listed.price)
                .ok_or_else(does_not)
        }
    }
}

fn trusted(kind: MediaKind, config: &Config) -> bool {
    config
        .media
        .capabilities
        .iter()
        .any(|name| MediaKind::parse(name.trim()) == Some(kind))
}

enum Backend {
    Image(ImageBackend),
    Video(VideoBackend),
}

fn build(kind: MediaKind, chosen: Chosen) -> Result<Backend, String> {
    let Chosen {
        api,
        model,
        key,
        price,
        options,
    } = chosen;
    let left_out = |reason: String| {
        format!(
            "{} via {} — {reason}",
            kind.name(),
            label(api, model.as_deref())
        )
    };
    let size = options
        .size
        .as_deref()
        .map(Size::parse)
        .transpose()
        .map_err(left_out)?;
    let base_url = options
        .base_url
        .clone()
        .unwrap_or_else(|| api.default_base_url().to_owned());
    let price = options.price.or(price);
    match kind {
        MediaKind::Image => Ok(Backend::Image(ImageBackend {
            api,
            base_url,
            api_key: key,
            model,
            size: size.unwrap_or(Size::DEFAULT),
            strength: options.strength,
            timeout: Duration::from_secs(options.timeout_secs.unwrap_or(IMAGE_TIMEOUT_SECS)),
            price,
        })),
        MediaKind::Video if matches!(api, MediaApi::OpenRouter | MediaApi::Gemini) => {
            Ok(Backend::Video(VideoBackend {
                api,
                base_url,
                api_key: key,
                model: model.unwrap_or_default(),
                size,
                seconds: options.seconds,
                max_wait: Duration::from_secs(options.max_wait_secs.unwrap_or(VIDEO_WAIT_SECS)),
                poll_every: VIDEO_POLL_EVERY,
                price,
            }))
        }
        MediaKind::Video => Err(left_out(format!(
            "wick makes videos through openrouter and gemini, not {}",
            api.name()
        ))),
    }
}

#[cfg(test)]
mod tests;
