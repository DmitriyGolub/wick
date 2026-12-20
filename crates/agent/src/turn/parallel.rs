//! Calls that only read run at once on threads, and one can start while the reply still
//! streams: as soon as its arguments parse, it runs, and its result is used only if the
//! finished reply holds the same call. Reading twice changes nothing, so a discarded start
//! costs only the time it took.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use serde_json::Value;

use super::calls::{Ready, announce, finish};
use super::draft::PendingCall;
use super::{Agent, Host, ToolReply, ToolRunner};
use crate::permissions::{Decision, Permissions};

/// Threads for one batch at most; a longer batch runs in parts.
const MOST_AT_ONCE: usize = 8;

/// A call started before the reply ended.
struct Early {
    id: String,
    name: String,
    arguments: Value,
    result: Receiver<ToolReply>,
}

/// Calls started while the reply streamed, waiting to be claimed.
#[derive(Default)]
pub struct Started {
    calls: Vec<Early>,
}

impl Started {
    /// The early result of this call, if one was started with exactly these arguments.
    fn claim(&mut self, ready: &Ready) -> Option<Receiver<ToolReply>> {
        let position = self.calls.iter().position(|early| early.id == ready.id)?;
        let early = self.calls.swap_remove(position);
        (early.name == ready.name && early.arguments == ready.arguments).then_some(early.result)
    }
}

/// Watches the calls of a streaming reply and starts each read-only one once its arguments
/// are complete.
pub struct Speculation {
    reader: Arc<dyn ToolRunner>,
    permissions: Permissions,
    root: PathBuf,
    started: Started,
}

impl Agent {
    /// Early starts need a host that runs tools on threads and no hooks, since a
    /// `PreToolUse` hook may block or change a call before it runs.
    pub(super) fn speculation(&self, host: &dyn Host) -> Option<Speculation> {
        if self.hooks.runner.is_some() {
            return None;
        }
        Some(Speculation {
            reader: host.reader()?,
            permissions: self.permissions.clone(),
            root: self.root.clone(),
            started: Started::default(),
        })
    }
}

impl Speculation {
    pub fn offer(&mut self, call: &PendingCall) {
        if !call.arguments.trim_end().ends_with('}')
            || self.started.calls.iter().any(|early| early.id == call.id)
        {
            return;
        }
        let Ok(arguments) = serde_json::from_str::<Value>(&call.arguments) else {
            return;
        };
        if !arguments.is_object()
            || !self.permissions.reads_only(&call.name, &arguments)
            || self.permissions.decide(&call.name, &arguments, &self.root) != Decision::Allow
        {
            return;
        }
        let (sender, result) = channel();
        let reader = Arc::clone(&self.reader);
        let (name, given) = (call.name.clone(), arguments.clone());
        std::thread::spawn(move || {
            let _ = sender.send(reader.run(&name, &given));
        });
        self.started.calls.push(Early {
            id: call.id.clone(),
            name: call.name.clone(),
            arguments,
            result,
        });
    }

    pub fn into_started(self) -> Started {
        self.started
    }
}

/// Runs read-only calls that follow each other, at once when the host can, and puts each reply
/// at its call's place.
pub fn run_batch(
    agent: &mut Agent,
    host: &mut dyn Host,
    batch: Vec<(usize, Ready)>,
    early: &mut Started,
    replies: &mut [Option<ToolReply>],
) {
    let Some(reader) = host.reader() else {
        for (index, ready) in batch {
            announce(host, &ready);
            let reply = host.run_tool(&ready.name, &ready.arguments);
            replies[index] = Some(finish(agent, host, ready, reply));
        }
        return;
    };
    for (_, ready) in &batch {
        announce(host, ready);
    }
    let mut results = Vec::with_capacity(batch.len());
    for part in batch.chunks(MOST_AT_ONCE) {
        results.extend(together(reader.as_ref(), part, early));
    }
    for ((index, ready), reply) in batch.into_iter().zip(results) {
        host.show_result(&ready.name, &ready.summary, &reply);
        replies[index] = Some(finish(agent, host, ready, reply));
    }
}

fn together(
    reader: &dyn ToolRunner,
    part: &[(usize, Ready)],
    early: &mut Started,
) -> Vec<ToolReply> {
    let claimed: Vec<Option<Receiver<ToolReply>>> =
        part.iter().map(|(_, ready)| early.claim(ready)).collect();
    std::thread::scope(|scope| {
        let running: Vec<_> = part
            .iter()
            .zip(claimed)
            .map(|((_, ready), claimed)| match claimed {
                Some(result) => Err(result),
                None => Ok(scope.spawn(|| reader.run(&ready.name, &ready.arguments))),
            })
            .collect();
        running
            .into_iter()
            .map(|running| {
                let reply = match running {
                    Ok(thread) => thread.join().ok(),
                    Err(result) => result.recv().ok(),
                };
                reply.unwrap_or_else(|| ToolReply::text("the tool stopped unexpectedly", true))
            })
            .collect()
    })
}

#[cfg(test)]
mod tests;
