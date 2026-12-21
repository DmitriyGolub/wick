//! The sandbox and the command lists from the config: the built-in lists of `defaults.toml`
//! with `[permissions] read_only` and `[sandbox] network_commands` and `outside_sandbox`.

use wick_agent::permissions::{Addition, Additions, CommandLists, Entry};
use wick_tools::{Sandbox, SandboxMode};

use super::Config;

impl Config {
    /// What the config adds to the built-in command lists.
    pub fn command_additions(&self) -> Additions {
        let addition = |entries: &[String], replace: bool| Addition {
            entries: entries.to_vec(),
            replace,
        };
        Additions {
            read_only: addition(
                &self.permissions.read_only,
                self.permissions.read_only_replace,
            ),
            network_commands: addition(
                &self.sandbox.network_commands,
                self.sandbox.network_commands_replace,
            ),
            outside_sandbox: addition(
                &self.sandbox.outside_sandbox,
                self.sandbox.outside_sandbox_replace,
            ),
        }
    }

    /// The built-in command lists with the config's additions.
    pub fn command_lists(&self) -> Result<CommandLists, String> {
        Ok(CommandLists::built_in()?.with(&self.command_additions()))
    }

    pub fn sandbox(&self) -> Result<Sandbox, String> {
        let mode = SandboxMode::parse(&self.sandbox.mode).ok_or_else(|| {
            format!(
                "unknown sandbox mode '{}'; use workspace-write, read-only or off",
                self.sandbox.mode
            )
        })?;
        let lists = self.command_lists()?;
        Ok(Sandbox {
            mode,
            network: self.sandbox.network,
            network_commands: texts(&lists.network_commands).into(),
            tool_caches: lists.tool_caches.into(),
        })
    }
}

fn texts(entries: &[Entry]) -> Vec<String> {
    entries.iter().map(|entry| entry.text.clone()).collect()
}

#[cfg(test)]
mod tests {
    use wick_agent::permissions::Source;

    use super::*;

    #[test]
    fn config_lists_extend_or_replace_the_built_in_ones() {
        let config: Config = toml::from_str(
            "[permissions]\nread_only = [\"mytool status\"]\n\
             [sandbox]\nnetwork_commands = [\"deploy pull\"]\nnetwork_commands_replace = true\n\
             outside_sandbox = [\"electron\"]\n",
        )
        .unwrap();
        let lists = config.command_lists().unwrap();
        let read_only = lists.read_only.last().unwrap();
        assert_eq!(read_only.text, "mytool status");
        assert_eq!(read_only.source, Source::Config);
        assert!(lists.read_only.iter().any(|entry| entry.text == "ls"));
        assert_eq!(texts(&lists.network_commands), ["deploy pull"]);
        assert_eq!(texts(&lists.outside_sandbox).last().unwrap(), "electron");
        let sandbox = config.sandbox().unwrap();
        assert_eq!(&*sandbox.network_commands, ["deploy pull"]);
        assert!(sandbox.tool_caches.contains(&".npm".to_owned()));
    }

    #[test]
    fn the_crash_words_of_bash_are_the_ones_the_agent_looks_for() {
        assert_eq!(
            wick_tools::CRASHED_IN_SANDBOX,
            wick_agent::permissions::CRASHED_IN_SANDBOX
        );
    }
}
