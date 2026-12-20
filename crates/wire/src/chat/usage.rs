//! Token counts from the usage shapes servers send: `OpenAI` and `OpenRouter`
//! (`prompt_tokens_details`), `DeepSeek` (`prompt_cache_hit_tokens`) and Anthropic
//! (`cache_read_input_tokens`, `input_tokens` without the cached part).

use serde_json::Value;

use crate::Usage;

pub fn usage_from(usage: &Value) -> Usage {
    let details = &usage["prompt_tokens_details"];
    let cache_read = largest(&[
        &details["cached_tokens"],
        &usage["cached_tokens"],
        &usage["cache_read_input_tokens"],
        &usage["prompt_cache_hit_tokens"],
    ]);
    let claude_writes = count(&usage["claude_cache_creation_5_m_tokens"])
        + count(&usage["claude_cache_creation_1_h_tokens"]);
    let cache_write = largest(&[
        &details["cache_write_tokens"],
        &details["created_cache_tokens"],
        &usage["cache_write_tokens"],
        &usage["cache_creation_input_tokens"],
    ])
    .max(claude_writes);
    let input = match usage["prompt_tokens"].as_u64() {
        Some(prompt) => prompt.saturating_sub(cache_read),
        None => count(&usage["input_tokens"]) + cache_write,
    };
    let output = usage["completion_tokens"]
        .as_u64()
        .unwrap_or_else(|| count(&usage["output_tokens"]));
    Usage {
        input,
        output,
        cache_read,
        cache_write: cache_write.min(input),
    }
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn largest(values: &[&Value]) -> u64 {
    values.iter().map(|value| count(value)).max().unwrap_or(0)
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
        }
    }

    #[test]
    fn reads_openai_and_openrouter_shapes() {
        let openai = json!({"prompt_tokens": 1000, "completion_tokens": 20, "prompt_tokens_details": {"cached_tokens": 800}});
        assert_eq!(usage_from(&openai), usage(200, 20, 800, 0));
        let openrouter = json!({"prompt_tokens": 1000, "completion_tokens": 20, "prompt_tokens_details": {"cached_tokens": 0, "cache_write_tokens": 900}});
        assert_eq!(usage_from(&openrouter), usage(1000, 20, 0, 900));
    }

    #[test]
    fn reads_deepseek_and_anthropic_shapes() {
        let deepseek = json!({"prompt_tokens": 1000, "completion_tokens": 5, "prompt_cache_hit_tokens": 640, "prompt_cache_miss_tokens": 360});
        assert_eq!(usage_from(&deepseek), usage(360, 5, 640, 0));
        let anthropic = json!({"input_tokens": 50, "output_tokens": 7, "cache_read_input_tokens": 3000, "cache_creation_input_tokens": 400});
        assert_eq!(usage_from(&anthropic), usage(450, 7, 3000, 400));
    }

    #[test]
    fn reads_the_claudehub_shape() {
        let hub = json!({"cache_write_tokens": 155, "cached_tokens": 5632, "completion_tokens": 5, "prompt_tokens": 5787, "prompt_tokens_details": {"cached_tokens": 5632}});
        assert_eq!(usage_from(&hub), usage(155, 5, 5632, 155));
    }
}
