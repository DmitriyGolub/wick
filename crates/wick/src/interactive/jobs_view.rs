//! `/jobs` (also `/bashes`, `/tasks`, `/ps`): the commands the model left running in the
//! background, in the list under the input. Enter shows a job's last lines, `x` stops it.

use wick_tools::JobView;

use super::Interface;
use super::completion::Choice;
use super::state::Arguments;
use crate::style::Color;

const TAIL_LINES: usize = 40;
const COMMAND_WIDTH: usize = 40;
const LAST_LINE_WIDTH: usize = 50;

/// `/jobs` opens the list, `/jobs ID` prints the job's last lines, `/jobs stop ID` stops it.
pub fn command(interface: &mut Interface, rest: Option<&str>) {
    let words: Vec<&str> = rest.unwrap_or_default().split_whitespace().collect();
    match words.as_slice() {
        [] => {
            interface.editor.insert("/jobs ");
            open_list(interface);
        }
        ["stop" | "kill", id] => ask_stop(interface, id),
        [id] => show(interface, id),
        _ => interface.say("/jobs, /jobs ID or /jobs stop ID"),
    }
}

/// The list under the input after `/jobs `.
pub fn open_list(interface: &mut Interface) {
    let jobs = interface.services.jobs.list();
    let choices = if jobs.is_empty() {
        vec![Choice {
            name: String::new(),
            hint: "no background commands; the model starts them with run_in_background".into(),
        }]
    } else {
        jobs.iter().rev().map(choice).collect()
    };
    interface.completion.index = 0;
    interface.completion.arguments = Some(Arguments {
        command: "/jobs",
        choices,
        searched: Vec::new(),
    });
}

fn choice(job: &JobView) -> Choice {
    let mut hint = format!(
        "{} · {} {}",
        crate::text::one_line(&job.command, COMMAND_WIDTH),
        job.state,
        age(job.seconds)
    );
    if !job.last_line.is_empty() {
        hint.push_str(" · ");
        hint.push_str(&crate::text::one_line(&job.last_line, LAST_LINE_WIDTH));
    }
    Choice {
        name: job.id.clone(),
        hint,
    }
}

fn age(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    }
}

fn show(interface: &mut Interface, id: &str) {
    match interface.services.jobs.tail(id, TAIL_LINES) {
        Ok(text) => {
            let state = interface
                .services
                .jobs
                .list()
                .into_iter()
                .find(|job| job.id == id)
                .map_or_else(String::new, |job| {
                    let command = crate::text::one_line(&job.command, COMMAND_WIDTH);
                    format!("{command} · {}", job.state)
                });
            interface.say(&format!("{id} · {state} · its last lines"));
            for line in text.lines() {
                let painted = interface.painter.paint(Color::Dim, &format!("│ {line}"));
                interface.finished.push(format!("  {painted}"));
            }
            interface.say(&format!("/jobs stop {id} stops it"));
            interface.finished.push(String::new());
        }
        Err(error) => interface.say(&error),
    }
}

/// `x` in the list, or `/jobs stop ID`: asks before stopping.
pub fn ask_stop(interface: &mut Interface, id: &str) {
    let known = interface
        .services
        .jobs
        .list()
        .into_iter()
        .find(|job| job.id == id);
    match known {
        Some(job) if job.state == "running" => {
            interface.editor.clear();
            interface.completion.arguments = None;
            interface.hints.asking = Some(super::asks::Ask::StopJob(id.to_owned()));
        }
        Some(job) => interface.say(&format!("{id} already {}", job.state)),
        None => interface.say(&format!("no job {id}; /jobs lists them")),
    }
}

pub fn stop(interface: &mut Interface, id: &str) {
    match interface.services.jobs.kill(id) {
        Ok(text) => interface.say(&text),
        Err(error) => interface.say(&error),
    }
}

/// `jobs 2` for the footer while background commands run.
pub fn footer_item(interface: &Interface) -> Option<String> {
    let running = interface.services.jobs.running();
    (running > 0).then(|| format!("jobs {running}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_reads_as_command_state_age_and_last_line() {
        let job = JobView {
            id: "job2".into(),
            command: "npm run dev".into(),
            state: "running".into(),
            seconds: 190,
            last_line: "ready on :5173".into(),
        };
        assert_eq!(
            choice(&job),
            Choice {
                name: "job2".into(),
                hint: "npm run dev · running 3m · ready on :5173".into(),
            }
        );
        assert_eq!(age(7), "7s");
        assert_eq!(age(3_720), "1h 2m");
    }
}
