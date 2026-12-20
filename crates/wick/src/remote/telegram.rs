//! The few Telegram Bot API methods remote control needs, as JSON over HTTPS.

use std::time::Duration;

use serde_json::{Value, json};
use wick_wire::Client;

pub const API: &str = "https://api.telegram.org";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const RATE_RETRIES: u32 = 2;
const LONGEST_WAIT_SECONDS: u64 = 30;
const CODE_RATE_LIMITED: i64 = 429;

/// Why a call failed; a fatal error will not go away by asking again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramError {
    pub message: String,
    pub fatal: bool,
}

#[derive(Clone)]
pub struct Telegram {
    client: Client,
    api: String,
    token: String,
}

impl Telegram {
    pub fn new(api: &str, token: &str) -> Self {
        Self {
            client: Client::new(),
            api: api.trim_end_matches('/').to_owned(),
            token: token.to_owned(),
        }
    }

    /// The bot's `@username`.
    pub fn bot_name(&self) -> Result<String, TelegramError> {
        let bot = self.call("getMe", &json!({}), REQUEST_TIMEOUT)?;
        Ok(format!("@{}", bot["username"].as_str().unwrap_or("bot")))
    }

    /// Updates after `offset`, waiting up to `wait_seconds` for the first one.
    pub fn updates(&self, offset: i64, wait_seconds: u64) -> Result<Vec<Value>, TelegramError> {
        let body = json!({
            "offset": offset,
            "timeout": wait_seconds,
            "allowed_updates": ["message", "callback_query"],
        });
        let timeout = REQUEST_TIMEOUT + Duration::from_secs(wait_seconds);
        let result = self.call("getUpdates", &body, timeout)?;
        Ok(result.as_array().cloned().unwrap_or_default())
    }

    /// Sends HTML text, with buttons under it when `keyboard` is given; returns its id.
    pub fn send(
        &self,
        chat: i64,
        html: &str,
        keyboard: Option<Value>,
    ) -> Result<i64, TelegramError> {
        let mut body = json!({
            "chat_id": chat,
            "text": html,
            "parse_mode": "HTML",
            "link_preview_options": {"is_disabled": true},
        });
        if let Some(keyboard) = keyboard {
            body["reply_markup"] = keyboard;
        }
        let message = self.call("sendMessage", &body, REQUEST_TIMEOUT)?;
        Ok(message["message_id"].as_i64().unwrap_or_default())
    }

    /// Replaces the text of a sent message; its buttons go away.
    pub fn edit(&self, chat: i64, message: i64, html: &str) -> Result<(), TelegramError> {
        let body = json!({
            "chat_id": chat,
            "message_id": message,
            "text": html,
            "parse_mode": "HTML",
            "link_preview_options": {"is_disabled": true},
        });
        self.call("editMessageText", &body, REQUEST_TIMEOUT)
            .map(|_| ())
    }

    /// Stops the spinner on a pressed button and shows `text` for a moment.
    pub fn answer_button(&self, query: &str, text: &str) -> Result<(), TelegramError> {
        let body = json!({"callback_query_id": query, "text": text});
        self.call("answerCallbackQuery", &body, REQUEST_TIMEOUT)
            .map(|_| ())
    }

    fn call(&self, method: &str, body: &Value, timeout: Duration) -> Result<Value, TelegramError> {
        let url = format!("{}/bot{}/{method}", self.api, self.token);
        let mut attempt = 0;
        loop {
            let reply = self
                .client
                .post_json(&url, body, timeout)
                .map_err(|error| TelegramError {
                    message: format!("network: {}", self.hide_token(&error)),
                    fatal: false,
                })?;
            if reply["ok"] == true {
                return Ok(reply["result"].clone());
            }
            let wait = reply["parameters"]["retry_after"].as_u64();
            if reply["error_code"].as_i64() == Some(CODE_RATE_LIMITED) && attempt < RATE_RETRIES {
                attempt += 1;
                let seconds = wait.unwrap_or(1).min(LONGEST_WAIT_SECONDS);
                std::thread::sleep(Duration::from_secs(seconds));
                continue;
            }
            return Err(refusal(&reply));
        }
    }

    fn hide_token(&self, text: &str) -> String {
        if self.token.is_empty() {
            return text.to_owned();
        }
        text.replace(&self.token, "<token>")
    }
}

fn refusal(reply: &Value) -> TelegramError {
    let description = reply["description"].as_str().unwrap_or("no description");
    let (message, fatal) = match reply["error_code"].as_i64() {
        Some(401 | 404) => (
            "Telegram refused the bot token; run wick login telegram again".to_owned(),
            true,
        ),
        Some(409) => (
            "another program reads this bot's updates (a webhook or a second wick); stop it or use another bot".to_owned(),
            true,
        ),
        _ => (format!("Telegram: {description}"), false),
    };
    TelegramError { message, fatal }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_token_and_a_conflict_are_fatal() {
        let refused =
            refusal(&json!({"ok": false, "error_code": 401, "description": "Unauthorized"}));
        assert!(refused.fatal && refused.message.contains("wick login telegram"));
        assert!(refusal(&json!({"ok": false, "error_code": 409})).fatal);
        let other = refusal(&json!({"ok": false, "error_code": 400, "description": "bad"}));
        assert_eq!(other.message, "Telegram: bad");
        assert!(!other.fatal);
    }
}
