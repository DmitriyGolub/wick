//! Removes old state in the background, at most once a day, so the state folder does not grow
//! for ever: saved command outputs after a week, sessions after `keep_sessions_days`, `/undo`
//! snapshots a day after their last use (undo marks live only while wick runs), and pasted
//! images no session mentions.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::paths::Paths;

const STAMP: &str = "cleaned";
const DAY: Duration = Duration::from_hours(24);
const OUTPUT_DAYS: u32 = 7;
const SNAPSHOT_DAYS: u32 = 1;
/// A pasted image waits this long for the message that sends it.
const UNSENT_IMAGE_DAYS: u32 = 1;

pub fn in_background() {
    let paths = Paths::detect();
    let keep_sessions_days = crate::config::load(&paths.config_file())
        .map_or(30, |config| config.limits.keep_sessions_days);
    std::thread::spawn(move || run(&paths, keep_sessions_days, SystemTime::now()));
}

fn run(paths: &Paths, keep_sessions_days: u32, now: SystemTime) {
    let stamp = paths.state.join(STAMP);
    if age(&stamp, now).is_some_and(|age| age < DAY) {
        return;
    }
    if std::fs::create_dir_all(&paths.state).is_err() || std::fs::write(&stamp, "").is_err() {
        return;
    }
    remove_older(&paths.spill(), now, OUTPUT_DAYS);
    if keep_sessions_days > 0 {
        for project in folders(&paths.state.join("sessions")) {
            remove_older(&project, now, keep_sessions_days);
            let _ = std::fs::remove_dir(&project);
        }
    }
    for repository in folders(&paths.state.join("snapshots")) {
        let used = age(&repository.join("index"), now).or_else(|| age(&repository, now));
        if used.is_some_and(|used| used > days(SNAPSHOT_DAYS)) {
            let _ = std::fs::remove_dir_all(&repository);
        }
    }
    remove_unused_images(paths, now);
}

fn remove_unused_images(paths: &Paths, now: SystemTime) {
    let mut mentioned = String::new();
    for project in folders(&paths.state.join("sessions")) {
        for file in files_within(&project) {
            mentioned.push_str(&std::fs::read_to_string(file).unwrap_or_default());
        }
    }
    for image in files(&paths.blobs()) {
        let name = image.file_name().unwrap_or_default().to_string_lossy();
        let old = age(&image, now).is_some_and(|age| age > days(UNSENT_IMAGE_DAYS));
        if old && !mentioned.contains(name.as_ref()) {
            let _ = std::fs::remove_file(&image);
        }
    }
}

/// Also goes into the subagents' folders next to the sessions, and drops them once empty.
fn remove_older(folder: &Path, now: SystemTime, limit: u32) {
    for file in files(folder) {
        if age(&file, now).is_some_and(|age| age > days(limit)) {
            let _ = std::fs::remove_file(file);
        }
    }
    for inner in folders(folder) {
        remove_older(&inner, now, limit);
        let _ = std::fs::remove_dir(&inner);
    }
}

fn files_within(folder: &Path) -> Vec<PathBuf> {
    let mut found = files(folder);
    for inner in folders(folder) {
        found.extend(files_within(&inner));
    }
    found
}

fn entries(folder: &Path, want_folders: bool) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() == want_folders)
        })
        .map(|entry| entry.path())
        .collect()
}

fn files(folder: &Path) -> Vec<PathBuf> {
    entries(folder, false)
}

fn folders(folder: &Path) -> Vec<PathBuf> {
    entries(folder, true)
}

fn age(path: &Path, now: SystemTime) -> Option<Duration> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    now.duration_since(modified).ok()
}

fn days(count: u32) -> Duration {
    DAY * count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_state_goes_and_what_is_still_used_stays() {
        let base = std::env::temp_dir().join(format!("wick-cleanup-{}", std::process::id()));
        let paths = Paths {
            config: base.join("config"),
            state: base.join("state"),
        };
        let write = |path: PathBuf, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(paths.spill().join("bash-1.log"), "output");
        write(paths.sessions("project").join("one.jsonl"), "aa.png");
        write(paths.blobs().join("aa.png"), "image");
        write(paths.blobs().join("bb.png"), "image");
        write(paths.state.join("snapshots/project/index"), "");

        run(&paths, 0, SystemTime::now() + days(10));
        assert!(!paths.spill().join("bash-1.log").exists());
        assert!(paths.sessions("project").join("one.jsonl").exists());
        assert!(paths.blobs().join("aa.png").exists());
        assert!(!paths.blobs().join("bb.png").exists());
        assert!(!paths.state.join("snapshots/project").exists());
        assert!(paths.state.join(STAMP).exists());
        std::fs::remove_dir_all(base).unwrap();
    }
}
