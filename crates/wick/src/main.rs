//! The `wick` binary: command line, print mode and the interface.

#![allow(clippy::print_stdout)]

mod auth;
mod browser;
mod cleanup;
mod cli;
mod clock;
mod config;
mod diff;
mod highlight;
mod interactive;
mod markdown;
mod mcp;
mod media;
mod output_style;
mod paths;
mod pricing;
mod print;
mod providers;
mod reader;
mod remote;
mod render;
mod setup;
mod spend;
mod style;
mod text;
mod trust;
mod update;
mod welcome;

use std::io::IsTerminal;
use std::process::ExitCode;

use cli::Command;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    wick_tools::find_login_path(paths::Paths::detect().state.join("login-path"));
    match cli::parse(&arguments) {
        Ok(Command::Help) => print!("{}", cli::usage()),
        Ok(Command::Interactive(mut options)) => {
            let has_interface = no_interface().is_none() && std::io::stdin().is_terminal();
            if options.opening.is_some() && !has_interface {
                cleanup::in_background();
                options.prompt = options.opening.take();
                return print::print_mode(&options);
            }
            if let Some(problem) = no_interface() {
                return print::fail(
                    options.json,
                    print::EXIT_USAGE,
                    &format!("{problem}; use wick -p \"task\", or pipe the task: … | wick -p -"),
                );
            }
            cleanup::in_background();
            if std::io::stdin().is_terminal() {
                return interactive::run(&options);
            }
            welcome::show(false, None);
        }
        Ok(Command::Version) => println!("wick {}", env!("CARGO_PKG_VERSION")),
        Ok(Command::Update) => return update::install_latest(),
        Ok(Command::Login(provider)) => return auth::login(&provider),
        Ok(Command::Logout(provider)) => return auth::logout(&provider),
        Ok(Command::Run(options)) => {
            cleanup::in_background();
            return print::print_mode(&options);
        }
        Err(message) => {
            let json = arguments.iter().any(|word| word == "--json");
            return print::fail(json, print::EXIT_USAGE, &message);
        }
    }
    ExitCode::SUCCESS
}

/// Why the interface cannot run here: a terminal without cursor control, or output that does
/// not go to a terminal.
fn no_interface() -> Option<&'static str> {
    if std::env::var("TERM").is_ok_and(|term| term == "dumb") {
        Some("this terminal (TERM=dumb) cannot show the interface")
    } else if !std::io::stdout().is_terminal() {
        Some("the output is not a terminal")
    } else {
        None
    }
}
