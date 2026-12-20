use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use wick_wire::ImageBackend;

use crate::skills::Skills;
use crate::{Sandbox, Web};

#[derive(Debug, Clone)]
pub struct Limits {
    pub read_lines: usize,
    pub read_bytes: usize,
    pub bash_output_chars: usize,
    /// What an MCP tool may return before the middle is cut and saved to a file.
    pub mcp_output_chars: usize,
    pub bash_timeout_secs: u64,
    pub bash_timeout_max_secs: u64,
    pub web_output_chars: usize,
    pub web_timeout_secs: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            read_lines: 2000,
            read_bytes: 51_200,
            bash_output_chars: 12_000,
            mcp_output_chars: 12_000,
            bash_timeout_secs: 120,
            bash_timeout_max_secs: 600,
            web_output_chars: 20_000,
            web_timeout_secs: 30,
        }
    }
}

/// What the file looked like when the model last read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl Stamp {
    pub fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        Some(Self {
            modified: metadata.modified().ok(),
            len: metadata.len(),
        })
    }
}

pub struct ToolContext {
    pub root: PathBuf,
    pub limits: Limits,
    pub cancel: Arc<AtomicBool>,
    /// Where full `bash` outputs are kept.
    pub spill_dir: PathBuf,
    /// The skills found at the start of the session, for the `skill` tool.
    pub skills: Arc<Skills>,
    pub sandbox: Sandbox,
    /// Where `image_generate` makes images; `None` when it is not set up.
    pub images: Option<Arc<ImageBackend>>,
    /// Where copies of made images are kept for the model, as MCP images are.
    pub blobs: Option<PathBuf>,
    /// Web settings, the HTTP agents and the page cache, shared with subagents.
    pub web: Arc<Web>,
    reads: Mutex<HashMap<PathBuf, Stamp>>,
}

impl ToolContext {
    pub fn new(root: PathBuf, spill_dir: PathBuf) -> Self {
        Self {
            root,
            limits: Limits::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            spill_dir,
            skills: Arc::new(Skills::default()),
            sandbox: Sandbox::default(),
            images: None,
            blobs: None,
            web: Arc::new(Web::default()),
            reads: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }

    #[must_use]
    pub fn with_skills(mut self, skills: Arc<Skills>) -> Self {
        self.skills = skills;
        self
    }

    #[must_use]
    pub fn with_sandbox(mut self, sandbox: Sandbox) -> Self {
        self.sandbox = sandbox;
        self
    }

    #[must_use]
    pub fn with_images(mut self, images: Option<Arc<ImageBackend>>, blobs: PathBuf) -> Self {
        self.images = images;
        self.blobs = Some(blobs);
        self
    }

    #[must_use]
    pub fn with_web(mut self, web: Arc<Web>) -> Self {
        self.web = web;
        self
    }

    pub fn resolve(&self, path: &str) -> PathBuf {
        let path = Path::new(path);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        }
    }

    pub fn remember_read(&self, path: &Path) {
        if let (Some(stamp), Ok(mut reads)) = (Stamp::of(path), self.reads.lock()) {
            reads.insert(path.to_path_buf(), stamp);
        }
    }

    /// H2: an existing file may be changed only after it was read, and only if
    /// nobody changed it since.
    pub fn check_fresh(&self, path: &Path) -> Result<(), String> {
        let Some(now) = Stamp::of(path) else {
            return Ok(());
        };
        let known = self
            .reads
            .lock()
            .ok()
            .and_then(|reads| reads.get(path).copied());
        match known {
            None => Err(format!("read {} before changing it", self.show(path))),
            Some(stamp) if stamp != now => Err(format!(
                "{} changed since you read it; read it again",
                self.show(path)
            )),
            Some(_) => Ok(()),
        }
    }

    pub fn show(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }
}
