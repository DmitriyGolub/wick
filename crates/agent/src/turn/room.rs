//! Room in the window during a turn: before each request the conversation is checked against
//! the budget, as pi's `isContextOverflow` check does, and room is freed when it would not fit.
//! When the provider still says it is too long, room is freed once more and the request sent
//! again.

use wick_wire::WireError;

use super::compact::{CHARACTERS_PER_TOKEN, estimate};
use super::draft::Draft;
use super::parallel::Speculation;
use super::{Agent, Host};
use crate::bus::AgentEvent;

impl Agent {
    /// One reply, with room freed before the request when the conversation would pass the
    /// limit, and once more when the provider refuses it as too long.
    pub(super) fn reply_within_budget(
        &mut self,
        host: &mut dyn Host,
    ) -> Result<(Draft, Option<Speculation>), WireError> {
        if let Some(limit) = self.budget.limit()
            && self.context_tokens() >= limit
        {
            self.free_room(host, limit);
        }
        let mut retried = false;
        loop {
            let body = self.request(&self.history, &self.tools);
            let mut early = self.speculation(host);
            match self.send_checked(host, &body, early.as_mut()) {
                Ok(draft) => return Ok((draft, early)),
                Err(error)
                    if !retried && error.is_context_overflow() && self.free_room(host, 0) =>
                {
                    retried = true;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// The size of the next request in tokens: the server's last count where it still holds,
    /// an estimate of the system prompt, the tools and the messages otherwise.
    pub fn context_tokens(&self) -> u64 {
        let tools: usize = self
            .tools
            .iter()
            .map(|tool| {
                tool.name.len() + tool.description.len() + tool.parameters.to_string().len()
            })
            .sum();
        let fixed = u64::try_from((self.system.len() + tools) / CHARACTERS_PER_TOKEN).unwrap_or(0);
        self.budget
            .tokens(&self.history, fixed + estimate(&self.history))
    }

    /// Clears old outputs, folds older turns, then clears outputs of this turn too, and stops
    /// once the conversation is below `limit`. True when anything was freed.
    fn free_room(&mut self, host: &mut dyn Host, limit: u64) -> bool {
        let keep = self.budget.keep_tokens();
        let before = self.context_tokens();
        let mut freed = self
            .mask_old_outputs(keep, self.budget.clear_at_least())
            .tokens;
        if before.saturating_sub(freed) >= limit
            && let Some(folded) = self.fold_older_turns(keep)
        {
            freed += folded.before.saturating_sub(folded.after);
        }
        if before.saturating_sub(freed) >= limit {
            freed += self.mask_all_but(keep).tokens;
        }
        if freed == 0 {
            return false;
        }
        host.event(AgentEvent::Notice(format!(
            "the conversation was near the model's limit; about {freed} tokens of old output and turns were set aside"
        )));
        true
    }
}
