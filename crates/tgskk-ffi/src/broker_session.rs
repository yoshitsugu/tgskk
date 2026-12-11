use std::{ffi::c_char, ptr};

use super::{
    TgskkSession, TgskkView, skkserv::tgskk_session_network_allowed, string_arg,
    tgskk_session_choose, tgskk_session_context, tgskk_session_reset, tgskk_session_select,
    tgskk_session_set_mode, tgskk_session_view,
};

#[repr(C)]
struct KeyPolicy {
    modifiers: u32,
    network: u8,
}

#[repr(C)]
struct SessionStatus {
    generation: u64,
    pending: u8,
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_key_policy(
    session: *const TgskkSession,
    permissions: u32,
    key: u32,
    modifiers: u32,
    now: u64,
) -> KeyPolicy {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return KeyPolicy {
            modifiers,
            network: 0,
        };
    };
    let policy = session.broker.key_policy(permissions, key, modifiers, now);
    KeyPolicy {
        modifiers: policy.modifiers,
        network: u8::from(policy.network),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_finish_key(
    session: *mut TgskkSession,
    previous_reading: *const c_char,
    key_succeeded: u8,
    network: u8,
    now: u64,
) -> *const TgskkView {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return ptr::null();
    };
    let previous = unsafe { string_arg(previous_reading) }.unwrap_or_default();
    let current = if key_succeeded != 0
        && network != 0
        && !session.poisoned
        && session.lookup_pending.get()
    {
        session.preedit.to_str().ok()
    } else {
        None
    };
    session.broker.finish_key(previous, current, now);
    if key_succeeded == 0 {
        ptr::null()
    } else {
        &raw const session.view
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_select(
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

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_reset_or_set_mode(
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

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_session_status(session: *const TgskkSession) -> SessionStatus {
    unsafe { session.as_ref() }.map_or(
        SessionStatus {
            generation: 0,
            pending: 0,
        },
        |session| SessionStatus {
            generation: session.broker.generation(),
            pending: u8::from(session.broker.pending()),
        },
    )
}
