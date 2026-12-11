use std::panic::{AssertUnwindSafe, catch_unwind};

use tgskk_core::input::CskkKeyEvent;
use tgskk_frontend::broker_protocol::{fill_eligibility, is_ascii_passthrough, is_eligible};

use super::{PANIC_DIAGNOSTIC, TgskkSession, TgskkView, diagnostic};

impl TgskkSession {
    /// Chooses (`confirm` false) or commits candidate `index` of the
    /// selection identified by `generation`. Returns `None` for a stale or
    /// out-of-range request, else whether the session took it.
    pub(super) fn broker_select(
        &mut self,
        generation: u64,
        index: usize,
        confirm: bool,
    ) -> Option<bool> {
        if !self.broker.can_select(
            generation,
            self.view.selecting != 0,
            index,
            self.view.candidate_count,
        ) {
            return None;
        }
        let ok = if confirm {
            self.select(index).is_some()
        } else {
            self.choose(index).is_some()
        };
        self.broker.advance_generation();
        Some(ok)
    }

    /// Drops the surrounding text and network permission, then resets the
    /// input or, with `mode`, switches to it. Returns the new view, or `None`
    /// on failure.
    pub(super) fn reset_or_set_mode(&mut self, mode: Option<u8>) -> Option<&TgskkView> {
        self.set_context("", "", false);
        self.set_network_allowed(false);
        let ok = match mode {
            None => self.reset().is_some(),
            Some(mode) => self.set_mode(mode).is_some(),
        };
        self.broker.reset();
        if ok { self.view() } else { None }
    }

    /// Which keys the session would process, or `None` once poisoned.
    pub(super) fn eligibility(&mut self) -> Option<[u8; 32]> {
        if self.poisoned {
            return None;
        }
        let mut bits = [0; 32];
        if catch_unwind(AssertUnwindSafe(|| {
            fill_eligibility(&mut bits, |symbol, modifiers| {
                self.input
                    .may_process(&CskkKeyEvent::from_fcitx_keyevent(symbol, modifiers, false))
            });
        }))
        .is_err()
        {
            self.poisoned = true;
            self.error = diagnostic(PANIC_DIAGNOSTIC);
            return None;
        }
        Some(bits)
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_is_eligible(
    mode: u32,
    bits: *const [u8; 32],
    symbol: u32,
    modifiers: u32,
) -> u8 {
    u8::from(
        unsafe { bits.as_ref() }.is_some_and(|bits| is_eligible(mode, bits, symbol, modifiers)),
    )
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_mode_from_label(label: *const std::ffi::c_char) -> u8 {
    if label.is_null() {
        return 0;
    }
    super::mode_number(unsafe { std::ffi::CStr::from_ptr(label) }.to_bytes())
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_broker_is_ascii_passthrough(mode: u32, symbol: u32, modifiers: u32) -> u8 {
    u8::from(is_ascii_passthrough(mode, symbol, modifiers))
}
