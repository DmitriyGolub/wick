//! The few Telegram Bot API methods remote control needs, as JSON over HTTPS, and one file
//! upload as a multipart form.

use std::time::Duration;

use serde_json::{Value, json};
use wick_wire::Client;

pub const API: &str = "https://api.telegram.org";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const RATE_RETRIES: u32 = 2;
const LONGEST_WAIT_SECONDS: u64 = 30;
const CODE_RATE_LIMITED: i64 = 429;
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(60);
const BOUNDARY: &str = "wick-telegram-file-boundary-7f3a9c";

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

    /// Replaces the text of a sent message; its buttons go away unless `keyboard` is given.
    pub fn edit(
        &self,
        chat: i64,
        message: i64,
        html: &str,
        keyboard: Option<Value>,
    ) -> Result<(), TelegramError> {
        let mut body = json!({
            "chat_id": chat,
            "message_id": message,
            "text": html,
            "parse_mode": "HTML",
            "link_preview_options": {"is_disabled": true},
        });
        if let Some(keyboard) = keyboard {
            body["reply_markup"] = keyboard;
        }
        self.call("editMessageText", &body, REQUEST_TIMEOUT)
            .map(|_| ())
    }

    /// Streams a part of a message that is still being written; Telegram shows it for a while
    /// and replaces it when a message comes.
    pub fn draft(&self, chat: i64, draft: i64, html: &str) -> Result<(), TelegramError> {
        let body = json!({
            "chat_id": chat,
            "draft_id": draft,
            "text": html,
            "parse_mode": "HTML",
        });
        self.call("sendMessageDraft", &body, REQUEST_TIMEOUT)
            .map(|_| ())
    }

    pub fn delete(&self, chat: i64, message: i64) -> Result<(), TelegramError> {
        let body = json!({"chat_id": chat, "message_id": message});
        self.call("deleteMessage", &body, REQUEST_TIMEOUT)
            .map(|_| ())
    }

    /// Puts one emoji under a message; Telegram allows only emoji from its reaction list.
    pub fn react(&self, chat: i64, message: i64, emoji: &str) -> Result<(), TelegramError> {
        let body = json!({
            "chat_id": chat,
            "message_id": message,
            "reaction": [{"type": "emoji", "emoji": emoji}],
        });
        self.call("setMessageReaction", &body, REQUEST_TIMEOUT)
            .map(|_| ())
    }

    /// Shows "typing…" in the chat for up to five seconds.
    pub fn typing(&self, chat: i64) -> Result<(), TelegramError> {
        let body = json!({"chat_id": chat, "action": "typing"});
        self.call("sendChatAction", &body, REQUEST_TIMEOUT)
            .map(|_| ())
    }

    /// The commands Telegram shows in the chat's menu, as `(name, description)`.
    pub fn set_commands(&self, commands: &[(&str, &str)]) -> Result<(), TelegramError> {
        let list: Vec<Value> = commands
            .iter()
            .map(|(name, description)| json!({"command": name, "description": description}))
            .collect();
        self.call("setMyCommands", &json!({"commands": list}), REQUEST_TIMEOUT)
            .map(|_| ())
    }

    /// Sends `contents` as a file named `name`, with an HTML caption.
    pub fn send_document(
        &self,
        chat: i64,
        name: &str,
        contents: &[u8],
        caption: &str,
    ) -> Result<i64, TelegramError> {
        let fields = [
            ("chat_id", chat.to_string()),
            ("caption", caption.to_owned()),
            ("parse_mode", "HTML".to_owned()),
        ];
        let (content_type, body) = multipart(&fields, name, contents);
        let url = format!("{}/bot{}/sendDocument", self.api, self.token);
        let reply = self
            .client
            .post_bytes(&url, &content_type, &body, UPLOAD_TIMEOUT)
            .map_err(|error| TelegramError {
                message: format!("network: {}", self.hide_token(&error)),
                fatal: false,
            })?;
        if reply["ok"] != true {
            return Err(refusal(&reply));
        }
        Ok(reply["result"]["message_id"].as_i64().unwrap_or_default())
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

/// A `multipart/form-data` body with text `fields` and one file under `document`.
fn multipart(fields: &[(&str, String)], name: &str, contents: &[u8]) -> (String, Vec<u8>) {
    let mut body = Vec::new();
    for (field, value) in fields {
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\ncontent-disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    let file_name: String = name
        .chars()
        .filter(|character| !matches!(character, '"' | '\r' | '\n' | '\\'))
        .collect();
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\ncontent-disposition: form-data; name=\"document\"; filename=\"{file_name}\"\r\ncontent-type: text/plain; charset=utf-8\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(contents);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
}

fn refusal(reply: &Value) -> TelegramError {
    let description = reply["description"].as_str().unwrap_or("no description");
    let (message, fatal) = match reply["error_code"].as_i64() {
        Some(401 | 404) => (
            "Telegram refused the bot token; run wick login telegram again".to_owned(),
            true,
        ),
        Some(409) if description.contains("webhook") => (
            "this bot has a webhook, so wick cannot read its messages; delete the webhook or use another bot".to_owned(),
            true,
        ),
        Some(409) => (
            "another wick took over this bot; the newest /remote wins, /remote here takes it back".to_owned(),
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
        let taken = refusal(&json!({"ok": false, "error_code": 409,
            "description": "Conflict: terminated by other getUpdates request"}));
        assert!(taken.fatal && taken.message.contains("another wick took over"));
        let hooked = refusal(&json!({"ok": false, "error_code": 409,
            "description": "Conflict: can't use getUpdates method while webhook is active"}));
        assert!(hooked.message.contains("webhook"));
        let other = refusal(&json!({"ok": false, "error_code": 400, "description": "bad"}));
        assert_eq!(other.message, "Telegram: bad");
        assert!(!other.fatal);
    }
}
