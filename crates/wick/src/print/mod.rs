//! `wick -p`: one task, the answer printed, an exit code that says how it went.

mod host;
mod limit;

use std::io::{IsTerminal, Read, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::json;
use wick_agent::session as sessions;
use wick_agent::{Agent, TurnEnd};
use wick_tools::Skills;
use wick_wire::{ContentBlock, Role};

use crate::cli::{Options, Resume};
use crate::paths::Paths;
use crate::pricing::{Price, Spend};
use crate::{media, pricing};
use host::PrintHost;

/// Exit codes of print mode, as `wick --help` lists them.
pub const EXIT_ERROR: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_CANCELLED: u8 = 130;
/// How long `-p "task"` waits for piped text to start before it goes on without it.
const STDIN_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Hints that name interface commands, and what print mode says instead.
const PRINT_HINTS: [(&str, &str); 5] = [
    (
        "/compact frees room, /new starts over",
        "start over without -c or -r, or pick a model with a larger context with -m",
    ),
    ("with /model", "with -m provider/model"),
    ("/model picks another provider", "-m picks another provider"),
    (
        "/model lists the ones it can use",
        "pick another with -m provider/model",
    ),
    ("/model lists the models", "-m provider/model picks another"),
];

/// A failure that ends print mode without an answer: one JSON object with `error` under
/// `--json`, one line on stderr otherwise.
pub fn fail(json: bool, code: u8, message: &str) -> std::process::ExitCode {
    if json {
        out_line(&serde_json::json!({"answer": "", "error": message, "exit": code}).to_string());
    } else {
        eprintln!("wick: {message}");
    }
    std::process::ExitCode::from(code)
}

/// Writes a line to stdout; a reader that went away, as `| head` does, ends wick quietly.
pub fn out_line(text: &str) {
    let mut stdout = std::io::stdout().lock();
    let result = writeln!(stdout, "{text}").and_then(|()| stdout.flush());
    leave_if_unread(&result);
}

/// Ends wick with success when stdout's reader is gone: nobody reads the rest of the answer.
pub fn leave_if_unread(result: &std::io::Result<()>) {
    let gone = result
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::BrokenPipe);
    if gone {
        wick_tools::stop_all();
        std::process::exit(0);
    }
}

/// A hint written for the interface, with its commands replaced by command line flags.
pub fn print_hint(hint: &str) -> String {
    PRINT_HINTS
        .iter()
        .fold(hint.to_owned(), |text, (command, flag)| {
            text.replace(command, flag)
        })
}

pub fn print_mode(options: &Options) -> ExitCode {
    if options.resume == Some(Resume::Choose(None)) {
        return list_for_print(options.json);
    }
    let (prompt, piped) = match read_prompt(options.prompt.as_deref().unwrap_or_default()) {
        Ok(parts) => parts,
        Err(message) => return fail(options.json, EXIT_USAGE, &message),
    };
    let crate::setup::Setup {
        mut agent,
        tools,
        mcp,
        ..
    } = match crate::setup::prepare(options, false) {
        Ok(setup) => setup,
        Err(message) => return fail(options.json, EXIT_USAGE, &message),
    };
    watch_ctrl_c(Arc::clone(&agent.cancel), options.json);
    watch_termination(options.json);
    let price = price_in_background(&agent);
    let message = match first_message(&mut agent, &tools.skills, prompt, piped) {
        Ok(message) => message,
        Err(problem) => return fail(options.json, EXIT_USAGE, &problem),
    };
    mcp.wait_started();
    media::wait_chosen(&tools.media);
    media::offer_tools(&mut agent, &tools.media);
    crate::mcp::offer_tools(&mut agent, &mcp.servers);
    let turn_requests = crate::config::load_or_default().limits.turn_requests;
    let mut host = PrintHost::new(tools, mcp.servers.clone(), options.json);
    host.limit =
        turn_requests.map(|most| limit::RequestLimit::new(most, Arc::clone(&agent.cancel)));
    let end = agent.run_turn_with(message, &mut host);
    mcp.servers.shutdown();
    host.tools.jobs.kill_all();
    wick_tools::stop_all();
    let mut spend = Spend::default();
    spend.add(&agent.usage, price.join().ok().flatten());
    let stopped = host.limit.and_then(|limit| limit.reason);
    report(&end, &agent, options.json, spend, stopped)
}

/// The prompt with the plan note, the skill it starts and the piped text.
fn first_message(
    agent: &mut Agent,
    skills: &Skills,
    prompt: String,
    piped: Option<String>,
) -> Result<wick_wire::Message, String> {
    let mut content = Vec::new();
    if agent.permissions.mode == wick_agent::permissions::Mode::Plan {
        content.push(wick_agent::permissions::PLAN_ON.to_owned());
    }
    if let Some(note) = skills.user_note(prompt.trim()) {
        if let Some(skill) = skills.started_by(prompt.trim()) {
            agent.permissions.activate_skill(&skill.name);
        }
        content.push(note?);
    }
    content.push(prompt);
    content.extend(piped);
    Ok(wick_wire::Message {
        role: Role::User,
        content: content
            .into_iter()
            .map(|text| ContentBlock::Text { text })
            .collect(),
    })
}

/// The prompt and the text piped into stdin; `-p -` takes the prompt itself from stdin.
/// With the prompt given, stdin is read only when it starts to give text within a moment,
/// so a pipe that is open but silent, as under a CI runner or another agent, never blocks.
fn read_prompt(given: &str) -> Result<(String, Option<String>), String> {
    if given != "-" && std::io::stdin().is_terminal() {
        return Ok((given.to_owned(), None));
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut chunk = [0_u8; 8 * 1024];
        let mut stdin = std::io::stdin().lock();
        loop {
            match stdin.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    if sender.send(Ok(chunk[..read].to_vec())).is_err() {
                        break;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => {
                    let _ = sender.send(Err(format!("cannot read stdin: {error}")));
                    break;
                }
            }
        }
    });
    let first = if given == "-" {
        receiver.recv().ok()
    } else {
        receiver.recv_timeout(STDIN_WAIT).ok()
    };
    let mut piped = Vec::new();
    if let Some(first) = first {
        piped.extend(first?);
        for chunk in receiver {
            piped.extend(chunk?);
        }
    }
    prompt_parts(given, String::from_utf8_lossy(&piped).into_owned())
}

fn prompt_parts(given: &str, piped: String) -> Result<(String, Option<String>), String> {
    if given != "-" {
        return Ok((
            given.to_owned(),
            Some(piped).filter(|text| !text.trim().is_empty()),
        ));
    }
    if piped.trim().is_empty() {
        return Err("-p - reads the prompt from stdin, and stdin was empty".into());
    }
    Ok((piped, None))
}

/// Looks up the model's price while the turn runs.
fn price_in_background(agent: &Agent) -> std::thread::JoinHandle<Option<Price>> {
    let client = agent.client.clone();
    let target = agent.target.clone();
    std::thread::spawn(move || {
        let config = crate::config::load_or_default();
        pricing::find_price(&client, &target, &config)
    })
}

fn list_for_print(json: bool) -> ExitCode {
    let root = std::env::current_dir().unwrap_or_default();
    let saved = sessions::list(&Paths::detect().project_sessions(&root));
    if saved.is_empty() {
        return fail(json, EXIT_USAGE, "no earlier conversations in this folder");
    }
    if json {
        return fail(
            json,
            EXIT_USAGE,
            "-r without an ID lists the conversations; run wick -r ID -p \"…\" to continue one",
        );
    }
    for (index, session) in saved.iter().take(sessions::LISTED).enumerate() {
        out_line(&format!(
            "{:>2}  {}  {}",
            index + 1,
            session.id,
            session.title
        ));
    }
    eprintln!("wick -r N -p \"…\" continues one");
    ExitCode::from(EXIT_USAGE)
}

/// First Ctrl+C cancels the turn, the second one leaves at once.
fn watch_ctrl_c(cancel: Arc<AtomicBool>, json: bool) {
    let presses = AtomicUsize::new(0);
    let _ = ctrlc::set_handler(move || {
        cancel.store(true, Ordering::Relaxed);
        if presses.fetch_add(1, Ordering::Relaxed) > 0 {
            wick_tools::stop_all();
            let _ = fail(json, EXIT_CANCELLED, "cancelled");
            std::process::exit(i32::from(EXIT_CANCELLED));
        }
        eprintln!("\n  cancelling… press Ctrl+C again to quit");
    });
}

/// SIGTERM or SIGHUP, from a parent that gives up on wick or a terminal that closes: the
/// commands wick started stop with it instead of running on in their own process groups.
#[cfg(unix)]
fn watch_termination(json: bool) {
    use signal_hook::consts::{SIGHUP, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGTERM, SIGHUP]) else {
        return;
    };
    std::thread::spawn(move || {
        if let Some(signal) = signals.forever().next() {
            wick_tools::stop_all();
            let code = u8::try_from(128 + signal).unwrap_or(EXIT_ERROR);
            let _ = fail(json, code, "stopped by a signal");
            std::process::exit(i32::from(code));
        }
    });
}

#[cfg(not(unix))]
fn watch_termination(_json: bool) {}

fn report(
    end: &TurnEnd,
    agent: &Agent,
    json: bool,
    spend: Spend,
    stopped: Option<String>,
) -> ExitCode {
    let (code, answer, error) = match end {
        TurnEnd::Answered { text } => (0, text.clone(), None),
        TurnEnd::Cancelled if stopped.is_some() => (EXIT_ERROR, String::new(), stopped),
        TurnEnd::Cancelled => (EXIT_CANCELLED, String::new(), Some("cancelled".to_owned())),
        _ => (
            EXIT_ERROR,
            String::new(),
            crate::render::turn_failure(end, print_hint),
        ),
    };
    let session = agent
        .session
        .as_ref()
        .map(|log| log.path.display().to_string());
    if json {
        let mut usage = agent.usage;
        if usage.cost_micros == 0 {
            let micros = spend
                .known()
                .map_or(0.0, |dollars| (dollars * 1_000_000.0).round());
            usage.cost_micros = format!("{micros:.0}").parse().unwrap_or(0);
        }
        out_line(
            &json!({"answer": answer, "error": error, "exit": code, "usage": usage, "cost_usd": spend.known(), "session": session})
                .to_string(),
        );
    } else if let Some(error) = &error {
        eprintln!("wick: {error}");
    }
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piped_text_follows_the_prompt_and_dash_takes_it_as_the_prompt() {
        assert_eq!(
            prompt_parts("explain", "log line\n".into()),
            Ok(("explain".into(), Some("log line\n".into())))
        );
        assert_eq!(
            prompt_parts("explain", " \n".into()),
            Ok(("explain".into(), None))
        );
        assert_eq!(
            prompt_parts("-", "fix it".into()),
            Ok(("fix it".into(), None))
        );
        assert!(prompt_parts("-", String::new()).is_err());
    }

    #[test]
    fn hints_in_print_mode_name_flags_not_commands() {
        for hint in [
            "start the model server, or pick another model with /model",
            "top up the account, or /model picks another provider",
            "the key may not cover this model; /model lists the ones it can use",
            "/model lists the models; for a custom provider check base_url",
            "/compact frees room, /new starts over",
        ] {
            let printed = print_hint(hint);
            assert!(
                !printed.contains("/compact") && !printed.contains("/new"),
                "{printed}"
            );
            assert!(
                !printed.contains(" /model") && !printed.starts_with("/model"),
                "{printed}"
            );
        }
    }
}
