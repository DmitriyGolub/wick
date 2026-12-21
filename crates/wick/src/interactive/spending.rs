//! What this session spent, by model and by kind, each reply written to the spend ledger as
//! it comes; `/usage` shows it with today, the last 7 and the last 30 days from the ledger.

use std::collections::BTreeMap;
use std::path::PathBuf;

use wick_wire::Usage;

use super::Interface;
use crate::pricing::{Price, Spend};
use crate::spend::{self, Kind, Record, Totals};

const WEEK_DAYS: u64 = 7;
const MONTH_DAYS: u64 = 30;
const DAY_SECONDS: u64 = 86_400;

pub struct Spending {
    file: PathBuf,
    session: String,
    /// The model runs on this machine, so it costs nothing.
    local: bool,
    tallies: BTreeMap<(String, Kind), Tally>,
    /// Today in the ledger, this session's replies included.
    today: Totals,
    today_start: u64,
    /// Subagent tokens the relay sends twice; the plain copy is not counted again.
    relayed: Vec<Usage>,
}

#[derive(Default)]
struct Tally {
    usage: Usage,
    totals: Totals,
}

impl Spending {
    /// Prunes the ledger and reads what today cost so far.
    pub fn load(state: &std::path::Path) -> Self {
        let file = spend::ledger_file(state);
        let now = crate::clock::now();
        let _ = spend::prune(&file, now);
        let today_start = spend::day_start(now);
        let today = spend::totals_since(&file, &[today_start])[0];
        Self {
            file,
            session: String::new(),
            local: false,
            tallies: BTreeMap::new(),
            today,
            today_start,
            relayed: Vec::new(),
        }
    }

    pub fn is_local(&self) -> bool {
        self.local
    }

    pub fn today(&self) -> Totals {
        self.today
    }

    /// The tokens and cost of the main conversation alone.
    pub fn main(&self) -> (Usage, Totals) {
        let mut usage = Usage::default();
        let mut totals = Totals::default();
        for ((_, kind), tally) in &self.tallies {
            if *kind == Kind::Main {
                usage.add(tally.usage);
                merge(&mut totals, tally.totals);
            }
        }
        (usage, totals)
    }

    /// Counts a reply or a made medium and writes its ledger line.
    pub fn record(&mut self, model: &str, kind: Kind, usage: Usage, price: Option<Price>) {
        self.record_with(model, kind, None, usage, dollars(usage, price, self.local));
    }

    fn record_with(
        &mut self,
        model: &str,
        kind: Kind,
        media: Option<String>,
        usage: Usage,
        dollars: Option<f64>,
    ) {
        let tally = self.tallies.entry((model.to_owned(), kind)).or_default();
        tally.usage.add(usage);
        tally.totals.add(dollars, self.local);
        self.today.add(dollars, self.local);
        let record = Record {
            at: crate::clock::now(),
            session: self.session.clone(),
            model: model.to_owned(),
            kind,
            media,
            usage,
            dollars,
            local: self.local,
        };
        let _ = spend::append(&self.file, &record);
    }

    /// A subagent's tokens, which the plain event after this one repeats.
    pub fn record_relayed(&mut self, model: &str, usage: Usage, price: Option<Price>) {
        self.relayed.push(usage);
        self.record(model, Kind::Subagent, usage, price);
    }

    /// True when `usage` is the plain copy of a subagent's tokens already counted.
    pub fn was_relayed(&mut self, usage: Usage) -> bool {
        let position = self.relayed.iter().position(|relayed| *relayed == usage);
        position.map(|index| self.relayed.remove(index)).is_some()
    }
}

fn dollars(usage: Usage, price: Option<Price>, local: bool) -> Option<f64> {
    if local {
        return Some(0.0);
    }
    let mut spend = Spend::default();
    spend.add(&usage, price);
    spend.known()
}

fn merge(total: &mut Totals, other: Totals) {
    total.dollars += other.dollars;
    total.unknown += other.unknown;
    total.local += other.local;
    total.lines += other.lines;
}

/// Keeps the session's id and whether its model is local and free for the next ledger lines,
/// and starts a new day's count at midnight UTC. A local model with a configured price is not
/// free: the price counts.
pub fn remember_session(interface: &mut Interface) {
    let priced = interface.meter.price.is_some();
    if let Some(agent) = interface.session.as_ref().map(|session| &session.agent) {
        let spending = &mut interface.spending;
        spending.local = !priced && crate::providers::is_local(&agent.target.endpoint.base_url);
        if let Some(stem) = agent.session.as_ref().and_then(|log| log.path.file_stem()) {
            let id = stem.to_string_lossy();
            if spending.session != id {
                spending.session = id.into_owned();
            }
        }
    }
    let start = spend::day_start(crate::clock::now());
    if start != interface.spending.today_start {
        interface.spending.today_start = start;
        interface.spending.today = spend::totals_since(&interface.spending.file, &[start])[0];
    }
}

/// A made image or video: its cost when the tool said it, as `$0.40`.
pub fn media(interface: &mut Interface, tool: &str, output: &str, is_error: bool) {
    let kind = match tool {
        wick_tools::IMAGE_TOOL => "image",
        wick_tools::VIDEO_TOOL => "video",
        _ => return,
    };
    if is_error {
        return;
    }
    let dollars = output
        .split(['(', ',', ')', ' '])
        .find_map(|part| part.strip_prefix('$')?.parse::<f64>().ok());
    let model = interface.model.name.clone();
    let spending = &mut interface.spending;
    let usage = Usage::default();
    spending.record_with(&model, Kind::Media, Some(kind.into()), usage, dollars);
}

/// The lines `/usage` adds: this session by model and by kind, then the ledger's spans.
pub fn usage_lines(interface: &Interface) -> Vec<String> {
    let spending = &interface.spending;
    let mut lines = Vec::new();
    let mut by_model: BTreeMap<&str, Tally> = BTreeMap::new();
    let mut by_kind: BTreeMap<Kind, Totals> = BTreeMap::new();
    for ((model, kind), tally) in &spending.tallies {
        let sum = by_model.entry(model).or_default();
        sum.usage.add(tally.usage);
        merge(&mut sum.totals, tally.totals);
        merge(by_kind.entry(*kind).or_default(), tally.totals);
    }
    for (model, tally) in &by_model {
        lines.push(format!(
            "model    {model} · {} · {}",
            crate::render::in_out(tally.usage),
            tally.totals.label()
        ));
    }
    for (kind, totals) in &by_kind {
        lines.push(format!("kind     {} · {}", kind.name(), totals.label()));
    }
    let now = crate::clock::now();
    let starts = [
        spend::day_start(now),
        now.saturating_sub(WEEK_DAYS * DAY_SECONDS),
        now.saturating_sub(MONTH_DAYS * DAY_SECONDS),
    ];
    let spans = spend::totals_since(&spending.file, &starts);
    for (name, totals) in ["today  ", "7 days ", "30 days"].iter().zip(spans) {
        lines.push(format!("{name}  {}", totals.label()));
    }
    lines
}
