//! Windows broker client policy: reply acceptance, reconnect scheduling and
//! the local-fallback decisions that do not depend on the transport.

use crate::broker_protocol::Op;
use crate::broker_settings::ReloadBackoff;

const RELOAD_DEFERRED: u32 = 32;
const FIRST_RETRY_MS: u64 = 1_000;
const LAST_RETRY_MS: u64 = 30_000;
const REFRESH_INTERVAL_MS: u64 = 1_000;
const AI: u32 = 1;
const NETWORK: u32 = 2;
const ACTIVE: u32 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Reply {
    Accepted,
    Stale,
    Reloading,
    Rejected,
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
    } else if flags & RELOAD_DEFERRED != 0 {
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

/// The broker mode number for a session's mode label; unknown labels are
/// hiragana, as in the previous adapter code.
#[must_use]
pub fn mode_from_label(label: &[u8]) -> u8 {
    match std::str::from_utf8(label) {
        Ok("ア") => 1,
        Ok("ｱ") => 2,
        Ok("Ａ") => 3,
        Ok("A") => 4,
        _ => 0,
    }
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
    /// A connection attempt started; the next retry is scheduled afresh.
    pub fn started(&mut self) {
        self.retry_at = 0;
    }

    /// The broker or a new fallback configuration was adopted, or the
    /// connection failed after working: the backoff starts over.
    pub fn recovered(&mut self) {
        self.retry_delay = FIRST_RETRY_MS;
    }

    /// Whether a disconnected input should start another attempt now.
    /// Each attempt doubles the delay before the next one, up to 30 s.
    pub fn retry_due(&mut self, now: u64) -> bool {
        if self.retry_at == 0 {
            self.retry_at = now.wrapping_add(self.retry_delay);
        }
        if now < self.retry_at {
            return false;
        }
        self.retry_at = 0;
        self.retry_delay = LAST_RETRY_MS.min(self.retry_delay * 2);
        true
    }

    /// Whether an idle input should check its settings again now.
    pub fn refresh_due(&mut self, now: u64) -> bool {
        if now < self.refresh_at {
            return false;
        }
        self.refresh_at = now.wrapping_add(REFRESH_INTERVAL_MS);
        true
    }

    /// Whether settings with this fingerprint may be tried for the local
    /// fallback; a rejected fingerprint waits 30 s.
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
        assert_eq!(classify_reply(3, 9, 3, 8, 32, true), Reply::Stale);
        assert_eq!(classify_reply(3, 9, 3, 9, 32, true), Reply::Reloading);
        assert_eq!(classify_reply(3, 9, 3, 9, 1, true), Reply::Rejected);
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
    fn mode_labels_map_to_broker_modes() {
        assert_eq!(mode_from_label("あ".as_bytes()), 0);
        assert_eq!(mode_from_label("ア".as_bytes()), 1);
        assert_eq!(mode_from_label("ｱ".as_bytes()), 2);
        assert_eq!(mode_from_label("Ａ".as_bytes()), 3);
        assert_eq!(mode_from_label(b"A"), 4);
        assert_eq!(mode_from_label(b""), 0);
        assert_eq!(mode_from_label(b"a"), 0);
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
        reconnect.recovered();
        assert!(!reconnect.retry_due(now));
        assert!(reconnect.retry_due(now + 1_000));
    }

    #[test]
    fn a_started_attempt_reschedules_the_pending_retry() {
        let mut reconnect = Reconnect::default();
        assert!(!reconnect.retry_due(0));
        reconnect.started();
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
