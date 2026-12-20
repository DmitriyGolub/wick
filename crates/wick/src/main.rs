//! The `wick` binary: command line, print mode, and later the interface.

#![allow(clippy::print_stdout)]

mod cli;
mod clock;
mod config;
mod paths;
mod print;
mod providers;
mod run;
mod style;
mod welcome;

use std::process::ExitCode;

use cli::Command;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse(&arguments) {
        Ok(Command::Help) => print!("{}", cli::USAGE),
        Ok(Command::Welcome) => welcome::show(),
        Ok(Command::Version) => println!("wick {}", env!("CARGO_PKG_VERSION")),
        Ok(Command::Run(options)) => return run::print_mode(&options),
        Err(message) => {
            eprintln!("wick: {message}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
