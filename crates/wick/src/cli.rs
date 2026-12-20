pub const USAGE: &str = "wick: a small coding agent for any model

Usage: wick [OPTIONS] [PROMPT]     a conversation in the terminal, starting with PROMPT
       wick [OPTIONS] -p <PROMPT>  one task, the answer goes to stdout
       wick login <PROVIDER>       save an API key (wick logout <PROVIDER> forgets it); also
                                   for web search: brave, tavily, exa, parallel or jina
       wick remote                 a conversation you can also drive from Telegram
                                   (wick login telegram saves the bot token first)
       wick update                 install the latest release

Options:
  -p, --print <PROMPT>   run one prompt without the interface and print the answer
  -m, --model <MODEL>    provider/model, for example ollama/qwen3-coder or openrouter/qwen/qwen3-coder
      --mode <MODE>      ask (default), auto-edit, plan or yolo
      --no-ask           run every tool call without asking (same as --mode yolo)
  -c, --continue         continue the last conversation in this folder
  -r, --resume [ID]      continue a chosen conversation; without ID, list them
      --json             print one JSON object with the answer, usage and session path
  -h, --help             print this help
  -V, --version          print the version

Without -m, wick uses `model` from CONFIG_FILE, then the model last chosen with /model, then
the first local server it finds. When the output or input is not a terminal, wick PROMPT works
like wick -p PROMPT.

Exit codes with -p: 0 answered, 1 the task failed, 2 a usage or setup error, 130 cancelled.
With --json, a failure prints one JSON object whose `error` says what went wrong.
";

/// The help with the config file where it really is, `WICK_HOME` included.
pub fn usage() -> String {
    USAGE.replace("CONFIG_FILE", &crate::paths::shown_config_file())
}

/// Which saved conversation to pick up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resume {
    Latest,
    Choose(Option<String>),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub resume: Option<Resume>,
    pub prompt: Option<String>,
    /// A prompt given without `-p`: the conversation opens and sends it first.
    pub opening: Option<String>,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub json: bool,
    /// Starts remote control as the conversation opens: `wick remote`.
    pub remote: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Run(Options),
    Interactive(Options),
    Help,
    Version,
    Update,
    /// `wick login PROVIDER`: save an API key.
    Login(String),
    Logout(String),
}

pub fn parse(arguments: &[String]) -> Result<Command, String> {
    if let Some(command) = subcommand(arguments) {
        return Ok(command);
    }
    let mut options = Options::default();
    let mut opening: Vec<&str> = Vec::new();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let mut value = |name: &str| {
            words
                .next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match word.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "-p" | "--print" => options.prompt = Some(value(word)?),
            "-m" | "--model" => options.model = Some(value(word)?),
            "--mode" => options.mode = Some(value(word)?),
            "--no-ask" => options.mode = Some("yolo".into()),
            "--json" => options.json = true,
            "-c" | "--continue" => options.resume = Some(Resume::Latest),
            "-r" | "--resume" => {
                let id = words
                    .clone()
                    .next()
                    .filter(|next| is_session_id(next))
                    .cloned();
                if id.is_some() {
                    words.next();
                }
                options.resume = Some(Resume::Choose(id));
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option {other}; see wick --help"));
            }
            other => opening.push(other),
        }
    }
    let opening = (!opening.is_empty()).then(|| opening.join(" "));
    with_prompt(options, opening)
}

/// `login`, `logout`, `update` and `remote`, when the words are one of them.
fn subcommand(arguments: &[String]) -> Option<Command> {
    if let [word, provider] = arguments
        && !provider.starts_with('-')
    {
        match word.as_str() {
            "login" => return Some(Command::Login(provider.clone())),
            "logout" => return Some(Command::Logout(provider.clone())),
            _ => {}
        }
    }
    if arguments.first().is_some_and(|word| word == "update") && arguments.len() == 1 {
        return Some(Command::Update);
    }
    if arguments.first().is_some_and(|word| word == "remote")
        && let Ok(Command::Interactive(mut options)) = parse(&arguments[1..])
        && options.opening.is_none()
    {
        options.remote = true;
        return Some(Command::Interactive(options));
    }
    None
}

/// Print mode for `-p`, or with `--json`; otherwise the conversation, opened with the prompt.
fn with_prompt(mut options: Options, opening: Option<String>) -> Result<Command, String> {
    match (&options.prompt, opening) {
        (Some(_), Some(_)) => {
            Err("one prompt only: after -p, or without -p for the conversation".into())
        }
        (Some(_), None) => Ok(Command::Run(options)),
        (None, Some(text)) if options.json => {
            options.prompt = Some(text);
            Ok(Command::Run(options))
        }
        (None, opening) => {
            options.opening = opening;
            Ok(Command::Interactive(options))
        }
    }
}

/// `20261220-183446-ff29`, a start of it, or a number from the list.
fn is_session_id(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= 20
        && word.starts_with(|character: char| character.is_ascii_digit())
        && word
            .chars()
            .all(|character| character.is_ascii_hexdigit() || character == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn reads_prompt_model_and_flags() {
        let Ok(Command::Run(options)) = parse(&words("-m ollama/qwen --json -p fix")) else {
            panic!()
        };
        assert_eq!(options.model.as_deref(), Some("ollama/qwen"));
        assert_eq!(options.prompt.as_deref(), Some("fix"));
        assert!(options.json);
        assert!(parse(&words("--nope")).is_err());
        assert_eq!(parse(&[]), Ok(Command::Interactive(Options::default())));
        let Ok(Command::Run(options)) = parse(&words("--no-ask -p x")) else {
            panic!()
        };
        assert_eq!(options.mode.as_deref(), Some("yolo"));
        assert_eq!(parse(&words("update")), Ok(Command::Update));
        let Ok(Command::Interactive(options)) = parse(&words("remote -c")) else {
            panic!()
        };
        assert!(options.remote);
        assert_eq!(options.resume, Some(Resume::Latest));
        let Ok(Command::Interactive(options)) = parse(&words("remote the old branch")) else {
            panic!()
        };
        assert!(!options.remote);
        assert_eq!(options.opening.as_deref(), Some("remote the old branch"));
        assert_eq!(
            parse(&words("login claudehub")),
            Ok(Command::Login("claudehub".into()))
        );
        let Ok(Command::Interactive(options)) = parse(&words("-r 20261220-1834")) else {
            panic!()
        };
        assert_eq!(
            options.resume,
            Some(Resume::Choose(Some("20261220-1834".into())))
        );
        let Ok(Command::Interactive(options)) = parse(&words("-r fix")) else {
            panic!()
        };
        assert_eq!(options.resume, Some(Resume::Choose(None)));
        assert_eq!(options.opening.as_deref(), Some("fix"));
        let Ok(Command::Run(options)) = parse(&words("-c -p next")) else {
            panic!()
        };
        assert_eq!(options.resume, Some(Resume::Latest));
        assert!(matches!(
            parse(&words("update the readme")),
            Ok(Command::Interactive(_))
        ));
    }

    #[test]
    fn a_bare_prompt_opens_the_conversation_and_json_keeps_print_mode() {
        let Ok(Command::Interactive(options)) = parse(&words("-m ollama/qwen fix the tests"))
        else {
            panic!()
        };
        assert_eq!(options.opening.as_deref(), Some("fix the tests"));
        assert_eq!(options.prompt, None);
        let Ok(Command::Run(options)) = parse(&words("--json fix")) else {
            panic!()
        };
        assert_eq!(options.prompt.as_deref(), Some("fix"));
        assert!(parse(&words("-p fix again")).is_err());
    }
}
