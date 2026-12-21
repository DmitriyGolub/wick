//! `/workflows`: lists the workflows and picks one; `/workflows NAME [TEXT]` runs it. The steps
//! show under the conversation while they run, Esc stops them all, and the answers join the
//! conversation as one exchange, so the model can build on them.

mod format;
mod runner;

use std::sync::atomic::Ordering;
use std::time::Instant;

use format::{Body, Stage, Workflow};
use runner::{Outcome, Progress};

use super::Interface;
use super::agents_panel::StepNews;
use super::completion::Choice;
use super::host::Session;
use crate::paths::{Paths, shown};
use crate::render;
use crate::style::Color;

const SCRIPT_NOTE: &str = "[wick: the user runs the Claude Code workflow below. Carry it out \
yourself: each agent() call is a task for your agent tool, parallel() and pipeline() calls are \
tasks you may hand out one after another, and phase() and log() are headings for the user. Use \
`args` as given. End with what the script returns.]";

/// A workflow that runs now: its name and the state of each step.
pub struct Run {
    name: String,
    /// The line that started it, kept as the prompt of the exchange it adds.
    line: String,
    steps: Vec<StepView>,
}

struct StepView {
    stage: usize,
    name: String,
    state: State,
    tools: usize,
}

enum State {
    Waiting,
    Running(String),
    Done,
    Failed,
}

pub fn command(interface: &mut Interface, rest: Option<&str>) {
    let (workflows, notes) = found(interface);
    let Some(rest) = rest else {
        list(interface, &workflows, &notes);
        return;
    };
    interface.completion.arguments = None;
    let (name, arguments) = rest.split_once(' ').unwrap_or((rest, ""));
    let Some(workflow) = workflows.into_iter().find(|workflow| workflow.name == name) else {
        interface.say(&format!("no workflow {name}; /workflows lists them"));
        return;
    };
    match workflow.body {
        Body::Script(script) => {
            let note = format!("{SCRIPT_NOTE}\n\nargs: {arguments}\n\n```js\n{script}\n```");
            interface.send(&format!("/workflows {rest}"), Some(note));
        }
        Body::Stages(stages) => start(interface, &workflow.name, stages, arguments),
    }
}

/// The list `/workflows ` opens above the input.
pub fn open_list(interface: &mut Interface) {
    let (workflows, _) = found(interface);
    let mut choices: Vec<Choice> = workflows
        .iter()
        .map(|workflow| Choice {
            name: workflow.name.clone(),
            hint: summary(workflow),
        })
        .collect();
    if choices.is_empty() {
        choices.push(Choice {
            name: String::new(),
            hint: "no workflows; put NAME.md in .wick/workflows or ~/.config/wick/workflows".into(),
        });
    }
    interface.completion.index = 0;
    interface.completion.arguments = Some(super::state::Arguments {
        command: "/workflows",
        choices,
        searched: Vec::new(),
    });
}

fn found(interface: &Interface) -> (Vec<Workflow>, Vec<String>) {
    let paths = Paths::detect();
    let config = crate::config::load_or_default();
    let trusted = crate::trust::Trust::load(&config, &paths).covers(&interface.root);
    let mut user_folders = vec![paths.config.join("workflows")];
    user_folders.extend(crate::paths::home().map(|home| home.join(".claude/workflows")));
    format::discover(&interface.root, &user_folders, trusted)
}

fn summary(workflow: &Workflow) -> String {
    let shape = match &workflow.body {
        Body::Stages(stages) => {
            let steps: usize = stages.iter().map(|stage| stage.steps.len()).sum();
            format!(
                "{} · {}",
                counted(stages.len(), "stage"),
                counted(steps, "step")
            )
        }
        Body::Script(_) => "Claude Code script".to_owned(),
    };
    if workflow.description.is_empty() {
        shape
    } else {
        format!("{} · {shape}", workflow.description)
    }
}

fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn list(interface: &mut Interface, workflows: &[Workflow], notes: &[String]) {
    for workflow in workflows {
        interface.say(&format!("{}  {}", workflow.name, summary(workflow)));
        interface.say(&format!("    {}", shown(&workflow.path)));
    }
    for note in notes {
        interface.say(note);
    }
    if workflows.is_empty() {
        interface.say("no workflows; put NAME.md in .wick/workflows or ~/.config/wick/workflows,");
        interface.say("with # stages that run in order and ## steps that run at the same time");
        return;
    }
    interface.editor.insert("/workflows ");
    open_list(interface);
}

fn start(interface: &mut Interface, name: &str, stages: Vec<Stage>, arguments: &str) {
    let Some(session) = interface.session.take() else {
        return;
    };
    let steps = stages
        .iter()
        .enumerate()
        .flat_map(|(stage, steps)| {
            steps.steps.iter().map(move |step| StepView {
                stage,
                name: step.name.clone(),
                state: State::Waiting,
                tools: 0,
            })
        })
        .collect();
    interface.workflow = Some(Run {
        name: name.to_owned(),
        line: format!("/workflows {name} {arguments}")
            .trim_end()
            .to_owned(),
        steps,
    });
    interface.turn.cancel.store(false, Ordering::Relaxed);
    interface.turn.started = Some(Instant::now());
    interface.turn.count += 1;
    interface.turn.tokens = 0;
    super::agents_panel::new_workflow(interface);
    interface.turn.history_before = session.agent.history.len();
    let sender = interface.sender.clone();
    runner::start(session, stages, arguments.to_owned(), sender, finished);
}

/// A step started, called a tool or ended.
fn progressed(interface: &mut Interface, index: usize, progress: Progress) {
    let Some(step) = interface
        .workflow
        .as_mut()
        .and_then(|run| run.steps.get_mut(index))
    else {
        return;
    };
    let name = step.name.clone();
    let news = match progress {
        Progress::Started(stop) => {
            step.state = State::Running(String::new());
            StepNews::Started(stop)
        }
        Progress::Doing(activity) => {
            step.tools += 1;
            step.state = State::Running(activity);
            return;
        }
        Progress::Event(event) => StepNews::Event(event),
        Progress::Finished(answered) => {
            step.state = if answered { State::Done } else { State::Failed };
            StepNews::Finished(answered)
        }
    };
    super::agents_panel::step(interface, index, &name, news);
}

/// The run's lines above the input: its name and stage, then each step with what it does.
pub fn live_lines(interface: &Interface) -> Vec<String> {
    let Some(run) = &interface.workflow else {
        return Vec::new();
    };
    let painter = interface.painter;
    let stages = run.steps.last().map_or(0, |step| step.stage + 1);
    let current = run
        .steps
        .iter()
        .find(|step| !matches!(step.state, State::Done | State::Failed))
        .map_or(stages, |step| step.stage + 1);
    let header = format!(
        "workflow {} · stage {current} of {stages} · esc stops all",
        run.name
    );
    let mut lines = vec![format!("  {}", painter.paint(Color::Leaf, &header))];
    let widest = run
        .steps
        .iter()
        .map(|step| step.name.chars().count())
        .max()
        .unwrap_or(0);
    let room = super::screen::terminal_width().saturating_sub(widest + 12);
    for step in &run.steps {
        let (mark, color, doing) = match &step.state {
            State::Waiting => ("·", Color::Dim, "waiting".to_owned()),
            State::Running(activity) if activity.is_empty() => {
                (render::WAITING_MARK, Color::Flame, "starting".to_owned())
            }
            State::Running(activity) => (render::WAITING_MARK, Color::Flame, activity.clone()),
            State::Done => (render::DONE_MARK, Color::Leaf, "done".to_owned()),
            State::Failed => (render::FAILED_MARK, Color::Rose, "failed".to_owned()),
        };
        let tools = match step.tools {
            0 => String::new(),
            1 => " · 1 tool".to_owned(),
            count => format!(" · {count} tools"),
        };
        let detail = crate::text::cut(&format!("{doing}{tools}"), room);
        lines.push(format!(
            "  {} {:<widest$}  {}",
            painter.paint(color, mark),
            step.name,
            painter.paint(Color::Dim, &detail)
        ));
    }
    lines
}

/// The run ended: the session comes back, the answers join the conversation and the last
/// stage's answers are shown in full.
fn finished(interface: &mut Interface, mut session: Box<Session>, outcomes: &[Outcome]) {
    let run = interface.workflow.take();
    let line = run
        .as_ref()
        .map_or_else(String::new, |run| run.line.clone());
    let last_stage = run
        .as_ref()
        .and_then(|run| run.steps.last().map(|step| step.stage));
    let stages: Vec<usize> = run.map_or_else(Vec::new, |run| {
        run.steps.iter().map(|step| step.stage).collect()
    });
    interface.turn.started = None;
    interface.approval = None;
    for outcome in outcomes {
        let line = match &outcome.answer {
            Ok(_) => format!("{} {}", render::DONE_MARK, outcome.name),
            Err(problem) => format!("{} {}: {problem}", render::FAILED_MARK, outcome.name),
        };
        interface.say(&line);
    }
    let report = report(outcomes);
    if !report.is_empty() {
        session.agent.add_exchange(&line, &report);
        session.save_checkpoints();
        let shown: Vec<&Outcome> = outcomes
            .iter()
            .zip(&stages)
            .filter(|(_, stage)| Some(**stage) == last_stage)
            .map(|(outcome, _)| outcome)
            .collect();
        interface.answer_text(&report_of(&shown));
        interface.end_answer();
    }
    interface.session = Some(session);
    interface.finished.push(String::new());
}

fn report(outcomes: &[Outcome]) -> String {
    report_of(&outcomes.iter().collect::<Vec<_>>())
}

/// The answered steps as Markdown, one heading each.
fn report_of(outcomes: &[&Outcome]) -> String {
    outcomes
        .iter()
        .filter_map(|outcome| {
            let answer = outcome.answer.as_ref().ok()?;
            Some(format!("## {}\n\n{answer}", outcome.name))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_has_a_heading_per_answered_step() {
        let outcomes = [
            Outcome {
                name: "One".into(),
                answer: Ok("first".into()),
            },
            Outcome {
                name: "Two".into(),
                answer: Err("stopped".into()),
            },
        ];
        assert_eq!(report(&outcomes), "## One\n\nfirst");
        assert_eq!(report(&outcomes[1..]), "");
    }
}
