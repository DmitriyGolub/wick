use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use wick_wire::{ContentBlock, Message, Role, Usage};

use crate::Agent;
use crate::environment::{SessionFacts, session_facts, with_session_facts};
use crate::redact;

const TITLE_CHARS: usize = 60;
/// How many sessions a printed list shows.
pub const LISTED: usize = 10;

/// A saved conversation as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub path: PathBuf,
    pub id: String,
    pub title: String,
    pub messages: usize,
    /// Every prompt typed in it, one per line, for a search to find it by.
    pub prompts: String,
    /// When the conversation last changed.
    pub modified: Option<std::time::SystemTime>,
}

/// Append-only JSONL session: one entry per line, each synced to disk. The file appears with
/// the first entry, so a session nothing was said in leaves nothing behind.
pub struct SessionLog {
    file: Option<File>,
    lock: Option<File>,
    header: Option<Value>,
    pub path: PathBuf,
    last_entry: Option<String>,
    counter: u64,
}

impl SessionLog {
    pub fn create(directory: &Path, id: &str, header: Value) -> std::io::Result<Self> {
        let path = directory.join(format!("{id}.jsonl"));
        if path.exists() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{} already exists", path.display()),
            ));
        }
        let mut header = header;
        header["type"] = json!("session");
        header["schema"] = json!(1);
        header["id"] = json!(id);
        Ok(Self {
            file: None,
            lock: None,
            header: Some(header),
            path,
            last_entry: None,
            counter: 0,
        })
    }

    /// Whether the file exists: something was recorded in it.
    pub fn is_saved(&self) -> bool {
        self.file.is_some()
    }

    /// Opens an existing session to add to it; entry ids go on from the last one.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let counter = text
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|entry| entry["id"].as_str()?.strip_prefix('e')?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        let lock = held_alone(path)?;
        let file = OpenOptions::new().append(true).open(path)?;
        Ok(Self {
            file: Some(file),
            lock: Some(lock),
            header: None,
            path: path.to_owned(),
            last_entry: (counter > 0).then(|| format!("e{counter}")),
            counter,
        })
    }

    /// Keeps the date and git state of `system` in the header while it is not written yet, so
    /// a resumed session can send the same prompt.
    pub fn describe_prompt(&mut self, system: &str) {
        let (Some(header), Some(facts)) = (&mut self.header, session_facts(system)) else {
            return;
        };
        header["prompt"] = json!({"project": facts.project, "git": facts.git});
    }

    /// Records that the conversation went back to its first `keep` messages.
    pub fn rewind(&mut self, keep: usize) -> std::io::Result<()> {
        self.entry(json!({"type": "rewind", "keep": keep}))
    }

    /// Names the conversation; the last name wins in lists.
    pub fn rename(&mut self, name: &str) -> std::io::Result<()> {
        self.entry(json!({"type": "name", "name": name}))
    }

    /// Records that everything before was replaced by these messages.
    pub fn compaction(&mut self, messages: &[Message], tokens_before: u64) -> std::io::Result<()> {
        self.entry(
            json!({"type": "compaction", "messages": messages, "tokens_before": tokens_before}),
        )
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
        if self.file.is_none() {
            self.file = Some(self.start_file()?);
        }
        match self.file.as_mut() {
            Some(file) => write_synced(file, value),
            None => Ok(()),
        }
    }

    /// Creates the file with its header line on the first entry.
    fn start_file(&mut self) -> std::io::Result<File> {
        if let Some(directory) = self.path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        let lock = held_alone(&self.path)?;
        let mut file = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&self.path)?;
        self.lock = Some(lock);
        if let Some(header) = self.header.take() {
            write_synced(&mut file, &header)?;
        }
        Ok(file)
    }
}

/// Locks the session for this process while it writes to it, so a second wick that continues
/// the same session cannot interleave its messages with this one's. The lock is a file beside
/// the log, not the log itself: Windows locks are mandatory and would keep `/resume` and other
/// readers out of a live session.
fn held_alone(path: &Path) -> std::io::Result<File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(std::fs::TryLockError::WouldBlock) => Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "it is open in another wick; wait until that one ends, or start a new conversation",
        )),
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

fn write_synced(file: &mut File, value: &Value) -> std::io::Result<()> {
    let line = redact::secrets(&value.to_string());
    file.write_all(line.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_data()
}

/// The conversation a session file ends with, after its rewinds and compactions. A torn last
/// line from a crash is skipped.
pub fn read_messages(path: &Path) -> std::io::Result<Vec<Message>> {
    let text = std::fs::read_to_string(path)?;
    let mut messages: Vec<Message> = Vec::new();
    for entry in text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        match entry["type"].as_str() {
            Some("message") => {
                if let Ok(message) = serde_json::from_value(entry["message"].clone()) {
                    messages.push(message);
                }
            }
            Some("rewind") => {
                let keep = entry["keep"].as_u64().unwrap_or(0);
                messages.truncate(usize::try_from(keep).unwrap_or(usize::MAX));
            }
            Some("compaction") => {
                if let Ok(kept) = serde_json::from_value(entry["messages"].clone()) {
                    messages = kept;
                }
            }
            _ => {}
        }
    }
    Ok(messages)
}

/// Sessions in a project folder with at least one message, newest first.
pub fn list(directory: &Path) -> Vec<Saved> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    paths.sort();
    paths.reverse();
    paths
        .into_iter()
        .filter_map(|path| describe(&path))
        .collect()
}

/// The name the conversation was last given with `/rename`, if any.
pub fn read_name(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| entry["type"] == "name")
        .find_map(|entry| entry["name"].as_str().map(str::to_owned))
}

fn describe(path: &Path) -> Option<Saved> {
    let messages = read_messages(path).ok()?;
    if messages.is_empty() {
        return None;
    }
    let prompts: Vec<&str> = messages
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::Text { text } if !crate::permissions::is_wick_note(text) => {
                Some(text.as_str())
            }
            _ => None,
        })
        .collect();
    let first_prompt = || {
        prompts
            .first()
            .and_then(|text| text.lines().next())
            .unwrap_or_default()
            .to_owned()
    };
    let title = read_name(path).unwrap_or_else(first_prompt);
    Some(Saved {
        id: path.file_stem()?.to_string_lossy().into_owned(),
        path: path.to_owned(),
        title: title.chars().take(TITLE_CHARS).collect(),
        messages: messages.len(),
        prompts: prompts.join("\n"),
        modified: std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok(),
    })
}

/// Copies the conversation at `path` into a new session `id` in the same folder, named `name`.
/// The copy keeps every entry, so it continues where the original stands now.
pub fn fork(path: &Path, id: &str, name: &str) -> std::io::Result<PathBuf> {
    let text = std::fs::read_to_string(path)?;
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let copy = directory.join(format!("{id}.jsonl"));
    let mut lines = text.lines();
    let mut header: Value = lines
        .next()
        .and_then(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| json!({"type": "session", "schema": 1}));
    header["forked_from"] = header["id"].clone();
    header["id"] = json!(id);
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&copy)?;
    file.write_all(format!("{header}\n").as_bytes())?;
    for line in lines {
        file.write_all(line.as_bytes())?;
        file.write_all(b"\n")?;
    }
    file.sync_data()?;
    SessionLog::open(&copy)?.rename(name)?;
    Ok(copy)
}

/// Removes a saved conversation and the files of turns `/undo` and its lock kept next to it.
pub fn delete(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)?;
    let _ = std::fs::remove_file(path.with_extension("undo.json"));
    let _ = std::fs::remove_file(path.with_extension("lock"));
    Ok(())
}

/// Characters of an id that pick a session; shorter starts match too many.
pub const ID_PREFIX_MIN: usize = 6;

/// A session by its number in the list (1 is the newest) or by the start of its id, at least
/// `ID_PREFIX_MIN` characters of it.
pub fn find(directory: &Path, wanted: &str) -> Option<Saved> {
    let saved = list(directory);
    if wanted.len() < ID_PREFIX_MIN
        && let Ok(number) = wanted.parse::<usize>()
    {
        return (1..=saved.len())
            .contains(&number)
            .then(|| saved.into_iter().nth(number - 1))
            .flatten();
    }
    if wanted.chars().count() < ID_PREFIX_MIN {
        return None;
    }
    saved
        .into_iter()
        .find(|session| session.id.starts_with(wanted))
}

/// Loads a saved conversation into the agent and keeps writing to the same file. The fresh,
/// still empty session file it replaces is removed.
pub fn resume(agent: &mut Agent, saved: &Saved) -> std::io::Result<()> {
    let messages = read_messages(&saved.path)?;
    if agent
        .session
        .as_ref()
        .is_some_and(|current| current.path == saved.path)
    {
        agent.session = None;
    }
    let log = SessionLog::open(&saved.path)?;
    if let Some(empty) = agent.session.replace(log)
        && read_messages(&empty.path).is_ok_and(|messages| messages.is_empty())
    {
        let _ = std::fs::remove_file(&empty.path);
    }
    agent.history = messages;
    if let Some(facts) = saved_facts(&saved.path) {
        agent.system = with_session_facts(&agent.system, &facts);
    }
    agent.cache.forget();
    Ok(())
}

/// The date and git state the session's prompt started with, from its header.
fn saved_facts(path: &Path) -> Option<SessionFacts> {
    let text = std::fs::read_to_string(path).ok()?;
    let header: Value = serde_json::from_str(text.lines().next()?).ok()?;
    let prompt = &header["prompt"];
    Some(SessionFacts {
        project: prompt["project"].as_str()?.to_owned(),
        git: prompt["git"].as_str()?.to_owned(),
    })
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

    #[test]
    fn finds_by_number_in_the_list_or_by_a_long_enough_id() {
        let directory = std::env::temp_dir().join(format!("wick-find-{}", std::process::id()));
        for id in ["20261220-101010-aa", "20261221-101010-bb"] {
            let mut log = SessionLog::create(&directory, id, json!({})).unwrap();
            log.message(&Message::user_text(id), None, None).unwrap();
        }
        let id = |wanted: &str| find(&directory, wanted).map(|saved| saved.id);
        assert_eq!(id("1").as_deref(), Some("20261221-101010-bb"));
        assert_eq!(id("2").as_deref(), Some("20261220-101010-aa"));
        assert_eq!(id("3"), None);
        assert_eq!(id("2026"), None);
        assert_eq!(id("20261220").as_deref(), Some("20261220-101010-aa"));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_fork_continues_from_the_same_messages_under_a_new_name() {
        let directory = std::env::temp_dir().join(format!("wick-fork-{}", std::process::id()));
        let mut log = SessionLog::create(&directory, "s4", json!({"cwd": "/work"})).unwrap();
        log.message(&Message::user_text("fix auth"), None, None)
            .unwrap();
        log.message(&Message::user_text("and the tests"), None, None)
            .unwrap();
        let copy = fork(&log.path, "s5", "fork of fix auth").unwrap();
        let described = describe(&copy).unwrap();
        assert_eq!(described.id, "s5");
        assert_eq!(described.title, "fork of fix auth");
        assert_eq!(described.prompts, "fix auth\nand the tests");
        assert_eq!(read_messages(&copy).unwrap().len(), 2);
        let header = std::fs::read_to_string(&copy).unwrap();
        assert!(
            header
                .lines()
                .next()
                .unwrap()
                .contains("\"forked_from\":\"s4\"")
        );
        assert_eq!(describe(&log.path).unwrap().title, "fix auth");
        assert!(fork(&log.path, "s5", "again").is_err());
        delete(&copy).unwrap();
        assert_eq!(list(&directory).len(), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn the_file_appears_with_the_first_message() {
        let directory = std::env::temp_dir().join(format!("wick-lazy-{}", std::process::id()));
        let mut log = SessionLog::create(&directory, "s3", json!({"cwd": "/work"})).unwrap();
        assert!(!log.path.exists() && !log.is_saved());
        log.message(&Message::user_text("hi"), None, None).unwrap();
        assert!(log.is_saved());
        let text = std::fs::read_to_string(&log.path).unwrap();
        assert!(
            text.lines()
                .next()
                .unwrap()
                .contains("\"type\":\"session\"")
        );
        assert_eq!(read_messages(&log.path).unwrap().len(), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reopened_session_keeps_rewinds_and_compactions() {
        let directory = std::env::temp_dir().join(format!("wick-reopen-{}", std::process::id()));
        let mut created = SessionLog::create(&directory, "s2", json!({})).unwrap();
        created
            .message(&Message::user_text("one"), None, None)
            .unwrap();
        let path = created.path.clone();
        assert!(
            SessionLog::open(&path).is_err_and(|error| error.to_string().contains("another wick"))
        );
        drop(created);
        let mut log = SessionLog::open(&path).unwrap();
        for text in ["two", "three"] {
            log.message(&Message::user_text(text), None, None).unwrap();
        }
        log.rewind(2).unwrap();
        assert_eq!(read_messages(&path).unwrap().len(), 2);
        assert_eq!(describe(&path).unwrap().title, "one");
        log.rename("auth fix").unwrap();
        assert_eq!(read_messages(&path).unwrap().len(), 2);
        assert_eq!(describe(&path).unwrap().title, "auth fix");
        drop(log);
        let mut log = SessionLog::open(&path).unwrap();
        log.compaction(&[Message::user_text("summary")], 900)
            .unwrap();
        log.message(&Message::user_text("four"), None, None)
            .unwrap();
        assert_eq!(
            read_messages(&path).unwrap(),
            [Message::user_text("summary"), Message::user_text("four")]
        );
        let last = std::fs::read_to_string(&path).unwrap();
        assert!(last.lines().last().unwrap().contains("\"id\":\"e7\""));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
