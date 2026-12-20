use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use wick_wire::{Message, Usage};

use crate::redact;

/// Append-only JSONL session: one entry per line, each synced to disk.
pub struct SessionLog {
    file: File,
    pub path: PathBuf,
    last_entry: Option<String>,
    counter: u64,
}

impl SessionLog {
    pub fn create(directory: &Path, id: &str, header: Value) -> std::io::Result<Self> {
        std::fs::create_dir_all(directory)?;
        let path = directory.join(format!("{id}.jsonl"));
        let file = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&path)?;
        let mut log = Self {
            file,
            path,
            last_entry: None,
            counter: 0,
        };
        let mut header = header;
        header["type"] = json!("session");
        header["schema"] = json!(1);
        header["id"] = json!(id);
        log.write_line(&header)?;
        Ok(log)
    }

    pub fn message(
        &mut self,
        message: &Message,
        usage: Option<Usage>,
        model: Option<&str>,
    ) -> std::io::Result<()> {
        let mut entry = json!({"type": "message", "message": message});
        if let Some(usage) = usage {
            entry["usage"] = json!(usage);
        }
        if let Some(model) = model {
            entry["model"] = json!(model);
        }
        self.entry(entry)
    }

    fn entry(&mut self, mut entry: Value) -> std::io::Result<()> {
        self.counter += 1;
        let id = format!("e{}", self.counter);
        entry["id"] = json!(id);
        entry["parent"] = json!(self.last_entry);
        self.write_line(&entry)?;
        self.last_entry = Some(id);
        Ok(())
    }

    fn write_line(&mut self, value: &Value) -> std::io::Result<()> {
        let line = redact::secrets(&value.to_string());
        self.file.write_all(line.as_bytes())?;
        self.file.write_all(b"\n")?;
        self.file.sync_data()
    }
}

/// Messages from a session file. A torn last line from a crash is skipped.
pub fn read_messages(path: &Path) -> std::io::Result<Vec<Message>> {
    let text = std::fs::read_to_string(path)?;
    Ok(text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| entry["type"] == "message")
        .filter_map(|entry| serde_json::from_value(entry["message"].clone()).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_torn_last_line_and_links_entries() {
        let directory = std::env::temp_dir().join(format!("wick-session-{}", std::process::id()));
        let mut log = SessionLog::create(&directory, "s1", json!({"cwd": "/work"})).unwrap();
        log.message(&Message::user_text("hi"), None, None).unwrap();
        log.message(&Message::user_text("again"), None, None)
            .unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&log.path)
            .unwrap()
            .write_all(b"{\"type\":\"mess")
            .unwrap();
        assert_eq!(read_messages(&log.path).unwrap().len(), 2);
        let text = std::fs::read_to_string(&log.path).unwrap();
        assert!(text.lines().nth(2).unwrap().contains("\"parent\":\"e1\""));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
