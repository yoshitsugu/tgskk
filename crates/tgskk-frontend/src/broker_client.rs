//! Windows broker client policy: reply acceptance, reconnect scheduling and
//! the local-fallback decisions that do not depend on the transport.

use crate::broker_protocol::{ACTIVE, AI, NETWORK, Op, flag};
use crate::broker_settings::ReloadBackoff;

const FIRST_RETRY_MS: u64 = 1_000;
const MAX_RETRY_MS: u64 = 30_000;
const REFRESH_INTERVAL_MS: u64 = 1_000;

/// Values match `TGSKK_BROKER_REPLY_*` in tgskk-broker-client.h.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reply {
    Accepted = 0,
    Stale = 1,
    Reloading = 2,
    Rejected = 3,
}

/// Classifies a decoded reply against the request that the client sent.
/// `epoch` is 0 until the first reply fixes the broker instance.
#[must_use]
pub fn classify_reply(
    sequence: u64,
    epoch: u64,
    reply_sequence: u64,
    reply_epoch: u64,
    flags: u32,
    failed: bool,
) -> Reply {
    if reply_sequence != sequence || (epoch != 0 && epoch != reply_epoch) {
        Reply::Stale
    } else if flags & flag::RELOAD_DEFERRED != 0 {
        Reply::Reloading
    } else if failed {
        Reply::Rejected
    } else {
        Reply::Accepted
    }
}

/// Whether a request that the broker deferred for a reload may run on the
/// local session instead. The broker did not execute it, but a candidate
/// choice or an unfinished composition belongs to the broker session.
#[must_use]
pub fn runs_locally_after_reload(op: Op, idle: bool) -> bool {
    idle && !matches!(op, Op::Choose | Op::Select)
}

#[must_use]
pub fn permissions(ai: bool, network: bool) -> u32 {
    ACTIVE | if ai { AI } else { 0 } | if network { NETWORK } else { 0 }
}

/// Reconnect and settings-refresh timing for one client input.
/// Times are monotonic milliseconds sampled by the caller.
pub struct Reconnect {
    retry_at: u64,
    retry_delay: u64,
    refresh_at: u64,
    rejected: ReloadBackoff,
}

impl Default for Reconnect {
    fn default() -> Self {
        Self {
            retry_at: 0,
            retry_delay: FIRST_RETRY_MS,
            refresh_at: 0,
            rejected: ReloadBackoff::default(),
        }
    }
}

impl Reconnect {
    /// Forgets the scheduled retry time, as when an attempt starts or a
    /// connection is adopted; the next retry is scheduled afresh.
    pub fn clear_retry(&mut self) {
        self.retry_at = 0;
    }

    /// Restarts the backoff at 1 s, as after adopting the broker or new
    /// fallback settings, or losing a working connection.
    pub fn reset_backoff(&mut self) {
        self.retry_delay = FIRST_RETRY_MS;
    }

    /// Whether a disconnected input should start another attempt now.
    /// Each attempt doubles the delay before the next one, up to 30 s.
    /// A true result already counts the attempt, even if starting it fails.
    #[must_use]
    pub fn retry_due(&mut self, now: u64) -> bool {
        if self.retry_at == 0 {
            self.retry_at = now.wrapping_add(self.retry_delay);
        }
        if now < self.retry_at {
            return false;
        }
        self.retry_at = 0;
        self.retry_delay = MAX_RETRY_MS.min(self.retry_delay * 2);
        true
    }

    /// Whether an idle input should check its settings again now.
    #[must_use]
    pub fn refresh_due(&mut self, now: u64) -> bool {
        if now < self.refresh_at {
            return false;
        }
        self.refresh_at = now.wrapping_add(REFRESH_INTERVAL_MS);
        true
    }

    /// Whether settings with this fingerprint may be tried for the local
    /// fallback; a rejected fingerprint waits as long as a rejected broker
    /// settings reload.
    #[must_use]
    pub fn may_try_settings(&self, fingerprint: u64, now: u64) -> bool {
        self.rejected.error(fingerprint, now).is_none()
    }

    pub fn reject_settings(&mut self, fingerprint: u64, now: u64) {
        self.rejected.record(fingerprint, now, c"");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_classified_in_the_previous_order() {
        assert_eq!(classify_reply(3, 0, 3, 9, 0, false), Reply::Accepted);
        assert_eq!(classify_reply(3, 9, 3, 9, 0, false), Reply::Accepted);
        assert_eq!(classify_reply(3, 9, 2, 9, 0, false), Reply::Stale);
        let deferred = flag::RELOAD_DEFERRED;
        assert_eq!(classify_reply(3, 9, 3, 8, deferred, true), Reply::Stale);
        assert_eq!(classify_reply(3, 9, 3, 9, deferred, true), Reply::Reloading);
        assert_eq!(
            classify_reply(3, 9, 3, 9, flag::CONSUMED, true),
            Reply::Rejected
        );
        assert_eq!(
            classify_reply(3, 9, 3, 9, deferred, false),
            Reply::Reloading
        );
    }

    #[test]
    fn reply_numbers_match_the_c_header() {
        let numbers = [
            Reply::Accepted,
            Reply::Stale,
            Reply::Reloading,
            Reply::Rejected,
        ]
        .map(|reply| reply as u32);
        assert_eq!(numbers, [0, 1, 2, 3]);
    }

    #[test]
    fn only_idle_actions_outside_selection_fall_back_after_reload() {
        assert!(runs_locally_after_reload(Op::Key, true));
        assert!(runs_locally_after_reload(Op::Reset, true));
        assert!(runs_locally_after_reload(Op::Mode, true));
        assert!(!runs_locally_after_reload(Op::Key, false));
        assert!(!runs_locally_after_reload(Op::Choose, true));
        assert!(!runs_locally_after_reload(Op::Select, true));
    }

    #[test]
    fn permissions_mark_the_context_as_supplied() {
        assert_eq!(permissions(false, false), 4);
        assert_eq!(permissions(true, false), 5);
        assert_eq!(permissions(false, true), 6);
        assert_eq!(permissions(true, true), 7);
    }

    #[test]
    fn retries_back_off_from_one_to_thirty_seconds() {
        let mut reconnect = Reconnect::default();
        assert!(!reconnect.retry_due(100));
        assert!(!reconnect.retry_due(1_099));
        assert!(reconnect.retry_due(1_100));
        let mut now = 1_100;
        for delay in [2_000, 4_000, 8_000, 16_000, 30_000, 30_000] {
            assert!(!reconnect.retry_due(now));
            assert!(!reconnect.retry_due(now + delay - 1));
            assert!(reconnect.retry_due(now + delay));
            now += delay;
        }
        reconnect.reset_backoff();
        assert!(!reconnect.retry_due(now));
        assert!(reconnect.retry_due(now + 1_000));
    }

    #[test]
    fn clearing_the_retry_reschedules_it() {
        let mut reconnect = Reconnect::default();
        assert!(!reconnect.retry_due(0));
        reconnect.clear_retry();
        assert!(!reconnect.retry_due(500));
        assert!(!reconnect.retry_due(1_499));
        assert!(reconnect.retry_due(1_500));
    }

    #[test]
    fn refresh_runs_at_most_once_a_second() {
        let mut reconnect = Reconnect::default();
        assert!(reconnect.refresh_due(0));
        assert!(!reconnect.refresh_due(999));
        assert!(reconnect.refresh_due(1_000));
        assert!(!reconnect.refresh_due(1_500));
    }

    #[test]
    fn rejected_settings_wait_thirty_seconds() {
        let mut reconnect = Reconnect::default();
        assert!(reconnect.may_try_settings(7, 0));
        reconnect.reject_settings(7, 100);
        assert!(!reconnect.may_try_settings(7, 30_099));
        assert!(reconnect.may_try_settings(8, 100));
        assert!(reconnect.may_try_settings(7, 30_100));
    }
}
