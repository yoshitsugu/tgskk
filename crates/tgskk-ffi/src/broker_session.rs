use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

use tgskk_core::input::CskkKeyEvent;
use tgskk_frontend::broker_protocol::{fill_eligibility, is_ascii_passthrough, is_eligible};

use super::{
    PANIC_DIAGNOSTIC, TgskkSession, TgskkView, diagnostic, skkserv::tgskk_session_network_allowed,
    tgskk_session_choose, tgskk_session_context, tgskk_session_reset, tgskk_session_select,
    tgskk_session_set_mode, tgskk_session_view,
};

pub(super) unsafe fn select(
    session: *mut TgskkSession,
    generation: u64,
    index: usize,
    confirm: u8,
    out: *mut *const TgskkView,
) -> u8 {
    let Some(state) = (unsafe { session.as_ref() }) else {
        return 0;
    };
    if out.is_null()
        || !state.broker.can_select(
            generation,
            state.view.selecting != 0,
            index,
            state.view.candidate_count,
        )
    {
        return 0;
    }
    unsafe {
        let view = if confirm == 0 {
            tgskk_session_choose(session, index)
        } else {
            tgskk_session_select(session, index)
        };
        (*session).broker.advance_generation();
        out.write(if view.is_null() {
            view
        } else {
            tgskk_session_view(session)
        });
    }
    1
}

pub(super) unsafe fn reset_or_set_mode(
    session: *mut TgskkSession,
    set_mode: u8,
    mode: u8,
) -> *const TgskkView {
    if session.is_null() {
        return ptr::null();
    }
    unsafe {
        tgskk_session_context(session, c"".as_ptr(), c"".as_ptr(), 0);
        tgskk_session_network_allowed(session, 0);
        let view = if set_mode == 0 {
            tgskk_session_reset(session)
        } else {
            tgskk_session_set_mode(session, mode)
        };
        (*session).broker.reset();
        if view.is_null() {
            view
        } else {
            tgskk_session_view(session)
        }
    }
}

pub(super) unsafe fn fill_session_eligibility(
    session: *mut TgskkSession,
    bits: *mut [u8; 32],
) -> u8 {
    let (Some(session), Some(bits)) = (unsafe { session.as_mut() }, unsafe { bits.as_mut() })
    else {
        return 0;
    };
    if session.poisoned {
        return 0;
    }
    if catch_unwind(AssertUnwindSafe(|| {
        fill_eligibility(bits, |symbol, modifiers| {
            session
                .input
                .may_process(&CskkKeyEvent::from_fcitx_keyevent(symbol, modifiers, false))
        });
    }))
    .is_err()
    {
        session.poisoned = true;
        session.error = diagnostic(PANIC_DIAGNOSTIC);
        return 0;
    }
    1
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
