//! Windows broker fingerprint and settings reload policy.

const RETRY_DELAY_MS: u64 = 30_000;

#[derive(Default)]
pub struct ReloadBackoff(Option<Failure>);

struct Failure {
    fingerprint: u64,
    retry_after: u64,
    message: std::ffi::CString,
}

impl ReloadBackoff {
    #[must_use]
    pub fn error(&self, fingerprint: u64, now: u64) -> Option<&std::ffi::CStr> {
        self.0
            .as_ref()
            .filter(|failure| failure.fingerprint == fingerprint && now < failure.retry_after)
            .map(|failure| failure.message.as_c_str())
    }

    pub fn record(&mut self, fingerprint: u64, now: u64, message: &std::ffi::CStr) {
        self.0 = Some(Failure {
            fingerprint,
            retry_after: now.wrapping_add(RETRY_DELAY_MS),
            message: message.into(),
        });
    }
}

#[must_use]
pub fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(14_695_981_039_346_656_037, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(1_099_511_628_211)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_applies_only_to_the_last_failed_fingerprint() {
        let mut backoff = ReloadBackoff::default();
        assert_eq!(backoff.error(1, 0), None);
        backoff.record(1, 50, c"first");
        assert_eq!(backoff.error(1, 30_049), Some(c"first"));
        assert_eq!(backoff.error(1, 30_050), None);
        assert_eq!(backoff.error(2, 50), None);
        backoff.record(2, 100, c"second");
        assert_eq!(backoff.error(1, 100), None);
        assert_eq!(backoff.error(2, 30_099), Some(c"second"));
    }

    #[test]
    fn fingerprint_matches_the_existing_fnv_1a() {
        assert_eq!(fingerprint(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fingerprint(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
