//! How hard the model thinks, sent in the field each kind of server reads. The fields sit at the
//! top of the request, outside the messages, so changing the effort keeps the cached prefix.

use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Off,
    Low,
    Medium,
    High,
}

impl Effort {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "off" | "none" => Some(Self::Off),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// The `OpenAI` value: `none` turns thinking off.
    fn wire_value(self) -> &'static str {
        match self {
            Self::Off => "none",
            other => other.name(),
        }
    }
}

/// Where a server reads the effort.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReasoningField {
    /// `reasoning_effort`: `OpenAI`, Gemini, `DeepSeek` and Claude proxies.
    #[default]
    ReasoningEffort,
    /// `reasoning.effort`: `OpenRouter`.
    OpenRouter,
    /// `reasoning_effort` plus `chat_template_kwargs.enable_thinking`, which llama.cpp and
    /// LM Studio pass to the templates of Qwen and `DeepSeek` models.
    LocalTemplate,
}

pub fn apply(body: &mut Value, effort: Effort, field: ReasoningField) {
    match field {
        ReasoningField::ReasoningEffort => body["reasoning_effort"] = json!(effort.wire_value()),
        ReasoningField::OpenRouter => body["reasoning"] = json!({"effort": effort.wire_value()}),
        ReasoningField::LocalTemplate => {
            body["reasoning_effort"] = json!(effort.wire_value());
            body["chat_template_kwargs"] = json!({"enable_thinking": effort != Effort::Off});
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_server_gets_its_own_field() {
        let mut openai = json!({});
        apply(&mut openai, Effort::High, ReasoningField::ReasoningEffort);
        assert_eq!(openai, json!({"reasoning_effort": "high"}));
        let mut openrouter = json!({});
        apply(&mut openrouter, Effort::Off, ReasoningField::OpenRouter);
        assert_eq!(openrouter, json!({"reasoning": {"effort": "none"}}));
        let mut local = json!({});
        apply(&mut local, Effort::Off, ReasoningField::LocalTemplate);
        assert_eq!(
            local,
            json!({"reasoning_effort": "none", "chat_template_kwargs": {"enable_thinking": false}})
        );
        assert_eq!(Effort::parse("medium"), Some(Effort::Medium));
        assert_eq!(Effort::parse("max"), None);
    }
}
