//! Per-session selection generations and the Windows broker's SKK lookup policy.

use crate::broker_protocol::SHIFT;

const LOOKUP_TIMEOUT_MS: u64 = 3_000;
const ACTIVE: u32 = 4;
const NETWORK: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyPolicy {
    pub network: bool,
    pub modifiers: u32,
}

#[derive(Debug)]
struct PendingLookup {
    since: u64,
    reading: String,
}

#[derive(Debug)]
pub struct BrokerSession {
    generation: u64,
    pending: Option<PendingLookup>,
}

impl Default for BrokerSession {
    fn default() -> Self {
        Self {
            generation: 1,
            pending: None,
        }
    }
}

impl BrokerSession {
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    #[must_use]
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    #[must_use]
    pub fn key_policy(&self, permissions: u32, symbol: u32, modifiers: u32, now: u64) -> KeyPolicy {
        let cancel_lookup = symbol == u32::from(b' ')
            && self.pending.as_ref().is_some_and(|lookup| {
                modifiers == SHIFT || now.wrapping_sub(lookup.since) >= LOOKUP_TIMEOUT_MS
            });
        KeyPolicy {
            network: permissions & (ACTIVE | NETWORK) == ACTIVE | NETWORK && !cancel_lookup,
            modifiers: if cancel_lookup && modifiers == SHIFT {
                0
            } else {
                modifiers
            },
        }
    }

    #[must_use]
    pub fn continues_lookup(&self, old_reading: &str) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|lookup| lookup.reading == old_reading)
    }

    pub fn finish_key(&mut self, continues: bool, pending_reading: Option<&str>, now: u64) {
        if let Some(reading) = pending_reading {
            let since = self
                .pending
                .as_ref()
                .filter(|_| continues)
                .map_or(now, |lookup| lookup.since);
            if since == 0 {
                self.pending = None;
            } else if let Some(lookup) = &mut self.pending {
                lookup.since = since;
                reading.clone_into(&mut lookup.reading);
            } else {
                self.pending = Some(PendingLookup {
                    since,
                    reading: reading.into(),
                });
            }
        } else {
            self.pending = None;
        }
        self.advance_generation();
    }

    #[must_use]
    pub fn can_select(&self, generation: u64, selecting: bool, index: usize, count: usize) -> bool {
        generation == self.generation && selecting && index < count
    }

    pub fn advance_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn reset(&mut self) {
        self.pending = None;
        self.advance_generation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: u32 = b' ' as u32;

    fn finish_key(state: &mut BrokerSession, before: &str, after: Option<&str>, now: u64) {
        state.finish_key(state.continues_lookup(before), after, now);
    }

    #[test]
    fn pending_lookup_keeps_its_start_until_the_reading_changes() {
        let mut state = BrokerSession::default();
        finish_key(&mut state, "▽か", Some("▽か"), 100);
        finish_key(&mut state, "▽か", Some("▽か"), 900);
        assert!(state.key_policy(ACTIVE | NETWORK, SPACE, 0, 3_099).network);
        assert!(!state.key_policy(ACTIVE | NETWORK, SPACE, 0, 3_100).network);

        finish_key(&mut state, "▽かく", Some("▽かく"), 3_000);
        assert!(state.key_policy(ACTIVE | NETWORK, SPACE, 0, 5_999).network);
        assert!(!state.key_policy(ACTIVE | NETWORK, SPACE, 0, 6_000).network);
    }

    #[test]
    fn plain_shift_space_cancels_pending_lookup() {
        let mut state = BrokerSession::default();
        finish_key(&mut state, "", Some("▽か"), 100);
        let permissions = ACTIVE | NETWORK;
        assert_eq!(
            state.key_policy(permissions, SPACE, SHIFT, 101),
            KeyPolicy {
                network: false,
                modifiers: 0,
            },
        );
        let control_shift = SHIFT | 4;
        assert!(
            state
                .key_policy(permissions, SPACE, control_shift, 101)
                .network
        );
        let expired = state.key_policy(permissions, SPACE, control_shift, 3_100);
        assert!(!expired.network);
        assert_eq!(expired.modifiers, control_shift);
        assert!(
            state
                .key_policy(permissions, u32::from(b'x'), 0, 3_100)
                .network
        );

        finish_key(&mut state, "▽か", None, 3_101);
        assert!(!state.pending());
        assert!(state.key_policy(permissions, SPACE, SHIFT, 3_102).network);
    }

    #[test]
    fn inactive_input_inhibits_network() {
        let policy = BrokerSession::default().key_policy(NETWORK, SPACE, SHIFT, 100);
        assert_eq!(
            policy,
            KeyPolicy {
                network: false,
                modifiers: SHIFT,
            },
        );
    }

    #[test]
    fn zero_start_does_not_mark_lookup_pending() {
        let mut state = BrokerSession::default();
        finish_key(&mut state, "", Some("▽か"), 0);
        assert!(!state.pending());
        finish_key(&mut state, "▽か", Some("▽か"), 123);
        finish_key(&mut state, "▽か", Some("▽か"), 0);
        assert!(state.pending());
    }

    #[test]
    fn selection_is_checked_before_advancing_generation() {
        let mut state = BrokerSession::default();
        assert_eq!(state.generation(), 1);
        assert!(state.can_select(1, true, 0, 1));
        assert!(!state.can_select(0, true, 0, 1));
        assert!(!state.can_select(1, false, 0, 1));
        assert!(!state.can_select(1, true, 1, 1));
        assert_eq!(state.generation(), 1);

        finish_key(&mut state, "", Some("▽か"), 100);
        assert!(!state.can_select(1, true, 0, 1));
        assert!(state.can_select(2, true, 0, 1));
        state.advance_generation();
        assert!(state.pending());
        state.reset();
        assert!(!state.pending());
        assert_eq!(state.generation(), 4);
    }
}
