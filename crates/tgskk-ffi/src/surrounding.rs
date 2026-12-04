//! C ABI for the surrounding-text and display-state policy.
//!
//! The decisions live in `tgskk-frontend`; these functions only decode the
//! borrowed strings, keep the per-session left-context mirror the C++ adapters
//! would otherwise duplicate, and hand the result back as plain values.
//!
//! The mirror is deliberately the same state the fcitx5 and `IBus` adapters
//! keep today:
//! `left`, `right`, `observed`, `observed_left`. `tgskk_session_context`
//! remains the raw entry point (the Windows broker uses it with already
//! truncated text), while the new functions truncate in Rust.

use std::ffi::{CStr, c_char};

use tgskk_frontend::{
    CANDIDATE_PAGE_SIZE, DEFAULT_INLINE_CANDIDATES, DisplayState, MAX_LEFT_CHARS, MAX_RIGHT_CHARS,
    adopt_surrounding, network_allowed, rollback_to_snapshot, truncate_left, truncate_right_line,
};

use crate::{TgskkSession, string_arg};

/// Left-context mirror shared by the adapters.
#[derive(Default)]
pub(crate) struct Surrounding {
    left: String,
    right: String,
    observed_left: String,
    observed: bool,
}

impl Surrounding {
    fn forget(&mut self) {
        self.left.clear();
        self.right.clear();
        self.observed_left.clear();
        self.observed = false;
    }

    /// `observed_left` as the frontend sees it: only while observed.
    fn observed_left(&self) -> Option<&str> {
        self.observed.then_some(self.observed_left.as_str())
    }

    fn adopt(&mut self, incoming: Option<&str>) -> bool {
        let adopted = adopt_surrounding(self.observed, self.observed_left(), &self.left, incoming);
        let (left, observed, unchanged) =
            (adopted.left.to_owned(), adopted.observed, adopted.unchanged);
        let before = (self.left.clone(), self.observed);
        if adopted.forgot {
            self.forget();
        } else {
            self.left = left;
            self.observed = observed;
            if !unchanged {
                self.observed_left = self.left.clone();
            }
        }
        before != (self.left.clone(), self.observed)
    }

    /// Roll the left context back to the last host snapshot, mirroring the
    /// old `s.left = s.snapshot` reset behaviour. Returns 1 when the left
    /// context changed.
    fn rollback(&mut self) -> bool {
        let snapshot = rollback_to_snapshot(self.observed, self.observed_left()).map(str::to_owned);
        let before = (self.left.clone(), self.observed);
        match snapshot.as_deref() {
            Some(snapshot) => {
                self.left.clear();
                self.left.push_str(snapshot);
                self.observed_left.clear();
                self.observed_left.push_str(snapshot);
                self.observed = true;
            }
            None => self.forget(),
        }
        before != (self.left.clone(), self.observed)
    }
}

/// `left` is required and truncated to the last 96 characters; `right` is
/// optional and truncated to the first line, 32 characters. Passing NULL for
/// `right` is the same as an empty string, so the Windows broker can clear a
/// session without holding a constant. A NULL `left` fails like
/// `tgskk_session_context`.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_session_update_surrounding(
    session: *mut TgskkSession,
    left: *const c_char,
    right: *const c_char,
    valid: u8,
) -> u8 {
    let Some(session) = (unsafe { session.as_mut() }).filter(|s| !s.poisoned) else {
        return 0;
    };
    if valid == 0 {
        session.surrounding.forget();
        return 1;
    }
    let decoded = unsafe { string_arg(left).and_then(|left| Ok((left, optional_arg(right)?))) };
    let (left, right) = match decoded {
        Ok(pair) => pair,
        Err(message) => {
            session.error = crate::diagnostic(&message);
            return 0;
        }
    };
    truncate_left(left, MAX_LEFT_CHARS).clone_into(&mut session.surrounding.left);
    truncate_right_line(right, MAX_RIGHT_CHARS).clone_into(&mut session.surrounding.right);
    session.surrounding.observed = true;
    session
        .surrounding
        .observed_left
        .clone_from(&session.surrounding.left);
    1
}

/// Decide whether a new snapshot replaces the session's left context.
///
/// The adapters pass their truncated caret-left text. `incoming_valid = 0`
/// discards the context. Returns 1 when the stored left context changed.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_session_adopt_surrounding(
    session: *mut TgskkSession,
    incoming_left: *const c_char,
    incoming_valid: u8,
) -> u8 {
    let Some(session) = (unsafe { session.as_mut() }).filter(|s| !s.poisoned) else {
        return 0;
    };
    let incoming = if incoming_valid == 0 {
        None
    } else {
        match unsafe { string_arg(incoming_left) } {
            Ok(text) => Some(text),
            Err(message) => {
                session.error = crate::diagnostic(&message);
                return 0;
            }
        }
    };
    u8::from(session.surrounding.adopt(incoming))
}

/// Borrowed left context after truncation; valid until the next surrounding
/// call or free on this session.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_session_surrounding_left(
    session: *const TgskkSession,
) -> *const c_char {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return std::ptr::null();
    };
    session.surrounding.left.as_ptr().cast::<c_char>()
}

/// Borrowed caret-right context; same lifetime as the left context.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_session_surrounding_right(
    session: *const TgskkSession,
) -> *const c_char {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return std::ptr::null();
    };
    session.surrounding.right.as_ptr().cast::<c_char>()
}

/// Roll the left context back to the last host snapshot, mirroring the
/// previous `s.left = s.snapshot` reset path. Returns 1 when the stored
/// left context changed.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_session_rollback_surrounding(
    session: *mut TgskkSession,
) -> u8 {
    let Some(session) = (unsafe { session.as_mut() }).filter(|s| !s.poisoned) else {
        return 0;
    };
    u8::from(session.surrounding.rollback())
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TgskkDisplayState {
    pub generation: u64,
    pub candidate_offset: usize,
    pub selected: usize,
    pub count: usize,
    pub inline_count: usize,
    pub page_size: usize,
    pub mode: u8,
}

impl From<DisplayState> for TgskkDisplayState {
    fn from(state: DisplayState) -> Self {
        Self {
            generation: state.generation,
            candidate_offset: state.candidate_offset,
            selected: state.selected,
            count: state.count,
            inline_count: state.inline_count,
            page_size: state.page_size,
            mode: state.mode,
        }
    }
}

/// Display state derived from the current input. `inline_count` and
/// `page_size` are what the host uses for this render; zero means "use the
/// frontend defaults". `generation` and `mode` are carried from the session's
/// last display update so the whole struct can be built from one call.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_session_display_state(
    session: *const TgskkSession,
    inline_count: usize,
    page_size: usize,
) -> TgskkDisplayState {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return TgskkDisplayState::default();
    };
    let inline = if inline_count == 0 {
        DEFAULT_INLINE_CANDIDATES
    } else {
        inline_count
    };
    let page = if page_size == 0 {
        CANDIDATE_PAGE_SIZE
    } else {
        page_size
    };
    let view = &session.view;
    let mut state = DisplayState::split(view.selected, view.candidate_count, inline, page);
    state.generation = session.display_generation;
    state.mode = session.display_mode;
    state.into()
}

/// Record what the host just displayed and open a new generation.
///
/// The generation guards work outside the input session too (dictionary
/// reloads, delayed model results, broker selections), so the adapter owns the
/// counter; this only mirrors the value for `tgskk_session_display_state`.
/// Returns the previous generation for adapters that compare against it.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_session_display_mode(
    session: *mut TgskkSession,
    generation: u64,
    mode: u8,
) -> u64 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return 0;
    };
    let previous = session.display_generation;
    session.display_generation = generation;
    session.display_mode = mode;
    previous
}

/// Network/AI permission for the current context.
///
/// The result is also stored as the session's network permission, like the
/// previous `updateContext` did before every key.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn tgskk_session_ai_allowed(
    session: *mut TgskkSession,
    focused: u8,
    sensitive: u8,
    selection: u8,
    ai_enabled: u8,
) -> u8 {
    let Some(session) = (unsafe { session.as_mut() }).filter(|s| !s.poisoned) else {
        return 0;
    };
    let allowed = network_allowed(
        focused != 0,
        sensitive != 0,
        selection != 0,
        ai_enabled != 0,
    );
    session.network_allowed.set(allowed);
    u8::from(allowed)
}

unsafe fn optional_arg<'a>(value: *const c_char) -> Result<&'a str, String> {
    if value.is_null() {
        return Ok("");
    }
    // SAFETY: the header requires NUL-terminated UTF-8 for non-NULL strings.
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map_err(|e| e.to_string())
}
