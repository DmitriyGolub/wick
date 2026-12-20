use std::path::PathBuf;

/// Where wick keeps its config and its state.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config: PathBuf,
    pub state: PathBuf,
}

impl Paths {
    pub fn detect() -> Self {
        if let Some(home) = env_path("WICK_HOME") {
            return Self {
                config: home.join("config"),
                state: home.join("state"),
            };
        }
        if cfg!(windows) {
            let roaming = env_path("APPDATA").unwrap_or_else(|| PathBuf::from("."));
            let local = env_path("LOCALAPPDATA").unwrap_or_else(|| roaming.clone());
            return Self {
                config: roaming.join("wick"),
                state: local.join("wick"),
            };
        }
        let home = env_path("HOME").unwrap_or_else(|| PathBuf::from("."));
        let config = env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let state = env_path("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local/state"));
        Self {
            config: config.join("wick"),
            state: state.join("wick"),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config.join("config.toml")
    }

    pub fn sessions(&self, project_key: &str) -> PathBuf {
        self.state.join("sessions").join(project_key)
    }

    /// The separate git repository with `/undo` snapshots of one project.
    pub fn snapshots(&self, root: &std::path::Path) -> PathBuf {
        self.state.join("snapshots").join(project_key(root))
    }

    /// The session files of the project at `root`.
    pub fn project_sessions(&self, root: &std::path::Path) -> PathBuf {
        self.sessions(&project_key(root))
    }

    /// Pasted images, named by a hash of their bytes.
    pub fn blobs(&self) -> PathBuf {
        self.state.join("blobs")
    }

    pub fn spill(&self) -> PathBuf {
        self.state.join("outputs")
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Stable short key for a project folder: FNV-1a of the canonical path, 12 hex digits.
pub fn project_key(root: &std::path::Path) -> String {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in canonical.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:012x}", hash & 0xffff_ffff_ffff)
}
