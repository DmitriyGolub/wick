//! What a session costs: the price the provider reports with each reply, else a price per million
//! tokens from the config, the built-in table or the provider's `/models` list.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use wick_agent::ModelTarget;
use wick_wire::{Client, Usage};

use crate::config::Config;

const BUILT_IN: &str = include_str!("prices.toml");
const MODELS_TIMEOUT: Duration = Duration::from_secs(5);
const MILLION: f64 = 1_000_000.0;

/// Dollars per million tokens. Cached and cache-write prices default to the input price.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cached_input: Option<f64>,
    pub cache_write: Option<f64>,
}

impl Price {
    pub fn dollars(&self, usage: &Usage) -> f64 {
        let plain = usage.input.saturating_sub(usage.cache_write) as f64 * self.input;
        let written = usage.cache_write as f64 * self.cache_write.unwrap_or(self.input);
        let read = usage.cache_read as f64 * self.cached_input.unwrap_or(self.input);
        let output = usage.output as f64 * self.output;
        (plain + written + read + output) / MILLION
    }
}

/// The session's cost so far; unknown as soon as one reply had no price.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spend {
    pub dollars: f64,
    pub priced: bool,
    pub unpriced: bool,
}

impl Spend {
    pub fn add(&mut self, usage: &Usage, price: Option<Price>) {
        if usage.cost_micros > 0 {
            self.dollars += usage.cost_micros as f64 / MILLION;
            self.priced = true;
        } else if let Some(price) = price {
            self.dollars += price.dollars(usage);
            self.priced = true;
        } else if usage.input + usage.cache_read + usage.output > 0 {
            self.unpriced = true;
        }
    }

    /// The cost in dollars, or nothing while any reply had no known price.
    pub fn known(&self) -> Option<f64> {
        (self.priced && !self.unpriced).then_some(self.dollars)
    }

    /// `$0.12`, with more digits below a cent; nothing when the cost is unknown.
    pub fn label(&self) -> Option<String> {
        self.known().map(|dollars| {
            if dollars > 0.0 && dollars < 0.01 {
                format!("${dollars:.4}")
            } else {
                format!("${dollars:.2}")
            }
        })
    }
}

/// The price of `provider/model` from the config or the built-in table, without asking anyone.
pub fn known_price(provider: &str, model: &str, config: &Config) -> Option<Price> {
    let key = format!("{provider}/{model}");
    config
        .prices
        .get(&key)
        .copied()
        .or_else(|| built_in().remove(&key))
}

fn built_in() -> BTreeMap<String, Price> {
    toml::from_str(BUILT_IN).unwrap_or_default()
}

/// The price of the target's model: a known price, else the one the provider lists. Local
/// servers are not asked; their price stays unknown.
pub fn find_price(client: &Client, target: &ModelTarget, config: &Config) -> Option<Price> {
    let endpoint = &target.endpoint;
    known_price(&endpoint.provider, &target.model, config).or_else(|| {
        if crate::providers::is_local(&endpoint.base_url) {
            return None;
        }
        listed_price(
            client,
            &endpoint.base_url,
            endpoint.api_key.as_deref(),
            &target.model,
        )
    })
}

/// The price as the provider's `/models` list gives it, for `OpenRouter` and proxies that
/// publish prices there.
pub fn listed_price(
    client: &Client,
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
) -> Option<Price> {
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let list = client.get_json(&url, api_key, MODELS_TIMEOUT)?;
    let entry = list["data"]
        .as_array()?
        .iter()
        .find(|entry| entry["id"] == model)?;
    price_from_listing(&entry["pricing"])
}

/// `OpenRouter` gives dollars per token as strings (`prompt`, `completion`, `input_cache_read`,
/// `input_cache_write`), with `-1` for routers without a price of their own; some proxies give
/// dollars per million (`price_input_per_1m_usd`).
fn price_from_listing(pricing: &Value) -> Option<Price> {
    let per_token = |key: &str| {
        pricing[key]
            .as_str()
            .and_then(|text| text.parse::<f64>().ok())
            .filter(|price| *price >= 0.0)
            .map(|price| price * MILLION)
    };
    let per_million = |key: &str| pricing[key].as_f64().filter(|price| *price >= 0.0);
    if let (Some(input), Some(output)) = (per_token("prompt"), per_token("completion")) {
        return Some(Price {
            input,
            output,
            cached_input: per_token("input_cache_read"),
            cache_write: per_token("input_cache_write"),
        });
    }
    Some(Price {
        input: per_million("price_input_per_1m_usd")?,
        output: per_million("price_output_per_1m_usd")?,
        cached_input: per_million("price_cache_read_per_1m_usd"),
        cache_write: per_million("price_cache_write_per_1m_usd"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn usage(input: u64, output: u64, cache_read: u64, cache_write: u64) -> Usage {
        Usage {
            input,
            output,
            cache_read,
            cache_write,
            cost_micros: 0,
        }
    }

    #[test]
    fn prices_cached_and_written_tokens_apart() {
        let price = Price {
            input: 2.0,
            output: 10.0,
            cached_input: Some(0.1),
            cache_write: Some(2.5),
        };
        let dollars = price.dollars(&usage(1_000_000, 100_000, 2_000_000, 400_000));
        assert!((dollars - (1.2 + 1.0 + 0.2 + 1.0)).abs() < 1e-9);
    }

    #[test]
    fn reported_cost_wins_and_one_unpriced_reply_hides_the_total() {
        let mut spend = Spend::default();
        spend.add(
            &Usage {
                cost_micros: 120_000,
                ..usage(10, 1, 0, 0)
            },
            None,
        );
        assert_eq!(spend.label().as_deref(), Some("$0.12"));
        spend.add(&usage(10, 1, 0, 0), None);
        assert_eq!(spend.label(), None);
        assert_eq!(Spend::default().label(), None);
    }

    #[test]
    fn reads_openrouter_and_per_million_listings() {
        let openrouter = json!({"prompt": "0.000003", "completion": "0.000015", "input_cache_read": "0.0000003"});
        let price = price_from_listing(&openrouter).unwrap();
        assert!((price.input - 3.0).abs() < 1e-9 && (price.output - 15.0).abs() < 1e-9);
        assert!((price.cached_input.unwrap() - 0.3).abs() < 1e-9);
        let router = json!({"prompt": "-1", "completion": "-1"});
        assert_eq!(price_from_listing(&router), None);
        let hub = json!({"price_input_per_1m_usd": 0.6, "price_output_per_1m_usd": 1, "price_cache_read_per_1m_usd": 0.3});
        assert_eq!(price_from_listing(&hub).unwrap().cached_input, Some(0.3));
    }

    #[test]
    fn the_config_overrides_the_built_in_table() {
        assert_eq!(
            known_price("openai", "gpt-5.5", &Config::default()).map(|price| price.input),
            Some(5.0)
        );
        let config: Config =
            toml::from_str("[prices.\"openai/gpt-5.5\"]\ninput = 1.0\noutput = 2.0\n").unwrap();
        let price = known_price("openai", "gpt-5.5", &config).unwrap();
        assert_eq!((price.input, price.cached_input), (1.0, None));
        assert_eq!(known_price("openai", "unknown", &config), None);
    }
}
