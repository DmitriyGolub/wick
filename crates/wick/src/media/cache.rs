//! Provider model lists kept for a day in `media-models.json` in the state folder, so checking
//! what a model makes costs one request a day, not one per start.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use wick_wire::{Client, MediaApi, MediaModels};

const FRESH_FOR: Duration = Duration::from_hours(24);

#[derive(Debug, Default, Serialize, Deserialize)]
struct Entry {
    checked: u64,
    models: MediaModels,
}

/// Model lists by provider and address, read from the cache or asked once per session.
pub struct Lists {
    client: Client,
    file: PathBuf,
    asked: BTreeMap<String, Result<MediaModels, String>>,
}

impl Lists {
    pub fn new(client: Client, file: PathBuf) -> Self {
        Self {
            client,
            file,
            asked: BTreeMap::new(),
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// The models of `api` at `base_url`: from a cache younger than a day, else asked.
    pub fn models(
        &mut self,
        api: MediaApi,
        base_url: &str,
        key: Option<&str>,
    ) -> Result<MediaModels, String> {
        let name = format!("{} {}", api.name(), base_url.trim_end_matches('/'));
        if let Some(known) = self.asked.get(&name) {
            return known.clone();
        }
        let mut saved = self.read();
        let now = seconds_now();
        let fresh = saved
            .get(&name)
            .filter(|entry| now.saturating_sub(entry.checked) < FRESH_FOR.as_secs())
            .map(|entry| entry.models.clone());
        let result = if let Some(models) = fresh {
            Ok(models)
        } else {
            let asked = self.client.list_media_models(api, base_url, key);
            if let Ok(models) = &asked {
                let entry = Entry {
                    checked: now,
                    models: models.clone(),
                };
                saved.insert(name.clone(), entry);
                self.write(&saved);
            }
            asked
        };
        self.asked.insert(name, result.clone());
        result
    }

    fn read(&self) -> BTreeMap<String, Entry> {
        std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn write(&self, saved: &BTreeMap<String, Entry>) {
        if let Some(folder) = self.file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        if let Ok(text) = serde_json::to_string(saved) {
            let partial = self.file.with_extension("partial");
            if std::fs::write(&partial, text).is_ok() {
                let _ = std::fs::rename(&partial, &self.file);
            }
        }
    }
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}
