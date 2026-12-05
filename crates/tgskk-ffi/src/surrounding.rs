//! C ABI for the surrounding text state and the display position.
//!
//! The decision about which text wins lives in `tgskk_frontend::Context`; this
//! module converts host values at the boundary and applies the resulting
//! [`Publication`] to the AI assistance in exactly one place ([`apply`]). No
//! pointer to a Rust string crosses outward, so there is no borrowed-string
//! lifetime or NUL terminator to get wrong here.

use std::panic::{AssertUnwindSafe, catch_unwind};

use tgskk_frontend::{Access, DisplayState, Publication, display_state};

use super::{TgskkSession, diagnostic, string_arg};

/// Apply a publication to the session's assistance. The only place that calls
/// `Assistance::context` for surrounding state; tests also record it in
/// `published`. The publication is remembered so a later `set_zenz` can replay
/// it (an unchanged host text is not observed again).
pub(super) fn apply(session: &mut TgskkSession, publication: &Publication<'_>) {
    let (left, right, enabled) = match publication {
        Publication::Enable { left, right } => (*left, *right, true),
        Publication::EnableOwned { left, right } => (left.as_str(), right.as_str(), true),
        Publication::Disable => ("", "", false),
    };
    if let Some(assistance) = &session.assistance {
        assistance.context(left, right, enabled);
    }
    session.publication = (left.to_owned(), right.to_owned(), enabled);
    #[cfg(test)]
    {
        session.published = Some((left.to_owned(), right.to_owned(), enabled));
    }
}

/// Store the host surrounding-text capability. The flag is not a session
/// operation: it changes nothing until the adapter's following
/// `tgskk_session_set_permission` reads it.
fn set_capability(session: &mut TgskkSession, available: bool) {
    session.capability.set(available);
}

/// Run a fallible session operation with the usual NULL/poisoned/panic rules.
unsafe fn session_op(
    session: *mut TgskkSession,
    action: impl FnOnce(&mut TgskkSession) -> Result<(), String>,
) -> u8 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return 0;
    };
    if session.poisoned {
        return 0;
    }
    match catch_unwind(AssertUnwindSafe(|| action(session))) {
        Ok(Ok(())) => 1,
        Ok(Err(message)) => {
            session.error = diagnostic(&message);
            0
        }
        Err(_) => {
            session.poisoned = true;
            0
        }
    }
}

/// Observe host surrounding text. `valid=0` reports unavailable text and
/// ignores `left`/`right`, which may be NULL.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_session_observe_surrounding(
    session: *mut TgskkSession,
    left: *const std::ffi::c_char,
    right: *const std::ffi::c_char,
    valid: u8,
) -> u8 {
    unsafe {
        session_op(session, |session| {
            if valid == 0 {
                session.context.observe_invalid();
            } else {
                let (left, right) = (string_arg(left)?, string_arg(right)?);
                session.context.observe(left, right);
            }
            Ok(())
        })
    }
}

/// Append committed text to the context. The Rust side decides whether the
/// field accepts context and truncates the result.
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_commit_surrounding(
    session: *mut TgskkSession,
    text: *const std::ffi::c_char,
) -> u8 {
    unsafe {
        session_op(session, |session| {
            let text = string_arg(text)?;
            session.context.commit(text);
            Ok(())
        })
    }
}

/// Restore the host snapshot after a commit, or forget when not permitted.
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_reset_to_snapshot(session: *mut TgskkSession) -> u8 {
    unsafe {
        session_op(session, |session| {
            if let Some(publication) = session.context.reset_to_snapshot() {
                apply(session, &publication);
            }
            Ok(())
        })
    }
}

/// Drop all surrounding state and disable AI context.
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_forget_surrounding(session: *mut TgskkSession) -> u8 {
    unsafe {
        session_op(session, |session| {
            let publication = session.context.forget();
            apply(session, &publication);
            Ok(())
        })
    }
}

/// Store the host focus/sensitivity/selection and AI setting. `network` is
/// saved as the SKK server permission; the AI permission is returned. AI is
/// also denied while `tgskk_session_set_capability` reports no surrounding
/// text; the network (SKK server) permission ignores the capability.
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_set_permission(
    session: *mut TgskkSession,
    focused: u8,
    sensitive: u8,
    selection: u8,
    ai_enabled: u8,
) -> i8 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    if session.poisoned {
        return -1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let access = Access {
            focused: focused != 0,
            sensitive: sensitive != 0,
            selection: selection != 0,
            ai_enabled: ai_enabled != 0 && session.capability.get(),
        };
        let (permission, publication) = session.context.set_access(access);
        // Copying the text ends the borrow of the context so the session's
        // assistance can be updated in place.
        let publication = publication.into_owned();
        session.network_allowed.set(permission.network);
        apply(session, &publication);
        permission.ai
    }));
    if let Ok(ai) = result {
        i8::from(ai)
    } else {
        session.poisoned = true;
        -1
    }
}

/// Record whether the host supports surrounding text (`IBus`
/// `IBUS_CAP_SURROUNDING_TEXT`); starts false, so a session that was rebuilt
/// after `tgskk_session_free` cannot enable AI until the adapter reports the
/// capability again. While false, AI is disabled by
/// `tgskk_session_set_permission` and the adapter forgets the text. Only the
/// capability is stored here, so the adapter's following `set_permission`
/// publishes the resulting state, exactly like the previous `context()` call.
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_set_capability(session: *mut TgskkSession, available: u8) -> u8 {
    unsafe {
        session_op(session, |session| {
            set_capability(session, available != 0);
            Ok(())
        })
    }
}

/// Compute the list position. No handle is involved, so any thread may call.
#[unsafe(no_mangle)]
pub(super) extern "C" fn tgskk_display_state(
    selecting: u8,
    count: usize,
    selected: usize,
    inline_count: usize,
    page_size: usize,
) -> super::candidates::TgskkDisplayState {
    super::candidates::TgskkDisplayState::from(display_state(
        selecting != 0,
        count,
        selected,
        inline_count,
        page_size,
    ))
}

impl From<DisplayState> for super::candidates::TgskkDisplayState {
    fn from(state: DisplayState) -> Self {
        Self {
            visible: u8::from(state.visible),
            offset: state.offset,
            cursor: state.cursor,
            page_start: state.page_start,
        }
    }
}

#[cfg(test)]
pub mod reference;
#[cfg(test)]
mod tests;
