//! What a turn costs as it runs: requests and dollars, a one-time hint when a turn gets
//! expensive, and the `[limits]` that stop it.

use std::sync::atomic::Ordering;

use super::Interface;
use crate::style::Color;

/// A turn past this many requests, or these dollars, gets the hint once a session.
const HINT_REQUESTS: u64 = 30;
const HINT_DOLLARS: f64 = 0.10;

/// What the session and the running turn asked the model, for `/usage` and the limits.
#[derive(Debug, Default)]
pub struct Requests {
    /// Model requests this conversation, one per reply.
    pub count: u64,
    /// The prompt tokens of all of them, for the average prompt.
    pub prompt_tokens: u64,
    /// Requests of the running turn.
    pub turn: u64,
    /// What the conversation had cost when the turn started.
    pub dollars_before_turn: f64,
    /// `[limits] turn_requests` and `turn_dollars`.
    pub most_per_turn: Option<u64>,
    pub most_dollars_per_turn: Option<f64>,
    /// The hint about an expensive turn was shown.
    pub hinted: bool,
}

impl Requests {
    pub fn from_config(config: &crate::config::Config) -> Self {
        Self {
            most_per_turn: config.limits.turn_requests,
            most_dollars_per_turn: config.limits.turn_dollars,
            ..Self::default()
        }
    }

    /// `12 requests · avg prompt 98.0k · cache 11%`, or nothing before the first request.
    /// The cache share is left out when the server never reported one.
    pub fn summary(&self, cache_share: Option<f64>) -> Option<String> {
        let average = self.prompt_tokens.checked_div(self.count)?;
        let cache = cache_share.map_or_else(String::new, |share| {
            format!(" · cache {:.0}%", share * 100.0)
        });
        Some(format!(
            "{} · avg prompt {}{cache}",
            crate::text::counted(usize::try_from(self.count).unwrap_or(usize::MAX), "request"),
            crate::render::thousands(average),
        ))
    }

    /// The limit the turn has reached, said as the reason it stops.
    fn reached(&self, turn_dollars: f64) -> Option<String> {
        if let Some(most) = self.most_per_turn.filter(|most| self.turn >= *most) {
            return Some(format!(
                "stopped: this turn made {} requests, the most [limits] turn_requests allows ({most})",
                self.turn
            ));
        }
        let most = self
            .most_dollars_per_turn
            .filter(|most| turn_dollars >= *most)?;
        Some(format!(
            "stopped: this turn cost ${turn_dollars:.2}, the most [limits] turn_dollars allows (${most:.2})"
        ))
    }
}

impl Interface {
    /// A turn starts: its requests and cost count from here.
    pub(super) fn turn_cost_starts(&mut self) {
        self.meter.requests.turn = 0;
        self.meter.requests.dollars_before_turn = self.meter.spend.dollars;
    }

    /// One more request answered: counts it, hints once when the turn gets expensive, and
    /// stops the turn at a configured limit.
    pub(super) fn request_answered(&mut self, prompt_tokens: u64) {
        let requests = &mut self.meter.requests;
        requests.count += 1;
        requests.turn += 1;
        requests.prompt_tokens += prompt_tokens;
        let turn_dollars = self.meter.spend.dollars - requests.dollars_before_turn;
        if let Some(reason) = requests.reached(turn_dollars) {
            self.turn.cancel.store(true, Ordering::Relaxed);
            self.end_answer();
            self.flush_explored();
            self.separate_step();
            self.finished
                .push(format!("  {}", self.painter.paint(Color::Amber, &reason)));
            return;
        }
        let expensive = requests.turn > HINT_REQUESTS || turn_dollars > HINT_DOLLARS;
        if expensive && !std::mem::replace(&mut requests.hinted, true) {
            let cached = crate::render::cache_share(self.meter.usage).map_or_else(
                || "the provider reports no cache".to_owned(),
                |share| format!("the provider says {share}"),
            );
            let hint = format!(
                "each step resends the whole context (~{}); {cached} · /usage shows more · [limits] turn_requests or turn_dollars stops a turn",
                crate::render::thousands(prompt_tokens),
            );
            self.end_answer();
            self.say(&hint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_sum_up_and_limits_stop_the_turn() {
        let mut requests = Requests {
            most_per_turn: Some(3),
            most_dollars_per_turn: Some(0.5),
            ..Requests::default()
        };
        assert_eq!(requests.summary(Some(0.0)), None);
        requests.count = 4;
        requests.prompt_tokens = 400_000;
        assert_eq!(
            requests.summary(Some(0.11)).as_deref(),
            Some("4 requests · avg prompt 100.0k · cache 11%")
        );
        assert_eq!(
            requests.summary(None).as_deref(),
            Some("4 requests · avg prompt 100.0k")
        );
        requests.turn = 2;
        assert_eq!(requests.reached(0.1), None);
        assert!(
            requests
                .reached(0.6)
                .is_some_and(|reason| reason.contains("$0.60"))
        );
        requests.turn = 3;
        assert!(
            requests
                .reached(0.0)
                .is_some_and(|reason| reason.contains("turn_requests allows (3)"))
        );
    }
}
