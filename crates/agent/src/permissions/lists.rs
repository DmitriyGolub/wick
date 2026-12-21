//! The command lists of `defaults.toml` with the config's additions, read once per process.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use super::Permissions;
use super::grants::Source;

const BUILT_IN: &str = include_str!("defaults.toml");

static LISTS: OnceLock<CommandLists> = OnceLock::new();

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    read_only: ReadOnlyDefaults,
    secrets: SecretDefaults,
    sandbox: SandboxDefaults,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadOnlyDefaults {
    commands: Vec<String>,
    unsafe_flags: Vec<String>,
    harmless_redirects: Vec<String>,
    writing_flags: BTreeMap<String, Vec<String>>,
    output_word: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretDefaults {
    names: Vec<String>,
    folders: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SandboxDefaults {
    network_commands: Vec<String>,
    outside_sandbox_on_macos: Vec<String>,
    tool_caches: Vec<String>,
}

/// One entry of a list the config can change, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub text: String,
    pub source: Source,
}

/// What the config adds to one list, and whether its entries replace the built-in ones.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Addition {
    pub entries: Vec<String>,
    pub replace: bool,
}

/// The config's additions to the three lists it can change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Additions {
    pub read_only: Addition,
    pub network_commands: Addition,
    pub outside_sandbox: Addition,
}

/// Every list the permission and sandbox decisions use; `defaults.toml` says what each means.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandLists {
    pub read_only: Vec<Entry>,
    pub unsafe_flags: Vec<String>,
    pub harmless_redirects: Vec<String>,
    pub writing_flags: BTreeMap<String, Vec<String>>,
    pub output_word: BTreeMap<String, String>,
    pub secret_names: Vec<String>,
    pub secret_folders: Vec<String>,
    pub network_commands: Vec<Entry>,
    pub outside_sandbox: Vec<Entry>,
    pub tool_caches: Vec<String>,
}

impl CommandLists {
    /// The lists of `defaults.toml`; `outside_sandbox_on_macos` only on macOS.
    pub fn built_in() -> Result<Self, String> {
        let defaults: Defaults = toml::from_str(BUILT_IN)
            .map_err(|error| format!("the built-in command lists are broken: {error}"))?;
        let outside = if cfg!(target_os = "macos") {
            defaults.sandbox.outside_sandbox_on_macos
        } else {
            Vec::new()
        };
        Ok(Self {
            read_only: built_in_entries(defaults.read_only.commands),
            unsafe_flags: defaults.read_only.unsafe_flags,
            harmless_redirects: defaults.read_only.harmless_redirects,
            writing_flags: defaults.read_only.writing_flags,
            output_word: defaults.read_only.output_word,
            secret_names: defaults.secrets.names,
            secret_folders: defaults.secrets.folders,
            network_commands: built_in_entries(defaults.sandbox.network_commands),
            outside_sandbox: built_in_entries(outside),
            tool_caches: defaults.sandbox.tool_caches,
        })
    }

    /// The lists with the config's entries after the built-in ones, or instead of them.
    #[must_use]
    pub fn with(mut self, additions: &Additions) -> Self {
        merge(&mut self.read_only, &additions.read_only);
        merge(&mut self.network_commands, &additions.network_commands);
        merge(&mut self.outside_sandbox, &additions.outside_sandbox);
        self
    }

    /// The `read(**/name)` rules for the secret file names.
    pub fn secret_rules(&self) -> Vec<String> {
        self.secret_names
            .iter()
            .map(|name| format!("read(**/{name})"))
            .collect()
    }
}

fn built_in_entries(texts: Vec<String>) -> Vec<Entry> {
    texts
        .into_iter()
        .map(|text| Entry {
            text,
            source: Source::BuiltIn,
        })
        .collect()
}

fn merge(list: &mut Vec<Entry>, addition: &Addition) {
    if addition.replace {
        list.clear();
    }
    for text in &addition.entries {
        let text = text.trim();
        if !text.is_empty() && !list.iter().any(|entry| entry.text == text) {
            list.push(Entry {
                text: text.to_owned(),
                source: Source::Config,
            });
        }
    }
}

/// The lists this process decides with: the built-in ones until `configure` set others.
pub fn lists() -> &'static CommandLists {
    LISTS.get_or_init(|| CommandLists::built_in().unwrap_or_default())
}

/// Sets the lists for this process to the built-in ones with `additions`, before any decision
/// reads them; a later call changes nothing. Returns the lists in force.
pub fn configure(additions: &Additions) -> &'static CommandLists {
    LISTS.get_or_init(|| CommandLists::built_in().unwrap_or_default().with(additions))
}

/// One list as `/permissions` shows it: its name, where its entries came from, the entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedCommands {
    pub list: &'static str,
    pub source: Source,
    pub entries: Vec<String>,
}

impl Permissions {
    /// The lists the config can change, one row per list and source, and the programs that
    /// crashed inside the sandbox in this session.
    pub fn listed_commands(&self) -> Vec<ListedCommands> {
        let lists = lists();
        let mut outside = lists.outside_sandbox.clone();
        outside.extend(self.crashed_programs().map(|program| Entry {
            text: program.clone(),
            source: Source::Session,
        }));
        let named = [
            ("read only", lists.read_only.as_slice()),
            ("network", lists.network_commands.as_slice()),
            ("outside sandbox", outside.as_slice()),
        ];
        let mut rows = Vec::new();
        for (list, entries) in named {
            for source in [Source::BuiltIn, Source::Config, Source::Session] {
                let texts: Vec<String> = entries
                    .iter()
                    .filter(|entry| entry.source == source)
                    .map(|entry| entry.text.clone())
                    .collect();
                if !texts.is_empty() {
                    rows.push(ListedCommands {
                        list,
                        source,
                        entries: texts,
                    });
                }
            }
        }
        rows
    }
}

/// True when the simple command `command` is `entry` or starts with it and a space.
pub(super) fn is_command(command: &str, entry: &str) -> bool {
    command
        .strip_prefix(entry)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addition(entries: &[&str], replace: bool) -> Addition {
        Addition {
            entries: entries.iter().map(|entry| (*entry).to_owned()).collect(),
            replace,
        }
    }

    #[test]
    fn the_built_in_file_parses_and_keeps_the_known_entries() {
        let lists = CommandLists::built_in().unwrap();
        let texts = |entries: &[Entry]| -> Vec<String> {
            entries.iter().map(|entry| entry.text.clone()).collect()
        };
        assert!(texts(&lists.read_only).contains(&"git status".to_owned()));
        assert!(texts(&lists.network_commands).contains(&"git push".to_owned()));
        assert_eq!(lists.writing_flags["sort"], ["-o"]);
        assert_eq!(lists.output_word["pdftotext"], "-");
        assert_eq!(lists.secret_rules()[0], "read(**/.env*)");
        assert_eq!(lists.outside_sandbox.is_empty(), !cfg!(target_os = "macos"));
        assert!(
            lists
                .read_only
                .iter()
                .all(|entry| entry.source == Source::BuiltIn)
        );
    }

    #[test]
    fn tool_caches_leave_the_folders_that_hold_keys_closed() {
        let caches = CommandLists::built_in().unwrap().tool_caches;
        assert!(caches.contains(&"Library/Caches/com.apple.python".to_owned()));
        assert!(caches.contains(&".cache/pip".to_owned()));
        for closed in [".cache", ".cargo", ".ssh", ".aws", "Library", ".config"] {
            assert!(!caches.contains(&closed.to_owned()), "{closed}");
        }
    }

    #[test]
    fn config_entries_follow_the_built_in_ones_or_replace_them() {
        let additions = Additions {
            read_only: addition(&["mytool status", "ls", " "], false),
            network_commands: addition(&["deploy fetch"], true),
            outside_sandbox: Addition::default(),
        };
        let lists = CommandLists::built_in().unwrap().with(&additions);
        let last = lists.read_only.last().unwrap();
        assert_eq!(
            (last.text.as_str(), last.source),
            ("mytool status", Source::Config)
        );
        let listed_ls = lists.read_only.iter().filter(|entry| entry.text == "ls");
        assert_eq!(listed_ls.count(), 1);
        assert_eq!(
            lists.network_commands,
            [Entry {
                text: "deploy fetch".into(),
                source: Source::Config
            }]
        );
    }

    #[test]
    fn a_command_entry_matches_whole_words() {
        assert!(is_command("git status", "git status"));
        assert!(is_command("git status -s", "git status"));
        assert!(!is_command("git status-all", "git status"));
        assert!(!is_command("gitk", "git"));
    }
}
