//! The cache doctor: compares each request with the one before it and says why the server's
//! prompt cache could not be reused, as pi's cache miss notices do. A local server reads every
//! token after the first change again, which on a long conversation costs seconds to minutes.

use serde_json::Value;
use wick_wire::{PromptPrint, Usage};

/// Misses of this many prompt tokens or fewer are noise: servers cache in blocks.
const NOISE_TOKENS: u64 = 512;
/// A server miss is shown only on a prefix at least this long that lost more than
/// `SHOWN_MISSED_SHARE` of it: smaller ones cost little and stay in `/status`.
const SHOWN_PREFIX_TOKENS: u64 = 4096;
const SHOWN_MISSED_SHARE: f64 = 0.5;

#[derive(Debug, Default)]
pub struct CacheDoctor {
    previous: Option<PromptPrint>,
    previous_prompt_tokens: u64,
    /// Some reply reported cached tokens, so a reply with none means a miss and not a server
    /// that never says.
    reported: bool,
    /// The prefix of the request in flight changed; its low cache count is already explained.
    changed: bool,
    /// Why the next change is expected, such as a fold; such a change is not shown as a miss.
    expected: Option<String>,
    /// Subagents that used the server since the last request of this agent.
    subagent_runs: usize,
    /// The last request's cache count was low with an unchanged prefix.
    server_missed: bool,
    /// The remote provider already named for dropping its cache; later misses go to `/status`.
    blamed: Option<String>,
    pub misses: usize,
    pub last: Option<String>,
    pub prefix_hash: u64,
}

impl CacheDoctor {
    /// Checks a request about to be sent; returns the line to show when its prefix changed.
    pub(crate) fn before_request(&mut self, body: &Value) -> Option<String> {
        let print = PromptPrint::of(body);
        self.prefix_hash = print.hash();
        let change = self
            .previous
            .as_ref()
            .and_then(|previous| print.first_change(previous));
        self.previous = Some(print);
        self.changed = change.is_some();
        let expected = self.expected.take();
        let change = change?;
        let line = format!("cache miss: {} changed ({})", change.place, change.detail);
        if let Some(reason) = expected {
            self.last = Some(format!("{line} ({reason})"));
            return None;
        }
        self.misses += 1;
        self.last = Some(line.clone());
        Some(line)
    }

    /// Checks what the server says it reused; returns the line to show when it reused much less
    /// than the unchanged prefix of the last request. `remote` names a provider that is not on
    /// this machine: it is told once that the miss is its own, since a proxy that spreads
    /// requests over several upstreams misses on and off for the whole session.
    pub(crate) fn after_reply(&mut self, usage: Usage, remote: Option<&str>) -> Option<String> {
        let prompt = usage.input + usage.cache_read;
        let expected = self.previous_prompt_tokens.min(prompt);
        let shared = std::mem::take(&mut self.subagent_runs) > 0;
        if prompt > 0 {
            self.previous_prompt_tokens = prompt;
        }
        self.reported |= usage.cache_read > 0;
        let missed = expected.saturating_sub(usage.cache_read);
        if !self.reported || self.changed || missed <= NOISE_TOKENS {
            self.server_missed = false;
            return None;
        }
        let cause = if shared {
            "a subagent used the server's cache in between"
        } else {
            "the prefix was the same, so the server dropped its cache or gave the slot to another request"
        };
        self.misses += 1;
        self.last = Some(format!(
            "cache miss: the server reused {} of {expected} prompt tokens; {cause}",
            usage.cache_read
        ));
        let repeated = std::mem::replace(&mut self.server_missed, true);
        let large =
            expected >= SHOWN_PREFIX_TOKENS && missed as f64 > expected as f64 * SHOWN_MISSED_SHARE;
        if let Some(provider) = remote.filter(|_| !shared) {
            let first = large && self.blamed.is_none();
            if first {
                self.blamed = Some(provider.to_owned());
            }
            return first.then(|| {
                format!(
                    "cache miss: {provider} reused {} of {expected} prompt tokens though wick sent \
                     the same prefix; this is the provider's cache, not wick. Later misses are \
                     counted in /status",
                    usage.cache_read
                )
            });
        }
        (!repeated && large).then(|| {
            format!(
                "cache miss: {missed} of {expected} prompt tokens read again · /status says why"
            )
        })
    }

    /// The next change of the prefix is on purpose; `reason` goes to `/status`.
    pub fn expect(&mut self, reason: &str) {
        self.expected = Some(reason.to_owned());
    }

    /// A subagent ran on the same server since the last request.
    pub(crate) fn shared_with_subagent(&mut self) {
        self.subagent_runs += 1;
    }

    /// A new conversation: nothing before it to compare with.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// Lines for `/status`: how much came from the cache, and the last miss.
    pub fn status(&self, usage: Usage) -> Vec<String> {
        let reuse = if self.reported {
            format!(
                "{:.0}% of prompt tokens from the cache",
                usage.cache_hit_rate() * 100.0
            )
        } else {
            "the server does not report cached tokens".to_owned()
        };
        let mut lines = vec![format!(
            "{reuse} · {} misses · prefix {:016x}",
            self.misses, self.prefix_hash
        )];
        lines.extend(self.last.as_ref().map(|line| format!("last {line}")));
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body(tools: &[&str], messages: usize) -> Value {
        let mut wire = vec![json!({"role": "system", "content": "rules"})];
        wire.extend((0..messages).map(|index| json!({"role": "user", "content": index})));
        let tools: Vec<Value> = tools
            .iter()
            .map(|name| json!({"function": {"name": name}}))
            .collect();
        json!({"model": "m", "messages": wire, "tools": tools})
    }

    fn usage(prompt: u64, cached: u64) -> Usage {
        Usage {
            input: prompt - cached,
            cache_read: cached,
            ..Usage::default()
        }
    }

    #[test]
    fn a_changed_tool_list_is_named_once() {
        let mut doctor = CacheDoctor::default();
        assert_eq!(doctor.before_request(&body(&["read"], 1)), None);
        assert_eq!(doctor.before_request(&body(&["read"], 2)), None);
        assert_eq!(
            doctor.before_request(&body(&["read", "mcp__docs__find"], 3)),
            Some("cache miss: tool list changed (added mcp__docs__find)".into())
        );
        assert_eq!(doctor.after_reply(usage(5000, 0), None), None);
        assert_eq!(doctor.misses, 1);
    }

    #[test]
    fn an_expected_change_is_kept_for_status_only() {
        let mut doctor = CacheDoctor::default();
        doctor.before_request(&body(&[], 4));
        doctor.expect("conversation folded");
        assert_eq!(doctor.before_request(&body(&["read"], 2)), None);
        assert!(
            doctor
                .last
                .as_deref()
                .is_some_and(|line| line.ends_with("(conversation folded)"))
        );
        assert_eq!(doctor.misses, 0);
    }

    #[test]
    fn a_server_that_drops_its_cache_is_reported_once_in_a_row() {
        let mut doctor = CacheDoctor::default();
        doctor.before_request(&body(&[], 1));
        assert_eq!(doctor.after_reply(usage(4000, 0), None), None);
        doctor.before_request(&body(&[], 2));
        assert_eq!(doctor.after_reply(usage(5000, 3900), None), None);
        doctor.before_request(&body(&[], 3));
        let line = doctor.after_reply(usage(6000, 100), None);
        assert!(line.is_some_and(|line| line.contains("4900 of 5000")));
        assert!(
            doctor
                .last
                .as_ref()
                .is_some_and(|last| last.contains("reused 100 of 5000"))
        );
        doctor.before_request(&body(&[], 4));
        assert_eq!(doctor.after_reply(usage(7000, 0), None), None);
        assert_eq!(doctor.misses, 2);
    }

    #[test]
    fn a_server_that_never_reports_is_not_blamed() {
        let mut doctor = CacheDoctor::default();
        doctor.before_request(&body(&[], 1));
        doctor.after_reply(usage(4000, 0), None);
        doctor.before_request(&body(&[], 2));
        assert_eq!(doctor.after_reply(usage(5000, 0), None), None);
        assert!(doctor.status(Usage::default())[0].contains("does not report"));
    }

    #[test]
    fn a_small_or_partial_server_miss_stays_in_status() {
        let mut doctor = CacheDoctor::default();
        doctor.before_request(&body(&[], 1));
        doctor.after_reply(usage(3000, 0), None);
        doctor.before_request(&body(&[], 2));
        doctor.after_reply(usage(3630, 2900), None);
        doctor.before_request(&body(&[], 3));
        assert_eq!(doctor.after_reply(usage(4000, 1604), None), None);
        assert_eq!(doctor.misses, 1);
        assert!(doctor.last.is_some());
    }

    #[test]
    fn a_remote_provider_is_named_once_for_its_own_misses() {
        let mut doctor = CacheDoctor::default();
        doctor.before_request(&body(&[], 1));
        doctor.after_reply(usage(60000, 0), Some("claudehub"));
        doctor.before_request(&body(&[], 2));
        doctor.after_reply(usage(61000, 60000), Some("claudehub"));
        doctor.before_request(&body(&[], 3));
        let line = doctor.after_reply(usage(63770, 0), Some("claudehub"));
        assert!(line.is_some_and(
            |line| line.contains("claudehub reused 0 of 61000") && line.contains("not wick")
        ));
        doctor.before_request(&body(&[], 4));
        doctor.after_reply(usage(64000, 63770), Some("claudehub"));
        doctor.before_request(&body(&[], 5));
        assert_eq!(doctor.after_reply(usage(65000, 0), Some("claudehub")), None);
        assert_eq!(doctor.misses, 2);
    }
}
