use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use crate::skills::Skills;
use crate::{Media, Sandbox, Web};

#[derive(Debug, Clone)]
pub struct Limits {
    pub read_lines: usize,
    pub read_bytes: usize,
    pub bash_output_chars: usize,
    /// What an MCP tool may return before the middle is cut and saved to a file.
    pub mcp_output_chars: usize,
    /// How long a `bash` call waits before a command that still runs becomes a job and the
    /// call returns; the model may pass its own `wait`. Nothing is killed for taking long.
    pub bash_yield_secs: u64,
    /// The longest `bash_output` waits for a job in one call.
    pub job_wait_max_secs: u64,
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
            bash_yield_secs: 120,
            job_wait_max_secs: 600,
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

#[derive(Clone)]
pub struct ToolContext {
    pub root: PathBuf,
    pub limits: Limits,
    pub cancel: Arc<AtomicBool>,
    /// Where full `bash` outputs are kept.
    pub spill_dir: PathBuf,
    /// The skills found at the start of the session, for the `skill` tool.
    pub skills: Arc<Skills>,
    pub sandbox: Sandbox,
    /// Where `image_generate` and `video_generate` make media; set once wick knows what the
    /// configured models can make, which may be after the session started.
    pub media: Arc<OnceLock<Media>>,
    /// What a long tool is doing now, such as `generating 40%`, for the running tool line.
    pub progress: Arc<Mutex<String>>,
    /// Where copies of made images are kept for the model, as MCP images are.
    pub blobs: Option<PathBuf>,
    /// Web settings, the HTTP agents and the page cache, shared with subagents.
    pub web: Arc<Web>,
    /// The browser the `browser` tool drives, shared with subagents.
    pub browser: Arc<crate::browser::Browser>,
    /// Commands started with `run_in_background`.
    pub jobs: Arc<crate::jobs::Jobs>,
    /// The steps the model listed with `plan`, for the interface to show.
    pub plan: Arc<Mutex<Vec<crate::plan::Item>>>,
    reads: Arc<Mutex<HashMap<PathBuf, Stamp>>>,
    /// Folders added with `/add-dir`, writable inside the sandbox like the project.
    added: Arc<Mutex<Vec<PathBuf>>>,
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
            media: Arc::default(),
            progress: Arc::default(),
            blobs: None,
            web: Arc::new(Web::default()),
            browser: Arc::default(),
            jobs: Arc::default(),
            plan: Arc::default(),
            reads: Arc::default(),
            added: Arc::default(),
        }
    }

    #[must_use]
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }

    /// The same tools and file stamps, stopped by `cancel` instead: a subagent's own flag.
    #[must_use]
    pub fn stopped_by(&self, cancel: &Arc<AtomicBool>) -> Self {
        self.clone().with_cancel(Arc::clone(cancel))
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
    pub fn with_media(mut self, media: Arc<OnceLock<Media>>, blobs: PathBuf) -> Self {
        self.media = media;
        self.blobs = Some(blobs);
        self
    }

    #[must_use]
    pub fn with_web(mut self, web: Arc<Web>) -> Self {
        self.web = web;
        self
    }

    /// The browser, also listed with the background jobs while it runs.
    #[must_use]
    pub fn with_browser(mut self, browser: Arc<crate::browser::Browser>) -> Self {
        self.jobs
            .add_resource(Arc::clone(&browser) as Arc<dyn crate::jobs::Resource>);
        self.browser = browser;
        self
    }

    /// Tells the interface what a long tool is doing; an empty text clears it.
    pub fn report_progress(&self, text: &str) {
        if let Ok(mut progress) = self.progress.lock() {
            text.clone_into(&mut progress);
        }
    }

    /// The path in the project; a relative path that spells the project's own absolute path
    /// without its first `/`, as `Users/me/app/src/a.ts`, which small models write, means
    /// that absolute path.
    pub fn resolve(&self, path: &str) -> PathBuf {
        let path = Path::new(path);
        if path.is_absolute() {
            return path.to_path_buf();
        }
        let root_without_slash = self
            .root
            .strip_prefix(Path::new(std::path::MAIN_SEPARATOR_STR))
            .ok()
            .filter(|rest| rest.components().count() > 1);
        match root_without_slash.and_then(|rest| path.strip_prefix(rest).ok()) {
            Some(inside) => self.root.join(inside),
            None => self.root.join(path),
        }
    }

    /// Lets sandboxed commands write in `folder` too, for the rest of the session.
    pub fn add_directory(&self, folder: PathBuf) {
        if let Ok(mut added) = self.added.lock()
            && !added.contains(&folder)
        {
            added.push(folder);
        }
    }

    pub fn added_directories(&self) -> Vec<PathBuf> {
        self.added
            .lock()
            .map_or_else(|_| Vec::new(), |added| added.clone())
    }

    pub fn remember_read(&self, path: &Path) {
        if let (Some(stamp), Ok(mut reads)) = (Stamp::of(path), self.reads.lock()) {
            reads.insert(path.to_path_buf(), stamp);
        }
    }

    /// Whether the model read `path` in this session, changed since or not.
    pub fn was_read(&self, path: &Path) -> bool {
        self.reads
            .lock()
            .is_ok_and(|reads| reads.contains_key(path))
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
            None => Err(format!(
                "read {} with the read tool before changing it; output of bash does not count",
                self.show(path)
            )),
            Some(stamp) if stamp != now => Err(format!(
                "{} changed since you read it; read it again",
                self.show(path)
            )),
            Some(_) => Ok(()),
        }
    }

    pub fn show(&self, path: &Path) -> String {
        crate::slashed(path.strip_prefix(&self.root).unwrap_or(path))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_project_path_without_its_first_slash_is_the_project_path() {
        let context = ToolContext::new(PathBuf::from("/work/games/app"), PathBuf::from("/spill"));
        assert_eq!(
            context.resolve("work/games/app/src/a.ts"),
            Path::new("/work/games/app/src/a.ts")
        );
        assert_eq!(
            context.resolve("src/a.ts"),
            Path::new("/work/games/app/src/a.ts")
        );
        assert_eq!(
            context.resolve("work/other/a.ts"),
            Path::new("/work/games/app/work/other/a.ts")
        );
        assert_eq!(context.resolve("/etc/hosts"), Path::new("/etc/hosts"));
    }
}
