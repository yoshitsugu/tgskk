//! C ABI for a single input thread. Pointer ownership and lifetimes are defined
//! in include/tgskk.h; no Rust allocation may be released by the C allocator.

use std::cell::Cell;
use std::ffi::{CStr, CString, c_char};
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;

use tgskk_zenz::{Assistance, Status, Worker};

use tgskk_core::input::{CskkDictionary, CskkKeyEvent, InputOutcome, InputSession, ModeChange};

#[cfg(any(windows, test))]
mod broker_client;
#[cfg(any(windows, test))]
mod broker_core;
#[cfg(any(windows, test))]
mod broker_dictionaries;
#[cfg(any(windows, test))]
mod broker_protocol;
#[cfg(any(windows, test))]
mod broker_services;
#[cfg(any(windows, test))]
mod broker_session;
mod candidates;
mod persistence;
mod skkserv;
mod surrounding;

const PANIC_DIAGNOSTIC: &str = "Rust panic: discard this input session";

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_may_process(
    session: *mut TgskkSession,
    keysym: u32,
    modifiers: u32,
) -> i8 {
    unsafe { session.as_mut() }
        .and_then(|session| session.may_process(keysym, modifiers))
        .map_or(-1, i8::from)
}

struct TgskkZenz {
    worker: Worker,
}

impl TgskkZenz {
    fn start(executable: &str, model: &str) -> Result<Self, String> {
        let worker = Worker::start(executable.into(), model.into()).map_err(|e| e.to_string())?;
        Ok(Self { worker })
    }

    fn take_error(&self) -> Option<CString> {
        catch_unwind(AssertUnwindSafe(|| self.worker.take_error()))
            .ok()
            .flatten()
            .map(|message| diagnostic(&message))
    }
}

struct TgskkRuntime {
    dictionaries: Vec<Arc<CskkDictionary>>,
    base: Arc<CskkDictionary>,
}

impl TgskkRuntime {
    fn prepend_readonly(&mut self, path: &str, encoding: &str) -> Result<(), String> {
        let dictionary =
            CskkDictionary::new_static_dict(path, encoding, true).map_err(|e| e.to_string())?;
        #[allow(
            clippy::arc_with_non_send_sync,
            reason = "Dictionaries stay on their creating thread"
        )]
        self.dictionaries.insert(0, Arc::new(dictionary));
        Ok(())
    }
}

/// Owns a value the way the `tgskk_*_free` functions release one: a panic
/// while dropping it is caught instead of unwinding into the C caller.
#[cfg(any(windows, test))]
struct Contained<T>(std::mem::ManuallyDrop<T>);

#[cfg(any(windows, test))]
impl<T> Contained<T> {
    fn new(value: T) -> Self {
        Self(std::mem::ManuallyDrop::new(value))
    }
}

#[cfg(any(windows, test))]
impl<T> Drop for Contained<T> {
    fn drop(&mut self) {
        let value = &mut self.0;
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            std::mem::ManuallyDrop::drop(value);
        }));
    }
}

#[cfg(any(windows, test))]
impl<T> std::ops::Deref for Contained<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

#[cfg(any(windows, test))]
impl<T> std::ops::DerefMut for Contained<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

#[repr(C)]
struct TgskkView {
    consumed: u8,
    mode_changed: u8,
    selecting: u8,
    zenz_applied: u8,
    selected: usize,
    candidate_count: usize,
    committed: *const c_char,
    preedit: *const c_char,
    mode_label: *const c_char,
}

struct TgskkSession {
    input: InputSession,
    #[cfg(any(windows, test))]
    broker: tgskk_frontend::broker_session::BrokerSession,
    context: tgskk_frontend::Context,
    network_allowed: Rc<Cell<bool>>,
    lookup_pending: Rc<Cell<bool>>,
    defer_missing: Rc<Cell<bool>>,
    /// Whether the host reported surrounding-text support. Starts false: an
    /// adapter that never reports the capability keeps AI off instead of
    /// enabling it from host text it cannot verify, and a session rebuilt after
    /// `render(nullptr)` releases the old one starts safe again.
    capability: Rc<Cell<bool>>,
    assistance: Option<Assistance>,
    view: TgskkView,
    committed: CString,
    preedit: CString,
    label: CString,
    candidates: Vec<(CString, Option<CString>)>,
    error: CString,
    poisoned: bool,
    /// Last text, right text and enabled flag handed to the assistance. Kept
    /// on every build so a new assistance (`set_zenz`) can be brought up to the
    /// surrounding state instead of waiting for the next host change.
    publication: (String, String, bool),
    #[cfg(test)]
    published: Option<(String, String, bool)>,
}

impl TgskkSession {
    fn open(runtime: &TgskkRuntime) -> Result<Self, String> {
        let input = InputSession::with_dictionaries(runtime.dictionaries.clone())
            .map_err(|e| e.to_string())?;
        Self::new(input)
    }

    fn new(input: InputSession) -> Result<Self, String> {
        let mut session = Self {
            input,
            #[cfg(any(windows, test))]
            broker: tgskk_frontend::broker_session::BrokerSession::default(),
            context: tgskk_frontend::Context::default(),
            network_allowed: Rc::new(Cell::new(false)),
            lookup_pending: Rc::new(Cell::new(false)),
            defer_missing: Rc::new(Cell::new(false)),
            capability: Rc::new(Cell::new(false)),
            assistance: None,
            view: TgskkView {
                consumed: 0,
                mode_changed: 0,
                selecting: 0,
                zenz_applied: 0,
                selected: 0,
                candidate_count: 0,
                committed: ptr::null(),
                preedit: ptr::null(),
                mode_label: ptr::null(),
            },
            committed: CString::default(),
            preedit: CString::default(),
            label: CString::default(),
            candidates: Vec::new(),
            error: CString::default(),
            poisoned: false,
            publication: (String::new(), String::new(), false),
            #[cfg(test)]
            published: None,
        };
        session.update(empty_outcome(None))?;
        Ok(session)
    }

    fn update(&mut self, outcome: InputOutcome) -> Result<(), String> {
        self.committed = CString::new(outcome.committed).map_err(|e| e.to_string())?;
        self.preedit = CString::new(outcome.preedit).map_err(|e| e.to_string())?;
        self.label = CString::new(self.input.mode_label()).map_err(|e| e.to_string())?;
        let cursor = self.input.candidate_cursor();
        self.candidates.clear();
        if cursor.is_some() {
            for candidate in self.input.candidates() {
                self.candidates.push((
                    CString::new(candidate.text).map_err(|e| e.to_string())?,
                    candidate
                        .annotation
                        .map(CString::new)
                        .transpose()
                        .map_err(|e| e.to_string())?,
                ));
            }
        }
        self.error = diagnostic(
            &outcome
                .conversion_error
                .map(|e| format!("{e:?}"))
                .unwrap_or_default(),
        );
        self.view = TgskkView {
            consumed: u8::from(outcome.consumed),
            mode_changed: u8::from(outcome.mode_change.is_some()),
            selecting: u8::from(cursor.is_some()),
            zenz_applied: u8::from(
                cursor.is_some() && self.assistance.as_ref().is_some_and(Assistance::applied),
            ),
            selected: cursor.unwrap_or(0),
            candidate_count: self.candidates.len(),
            committed: self.committed.as_ptr(),
            preedit: self.preedit.as_ptr(),
            mode_label: self.label.as_ptr(),
        };
        Ok(())
    }
}

impl TgskkSession {
    /// Runs `action` and updates the view. A failure or panic poisons the
    /// session and leaves its message in `error`.
    fn act(&mut self, action: impl FnOnce(&mut Self) -> InputOutcome) -> Option<&TgskkView> {
        if self.poisoned {
            return None;
        }
        let result = catch_unwind(AssertUnwindSafe(|| {
            self.lookup_pending.set(false);
            let outcome = action(self);
            if !outcome.consumed {
                self.network_allowed.set(false);
            }
            self.update(outcome)?;
            if let Some(assistance) = &self.assistance {
                assistance.prefetch(&self.input);
            }
            Ok(())
        }))
        .unwrap_or_else(|_| Err(PANIC_DIAGNOSTIC.to_owned()));
        match result {
            Ok(()) => Some(&self.view),
            Err(message) => {
                self.poisoned = true;
                self.error = diagnostic(&message);
                None
            }
        }
    }

    fn key(&mut self, keysym: u32, modifiers: u32, release: bool) -> Option<&TgskkView> {
        self.act(|session| {
            session
                .input
                .process_key(&CskkKeyEvent::from_fcitx_keyevent(
                    keysym, modifiers, release,
                ))
        })
    }

    /// Commits candidate `index`.
    fn select(&mut self, index: usize) -> Option<&TgskkView> {
        self.act(|session| session.input.confirm_candidate(index))
    }

    /// Moves the selection to candidate `index` without committing.
    fn choose(&mut self, index: usize) -> Option<&TgskkView> {
        self.act(|session| session.input.select_candidate(index))
    }

    fn reset(&mut self) -> Option<&TgskkView> {
        self.act(|session| {
            session.network_allowed.set(false);
            if let Some(assistance) = &session.assistance {
                assistance.reset();
            }
            empty_outcome(session.input.reset())
        })
    }

    /// Sets the mode numbered as in `MODES`; an unknown number fails without
    /// poisoning the session.
    fn set_mode(&mut self, mode: u8) -> Option<&TgskkView> {
        let &mode = MODES.get(usize::from(mode))?;
        self.act(|session| session.input.set_input_mode(mode))
    }

    /// Whether the session would process the key, or `None` once poisoned.
    fn may_process(&mut self, keysym: u32, modifiers: u32) -> Option<bool> {
        if self.poisoned {
            return None;
        }
        let result = catch_unwind(AssertUnwindSafe(|| {
            self.input
                .may_process(&CskkKeyEvent::from_fcitx_keyevent(keysym, modifiers, false))
        }));
        if result.is_err() {
            self.poisoned = true;
            self.error = diagnostic(PANIC_DIAGNOSTIC);
        }
        result.ok()
    }

    /// Hands the surrounding text to the AI assistance. Returns false once the
    /// session is poisoned.
    fn set_context(&mut self, left: &str, right: &str, enabled: bool) -> bool {
        if self.poisoned {
            return false;
        }
        let result = catch_unwind(AssertUnwindSafe(|| {
            if let Some(assistance) = &self.assistance {
                assistance.context(left, right, enabled);
            }
        }));
        if result.is_err() {
            self.poisoned = true;
        }
        result.is_ok()
    }

    fn set_zenz(&mut self, zenz: Option<&TgskkZenz>) -> bool {
        if self.poisoned {
            return false;
        }
        let result = catch_unwind(AssertUnwindSafe(|| {
            if let Some(assistance) = self.assistance.take() {
                assistance.reset();
            }
            self.input.set_conversion_provider(None);
            if let Some(zenz) = zenz {
                self.assistance = Some(Assistance::attach(&mut self.input, zenz.worker.clone()));
                // Attach before the host text changes again: an unchanged
                // surrounding text is not resent, so replay the last publication.
                let (left, right, enabled) = &self.publication;
                if let Some(assistance) = &self.assistance {
                    assistance.context(left, right, *enabled);
                }
            }
        }));
        if result.is_err() {
            self.poisoned = true;
        }
        result.is_ok()
    }

    fn set_defer_missing(&mut self, enabled: bool) -> bool {
        if self.poisoned {
            return false;
        }
        self.defer_missing.set(enabled);
        true
    }
}

fn empty_outcome(mode_change: Option<ModeChange>) -> InputOutcome {
    InputOutcome {
        consumed: false,
        committed: String::new(),
        preedit: String::new(),
        mode_change,
        conversion_error: None,
    }
}

fn diagnostic(message: &str) -> CString {
    CString::new(message.replace('\0', "\\0")).expect("NULs were escaped")
}

unsafe fn string_arg<'a>(value: *const c_char) -> Result<&'a str, String> {
    if value.is_null() {
        return Err("Required string is NULL".to_owned());
    }
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map_err(|e| e.to_string())
}

/// Runs `action`, turning a panic into an error.
fn catch<T>(action: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(action)).unwrap_or_else(|_| Err("Rust panic in tgskk".to_owned()))
}

unsafe fn report<T>(
    error: *mut *mut c_char,
    action: impl FnOnce() -> Result<T, String>,
) -> Option<T> {
    if !error.is_null() {
        unsafe { *error = ptr::null_mut() };
    }
    match catch(action) {
        Ok(value) => Some(value),
        Err(message) => {
            if !error.is_null() {
                unsafe { *error = diagnostic(&message).into_raw() };
            }
            None
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_zenz_new(
    executable: *const c_char,
    model: *const c_char,
    error: *mut *mut c_char,
) -> *mut TgskkZenz {
    unsafe {
        report(error, || {
            TgskkZenz::start(string_arg(executable)?, string_arg(model)?)
                .map(|zenz| Box::into_raw(Box::new(zenz)))
        })
        .unwrap_or(ptr::null_mut())
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_zenz_free(zenz: *mut TgskkZenz) {
    if !zenz.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe { drop(Box::from_raw(zenz)) }));
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_zenz_status(zenz: *const TgskkZenz) -> u8 {
    unsafe { zenz.as_ref() }.map_or(Status::Unavailable, |z| z.worker.status()) as u8
}
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_zenz_take_error(zenz: *const TgskkZenz) -> *mut c_char {
    unsafe { zenz.as_ref() }
        .and_then(TgskkZenz::take_error)
        .map_or(ptr::null_mut(), CString::into_raw)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_set_zenz(
    session: *mut TgskkSession,
    zenz: *const TgskkZenz,
) -> u8 {
    unsafe { session.as_mut() }.map_or(0, |session| {
        u8::from(session.set_zenz(unsafe { zenz.as_ref() }))
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_context(
    session: *mut TgskkSession,
    left: *const c_char,
    right: *const c_char,
    enabled: u8,
) -> u8 {
    // A poisoned session keeps its error even when the texts are invalid.
    let Some(session) = (unsafe { session.as_mut() }).filter(|session| !session.poisoned) else {
        return 0;
    };
    let texts = if enabled == 0 {
        Ok(("", ""))
    } else {
        unsafe { string_arg(left).and_then(|left| Ok((left, string_arg(right)?))) }
    };
    match texts {
        Ok((left, right)) => u8::from(session.set_context(left, right, enabled != 0)),
        Err(message) => {
            session.error = diagnostic(&message);
            0
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_runtime_new(
    dictionary: *const c_char,
    encoding: *const c_char,
    user_dictionary: *const c_char,
    error: *mut *mut c_char,
) -> *mut TgskkRuntime {
    unsafe {
        report(error, || {
            open_runtime(dictionary, encoding, user_dictionary)
                .map(|runtime| Box::into_raw(Box::new(runtime)))
        })
        .unwrap_or(ptr::null_mut())
    }
}

/// Opens the dictionaries named by C strings, in the order and with the errors
/// of `tgskk_runtime_new`.
unsafe fn open_runtime(
    dictionary: *const c_char,
    encoding: *const c_char,
    user_dictionary: *const c_char,
) -> Result<TgskkRuntime, String> {
    let path = unsafe { string_arg(dictionary)? };
    let encoding = dictionary_encoding(unsafe { string_arg(encoding)? })?;
    let dictionary =
        CskkDictionary::new_static_dict(path, encoding, true).map_err(|e| e.to_string())?;
    let mut dictionaries = Vec::new();
    if !user_dictionary.is_null() {
        let user_path = unsafe { string_arg(user_dictionary)? };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(user_path)
        {
            Ok(mut file) => file
                .write_all(b";; okuri-ari entries.\n;; okuri-nasi entries.\n")
                .map_err(|e| e.to_string())?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
        let user =
            CskkDictionary::new_user_dict(user_path, "utf-8", true).map_err(|e| e.to_string())?;
        #[allow(
            clippy::arc_with_non_send_sync,
            reason = "CSKK dictionaries stay on the input thread"
        )]
        dictionaries.push(Arc::new(user));
    }
    #[allow(
        clippy::arc_with_non_send_sync,
        reason = "CSKK dictionaries stay on the input thread"
    )]
    let base = Arc::new(dictionary);
    dictionaries.push(base.clone());
    Ok(TgskkRuntime { dictionaries, base })
}

fn dictionary_encoding(encoding: &str) -> Result<&str, String> {
    if encoding.eq_ignore_ascii_case("utf-8") || encoding.eq_ignore_ascii_case("euc-jp") {
        Ok(encoding)
    } else {
        Err("Dictionary encoding must be utf-8 or euc-jp".to_owned())
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_runtime_with_dictionary(
    runtime: *const TgskkRuntime,
    dictionary: *const c_char,
    encoding: *const c_char,
    error: *mut *mut c_char,
) -> *mut TgskkRuntime {
    unsafe {
        report(error, || {
            let runtime = runtime.as_ref().ok_or("Runtime is NULL")?;
            runtime_with_dictionary(runtime, dictionary, encoding)
                .map(|runtime| Box::into_raw(Box::new(runtime)))
        })
        .unwrap_or(ptr::null_mut())
    }
}

/// `runtime` with its base dictionary replaced by the one named by C strings,
/// in the order and with the errors of `tgskk_runtime_with_dictionary`.
unsafe fn runtime_with_dictionary(
    runtime: &TgskkRuntime,
    dictionary: *const c_char,
    encoding: *const c_char,
) -> Result<TgskkRuntime, String> {
    let encoding = dictionary_encoding(unsafe { string_arg(encoding)? })?;
    let base = CskkDictionary::new_static_dict(unsafe { string_arg(dictionary)? }, encoding, true)
        .map_err(|e| e.to_string())?;
    let mut dictionaries: Vec<_> = runtime
        .dictionaries
        .iter()
        .filter(|dictionary| !Arc::ptr_eq(dictionary, &runtime.base))
        .cloned()
        .collect();
    #[allow(
        clippy::arc_with_non_send_sync,
        reason = "Dictionaries stay on the owner thread"
    )]
    let base = Arc::new(base);
    dictionaries.push(base.clone());
    Ok(TgskkRuntime { dictionaries, base })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_runtime_free(runtime: *mut TgskkRuntime) {
    if !runtime.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe { drop(Box::from_raw(runtime)) }));
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_string_free(string: *mut c_char) {
    if !string.is_null() {
        unsafe { drop(CString::from_raw(string)) };
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_runtime_save(runtime: *mut TgskkRuntime, error: *mut *mut c_char) -> u8 {
    unsafe {
        u8::from(
            report(error, || {
                let runtime = runtime.as_ref().ok_or("Runtime is NULL")?;
                for dictionary in &runtime.dictionaries {
                    dictionary.save().map_err(|e| e.to_string())?;
                }
                Ok(())
            })
            .is_some(),
        )
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_new(
    runtime: *const TgskkRuntime,
    error: *mut *mut c_char,
) -> *mut TgskkSession {
    unsafe {
        report(error, || {
            let runtime = runtime.as_ref().ok_or("Runtime is NULL")?;
            TgskkSession::open(runtime).map(|session| Box::into_raw(Box::new(session)))
        })
        .unwrap_or(ptr::null_mut())
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_free(session: *mut TgskkSession) {
    if !session.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe { drop(Box::from_raw(session)) }));
    }
}

/// The view pointer the C ABI returns for a session call: the session's view
/// when `call` succeeds, else null.
unsafe fn view_ptr(
    session: *mut TgskkSession,
    call: impl FnOnce(&mut TgskkSession) -> Option<&TgskkView>,
) -> *const TgskkView {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return ptr::null();
    };
    if call(session).is_none() {
        return ptr::null();
    }
    &raw const session.view
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_key(
    session: *mut TgskkSession,
    keysym: u32,
    modifiers: u32,
    release: u8,
) -> *const TgskkView {
    unsafe {
        view_ptr(session, |session| {
            session.key(keysym, modifiers, release != 0)
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_select(
    session: *mut TgskkSession,
    index: usize,
) -> *const TgskkView {
    unsafe { view_ptr(session, |session| session.select(index)) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_choose(
    session: *mut TgskkSession,
    index: usize,
) -> *const TgskkView {
    unsafe { view_ptr(session, |session| session.choose(index)) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_reset(session: *mut TgskkSession) -> *const TgskkView {
    unsafe { view_ptr(session, TgskkSession::reset) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_view(session: *const TgskkSession) -> *const TgskkView {
    unsafe { session.as_ref() }
        .filter(|s| !s.poisoned)
        .map_or(ptr::null(), |s| &raw const s.view)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_error(session: *const TgskkSession) -> *const c_char {
    unsafe { session.as_ref() }.map_or(c"Session is NULL".as_ptr(), |s| s.error.as_ptr())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_candidate_text(
    session: *const TgskkSession,
    index: usize,
) -> *const c_char {
    unsafe { session.as_ref() }
        .filter(|s| !s.poisoned)
        .and_then(|s| s.candidates.get(index))
        .map_or(ptr::null(), |c| c.0.as_ptr())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_candidate_annotation(
    session: *const TgskkSession,
    index: usize,
) -> *const c_char {
    unsafe { session.as_ref() }
        .filter(|s| !s.poisoned)
        .and_then(|s| s.candidates.get(index))
        .and_then(|c| c.1.as_ref())
        .map_or(ptr::null(), |s| s.as_ptr())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_set_mode(
    session: *mut TgskkSession,
    mode: u8,
) -> *const TgskkView {
    unsafe { view_ptr(session, |session| session.set_mode(mode)) }
}

/// Mode numbers of `tgskk_session_set_mode`, `tgskk_broker_mode_from_label`
/// and broker snapshots; tgskk-frontend's broker protocol uses the same.
const MODES: [tgskk_core::input::InputMode; tgskk_frontend::broker_protocol::MODE_COUNT as usize] = {
    use tgskk_core::input::InputMode;
    [
        InputMode::Hiragana,
        InputMode::Katakana,
        InputMode::HankakuKatakana,
        InputMode::Zenkaku,
        InputMode::Ascii,
    ]
};

/// The number of `mode` in `MODES`. The match fails to compile when a mode is
/// added; `mode_numbers_match_the_broker_protocol` keeps it in step with `MODES`.
#[cfg(any(windows, test))]
fn mode_number_of(mode: tgskk_core::input::InputMode) -> u8 {
    use tgskk_core::input::InputMode;
    match mode {
        InputMode::Hiragana => 0,
        InputMode::Katakana => 1,
        InputMode::HankakuKatakana => 2,
        InputMode::Zenkaku => 3,
        InputMode::Ascii => 4,
    }
}

/// The mode number for a view's mode label; unknown labels are hiragana.
#[cfg(any(windows, test))]
fn mode_number(label: &[u8]) -> u8 {
    MODES
        .iter()
        .position(|&mode| tgskk_core::input::mode_label(mode).as_bytes() == label)
        .and_then(|index| u8::try_from(index).ok())
        .unwrap_or(0)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_defer_missing(session: *mut TgskkSession, enabled: u8) -> u8 {
    unsafe { session.as_mut() }.map_or(0, |session| {
        u8::from(session.set_defer_missing(enabled != 0))
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_session_lookup_pending(session: *const TgskkSession) -> u8 {
    unsafe { session.as_ref() }.map_or(0, |session| {
        u8::from(!session.poisoned && session.lookup_pending.get())
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_runtime_prepend_readonly(
    runtime: *mut TgskkRuntime,
    path: *const c_char,
    encoding: *const c_char,
    error: *mut *mut c_char,
) -> u8 {
    unsafe {
        u8::from(
            report(error, || {
                let runtime = runtime.as_mut().ok_or("Runtime is NULL")?;
                runtime.prepend_readonly(string_arg(path)?, string_arg(encoding)?)
            })
            .is_some(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        directory: tempfile::TempDir,
        user: CString,
        runtime: *mut TgskkRuntime,
        session: *mut TgskkSession,
    }

    impl Fixture {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let user = CString::new(directory.path().join("user.utf8").to_str().unwrap()).unwrap();
            let mut error = ptr::null_mut();
            let runtime = unsafe {
                tgskk_runtime_new(
                    dictionary().as_ptr(),
                    c"utf-8".as_ptr(),
                    user.as_ptr(),
                    &raw mut error,
                )
            };
            assert!(!runtime.is_null(), "{}", unsafe { message(error) });
            let session = unsafe { tgskk_session_new(runtime, &raw mut error) };
            assert!(!session.is_null());
            assert!(error.is_null());
            Self {
                directory,
                user,
                runtime,
                session,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe {
                tgskk_session_free(self.session);
                tgskk_runtime_free(self.runtime);
            }
        }
    }

    fn dictionary() -> CString {
        CString::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/SKK-JISYO.demo.utf8"
        ))
        .unwrap()
    }

    unsafe fn message(pointer: *const c_char) -> String {
        if pointer.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(pointer) }
            .to_str()
            .unwrap()
            .to_owned()
    }

    unsafe fn keys(session: *mut TgskkSession, sequence: &str) -> *const TgskkView {
        let mut result = unsafe { tgskk_session_view(session) };
        for token in sequence.split_whitespace() {
            let (symbol, modifiers) = match token {
                "space" => (32, 0),
                "Return" => (0xff0d, 0),
                "Tab" => (0xff09, 0),
                "slash" => (47, 0),
                _ if token.starts_with("C-") => (u32::from(token.as_bytes()[2]), 4),
                _ => (
                    u32::from(token.as_bytes()[0]),
                    u32::from(token.as_bytes()[0].is_ascii_uppercase()),
                ),
            };
            result = unsafe { tgskk_session_key(session, symbol, modifiers, 0) };
            // Checked before the debug block below dereferences the view.
            assert!(!result.is_null(), "{}", unsafe {
                message(tgskk_session_error(session))
            });
            if std::env::var("TGSKK_DEBUG_KEYS").is_ok() {
                eprintln!(
                    "DBG {:?} consumed={} preedit={:?}",
                    token,
                    unsafe { (*result).consumed },
                    unsafe { message((*result).preedit) }
                );
            }
        }
        result
    }

    #[test]
    fn mode_numbers_match_the_broker_protocol() {
        use tgskk_frontend::broker_protocol::ASCII_MODE;
        for (number, &mode) in MODES.iter().enumerate() {
            assert_eq!(usize::from(mode_number_of(mode)), number);
        }
        assert_eq!(
            MODES[ASCII_MODE as usize],
            tgskk_core::input::InputMode::Ascii
        );
    }

    #[test]
    fn mode_numbers_follow_the_labels() {
        for (number, label) in ["あ", "ア", "ｱ", "Ａ", "A"].into_iter().enumerate() {
            assert_eq!(usize::from(mode_number(label.as_bytes())), number);
        }
        assert_eq!(mode_number(b""), 0);
        assert_eq!(mode_number(b"a"), 0);
    }

    #[test]
    fn explicit_mode_transfer_discards_preedit_and_rejects_unknown_modes() {
        let fixture = Fixture::new();
        unsafe {
            keys(fixture.session, "K a n j i space");
            for (mode, label, committed) in [
                (0, "あ", "あ"),
                (1, "ア", "ア"),
                (2, "ｱ", "ｱ"),
                (3, "Ａ", "ａ"),
                (4, "A", "a"),
            ] {
                let view = tgskk_session_set_mode(fixture.session, mode)
                    .as_ref()
                    .expect("valid modes return a view");
                assert_eq!(message(view.mode_label), label);
                assert_eq!(message(view.preedit), "");
                assert_eq!(view.candidate_count, 0);
                assert_eq!(message((*keys(fixture.session, "a")).committed), committed);
            }
            keys(fixture.session, "a");
            assert!(tgskk_session_set_mode(fixture.session, 255).is_null());
            assert_eq!(
                message((*tgskk_session_view(fixture.session)).mode_label),
                "A"
            );
        }
    }

    #[test]
    fn raw_keys_candidates_selection_and_release_cross_the_abi() {
        let fixture = Fixture::new();
        unsafe {
            let view = keys(fixture.session, "K a n j i space");
            assert_eq!(message((*view).preedit), "▼漢字");
            assert_eq!((*view).candidate_count, 3);
            assert_eq!(
                message(tgskk_candidate_annotation(fixture.session, 0)),
                "文字"
            );
            let view = tgskk_session_key(fixture.session, u32::from(b'a'), 0, 1);
            assert_eq!((*view).consumed, 0);
            assert_eq!(message((*view).preedit), "▼漢字");
            let view = tgskk_session_choose(fixture.session, 1);
            assert_eq!((*view).selected, 1);
            assert_eq!(message((*view).preedit), "▼感じ");
            let view = tgskk_session_select(fixture.session, 2);
            assert_eq!(message((*view).committed), "幹事");
            assert_eq!((*view).candidate_count, 0);
            assert!(tgskk_candidate_text(fixture.session, usize::MAX).is_null());
        }
    }

    #[test]
    fn reset_discards_partial_and_nested_states_but_retains_input_mode() {
        for sequence in [
            "K a n j",
            "K a K",
            "K a n j i space",
            "T o u k y o u space a",
            "T o u k y o u space N a n i space",
            "slash a b",
            "K a n Tab",
            "q K a n j",
            "q T o u k y o u space a",
        ] {
            let fixture = Fixture::new();
            unsafe {
                keys(fixture.session, sequence);
                let view = tgskk_session_reset(fixture.session);
                assert!(!view.is_null(), "{sequence}");
                assert!(message((*view).preedit).is_empty(), "{sequence}");
                assert!(message((*view).committed).is_empty(), "{sequence}");
                assert_eq!((*view).candidate_count, 0, "{sequence}");
                let expected = if sequence.starts_with('q') {
                    "カ"
                } else {
                    "か"
                };
                let view = keys(fixture.session, "k a");
                assert_eq!(message((*view).committed), expected, "{sequence}");
            }
        }
    }

    #[test]
    fn sessions_share_learning_without_sharing_composition_and_outlive_runtime() {
        let fixture = Fixture::new();
        unsafe {
            let other = tgskk_session_new(fixture.runtime, ptr::null_mut());
            keys(fixture.session, "K a n j i space");
            assert_eq!(message((*tgskk_session_view(other)).preedit), "");
            tgskk_session_select(fixture.session, 1);
            let view = keys(other, "K a n j i space");
            assert_eq!(message((*view).preedit), "▼感じ");
            tgskk_session_reset(other);
            assert!(!tgskk_session_view(other).is_null());
            tgskk_session_free(other);
            let transient_runtime = tgskk_runtime_new(
                dictionary().as_ptr(),
                c"utf-8".as_ptr(),
                ptr::null(),
                ptr::null_mut(),
            );
            let retained = tgskk_session_new(transient_runtime, ptr::null_mut());
            tgskk_runtime_free(transient_runtime);
            assert_eq!(message((*keys(retained, "k a")).committed), "か");
            tgskk_session_free(retained);
        }
    }

    #[test]
    fn replacing_base_dictionary_shares_live_learning_and_preserves_old_sessions() {
        let fixture = Fixture::new();
        let path = fixture.directory.path().join("replacement.utf8");
        std::fs::write(
            &path,
            ";; okuri-ari entries.\n;; okuri-nasi entries.\nかんじ /新候補/\n",
        )
        .unwrap();
        let path = CString::new(path.to_str().unwrap()).unwrap();
        unsafe {
            let replacement = tgskk_runtime_with_dictionary(
                fixture.runtime,
                path.as_ptr(),
                c"utf-8".as_ptr(),
                ptr::null_mut(),
            );
            assert!(!replacement.is_null());
            let other = tgskk_session_new(replacement, ptr::null_mut());
            tgskk_runtime_free(replacement);
            keys(fixture.session, "K a n j i space");
            tgskk_session_select(fixture.session, 1);
            assert_eq!(message((*keys(other, "K a n j i space")).preedit), "▼感じ");
            assert_eq!(message(tgskk_candidate_text(other, 1)), "新候補");
            tgskk_session_select(other, 1);
            assert_eq!(
                message((*keys(fixture.session, "K a n j i space")).preedit),
                "▼新候補"
            );
            assert_eq!(tgskk_runtime_save(fixture.runtime, ptr::null_mut()), 1);
            assert!(
                std::fs::read_to_string(fixture.user.to_str().unwrap())
                    .unwrap()
                    .contains("新候補")
            );
            let mut error = ptr::null_mut();
            assert!(
                tgskk_runtime_with_dictionary(
                    fixture.runtime,
                    path.as_ptr(),
                    c"invalid".as_ptr(),
                    &raw mut error
                )
                .is_null()
            );
            tgskk_string_free(error);
            tgskk_session_reset(fixture.session);
            assert_eq!(message((*keys(fixture.session, "k a")).committed), "か");
            tgskk_session_free(other);
        }
    }

    #[test]
    fn learning_survives_save_reload_and_a_missing_live_file() {
        let fixture = Fixture::new();
        unsafe {
            keys(fixture.session, "K a n j i space");
            tgskk_session_select(fixture.session, 1);
            let mut error = ptr::null_mut();
            assert_eq!(tgskk_runtime_save(fixture.runtime, &raw mut error), 1);
            assert!(error.is_null());
            let reopened = tgskk_runtime_new(
                dictionary().as_ptr(),
                c"utf-8".as_ptr(),
                fixture.user.as_ptr(),
                &raw mut error,
            );
            let session = tgskk_session_new(reopened, &raw mut error);
            assert_eq!(
                message((*keys(session, "K a n j i space")).preedit),
                "▼感じ"
            );
            tgskk_session_free(session);
            tgskk_runtime_free(reopened);
            keys(fixture.session, "K a n j i space");
            let selected = message(tgskk_candidate_text(fixture.session, 1));
            tgskk_session_select(fixture.session, 1);
            let backup = format!("{}.BAK", fixture.user.to_str().unwrap());
            let previous_backup = std::fs::read(&backup).unwrap();
            std::fs::remove_file(fixture.user.to_str().unwrap()).unwrap();
            assert_eq!(tgskk_runtime_save(fixture.runtime, &raw mut error), 1);
            assert!(error.is_null());
            assert_eq!(std::fs::read(backup).unwrap(), previous_backup);
            let runtime = tgskk_runtime_new(
                dictionary().as_ptr(),
                c"utf-8".as_ptr(),
                fixture.user.as_ptr(),
                &raw mut error,
            );
            let session = tgskk_session_new(runtime, &raw mut error);
            assert_eq!(
                message((*keys(session, "K a n j i space")).preedit),
                format!("▼{selected}")
            );
            tgskk_session_free(session);
            tgskk_runtime_free(runtime);
        }
    }

    #[test]
    fn save_failure_keeps_the_live_file_and_pending_learning_for_retry() {
        let fixture = Fixture::new();
        unsafe {
            keys(fixture.session, "K a n j i space");
            tgskk_session_select(fixture.session, 1);
            let mut error = ptr::null_mut();
            assert_eq!(tgskk_runtime_save(fixture.runtime, &raw mut error), 1);
            let previous = std::fs::read(fixture.user.to_str().unwrap()).unwrap();
            keys(fixture.session, "K a n j i space");
            tgskk_session_select(fixture.session, 1);
            let backup = format!("{}.BAK", fixture.user.to_str().unwrap());
            std::fs::remove_file(&backup).unwrap();
            std::fs::create_dir(&backup).unwrap();
            assert_eq!(tgskk_runtime_save(fixture.runtime, &raw mut error), 0);
            assert_ne!(message(error), "");
            tgskk_string_free(error);
            assert_eq!(
                std::fs::read(fixture.user.to_str().unwrap()).unwrap(),
                previous
            );
            std::fs::remove_dir(&backup).unwrap();
            assert_eq!(tgskk_runtime_save(fixture.runtime, &raw mut error), 1);
            assert!(error.is_null());
            let runtime = tgskk_runtime_new(
                dictionary().as_ptr(),
                c"utf-8".as_ptr(),
                fixture.user.as_ptr(),
                &raw mut error,
            );
            let session = tgskk_session_new(runtime, &raw mut error);
            assert_eq!(
                message((*keys(session, "K a n j i space")).preedit),
                "▼漢字"
            );
            tgskk_session_free(session);
            tgskk_runtime_free(runtime);
        }
    }

    #[test]
    fn invalid_handles_arguments_and_indices_fail_without_unwinding() {
        unsafe {
            let mut error = ptr::null_mut();
            assert!(
                tgskk_runtime_new(ptr::null(), c"utf-8".as_ptr(), ptr::null(), &raw mut error)
                    .is_null()
            );
            assert_ne!(message(error), "");
            tgskk_string_free(error);
            let invalid = [0xff, 0];
            assert!(
                tgskk_runtime_new(
                    invalid.as_ptr().cast(),
                    c"utf-8".as_ptr(),
                    ptr::null(),
                    &raw mut error
                )
                .is_null()
            );
            tgskk_string_free(error);
            assert!(tgskk_session_new(ptr::null(), &raw mut error).is_null());
            tgskk_string_free(error);
            assert!(tgskk_session_reset(ptr::null_mut()).is_null());
            tgskk_session_free(ptr::null_mut());
            tgskk_runtime_free(ptr::null_mut());
            tgskk_string_free(ptr::null_mut());
        }
        let fixture = Fixture::new();
        unsafe {
            keys(fixture.session, "K a n j i space");
            let view = tgskk_session_choose(fixture.session, usize::MAX);
            assert_eq!((*view).consumed, 0);
            assert_eq!(message((*view).preedit), "▼漢字");
            let view = tgskk_session_select(fixture.session, usize::MAX);
            assert_eq!((*view).consumed, 0);
            assert_eq!(message((*view).preedit), "▼漢字");
        }
    }

    #[test]
    fn contained_values_keep_a_panic_while_dropping_inside() {
        struct Failing;
        impl Drop for Failing {
            fn drop(&mut self) {
                panic!("injected drop failure");
            }
        }
        drop(Contained::new(Failing));
    }

    #[test]
    fn panic_is_contained_and_poisoned_session_cannot_be_reused() {
        let fixture = Fixture::new();
        unsafe {
            let session = fixture
                .session
                .as_mut()
                .expect("the fixture opens a session");
            assert!(session.act(|_| panic!("injected failure")).is_none());
            assert!(message(tgskk_session_error(fixture.session)).contains("Rust panic"));
            assert!(tgskk_session_key(fixture.session, 97, 0, 0).is_null());
            assert!(tgskk_session_view(fixture.session).is_null());
            assert_eq!(tgskk_session_may_process(fixture.session, 97, 0), -1);
        }
    }

    /// Borrowed strings must be NUL terminated even when empty: an empty
    /// `String`'s pointer is dangling, so C reading it would fault.
    unsafe fn assert_nul_terminated(pointer: *const c_char, logical_len: usize) {
        assert!(!pointer.is_null());
        assert_ne!(
            pointer.cast::<u8>(),
            std::ptr::NonNull::<u8>::dangling().as_ptr()
        );
        assert_eq!(unsafe { *pointer.add(logical_len) }, 0);
        assert_eq!(
            unsafe { CStr::from_ptr(pointer) }.to_bytes().len(),
            logical_len
        );
    }

    #[test]
    fn view_strings_are_nul_terminated_when_empty() {
        let fixture = Fixture::new();
        unsafe {
            let check = |label: &str| {
                let view = tgskk_session_view(fixture.session);
                assert!(!view.is_null(), "{label}");
                assert_nul_terminated((*view).committed, 0);
                assert_nul_terminated((*view).preedit, 0);
                let mode = message((*view).mode_label);
                assert_nul_terminated((*view).mode_label, mode.len());
            };
            check("new session");
            keys(fixture.session, "K a n j i space");
            tgskk_session_reset(fixture.session);
            check("after reset");
        }
    }

    #[test]
    fn candidate_strings_are_nul_terminated() {
        let fixture = Fixture::new();
        unsafe {
            keys(fixture.session, "K a n j i space");
            let text = message(tgskk_candidate_text(fixture.session, 0));
            assert_eq!(text, "漢字");
            assert_nul_terminated(tgskk_candidate_text(fixture.session, 0), text.len());
            let annotation = message(tgskk_candidate_annotation(fixture.session, 0));
            assert_eq!(annotation, "文字");
            assert_nul_terminated(
                tgskk_candidate_annotation(fixture.session, 0),
                annotation.len(),
            );
            // Out of range and missing annotation are NULL, not dangling.
            assert!(tgskk_candidate_text(fixture.session, usize::MAX).is_null());
            assert!(tgskk_candidate_annotation(fixture.session, usize::MAX).is_null());
        }
    }

    #[test]
    fn zenz_attachment_and_context_errors_preserve_ordinary_composition() {
        let fixture = Fixture::new();
        unsafe {
            let mut error = ptr::null_mut();
            let zenz = tgskk_zenz_new(
                c"/missing/tgskk-worker".as_ptr(),
                c"/missing/model".as_ptr(),
                &raw mut error,
            );
            assert!(!zenz.is_null());
            assert!(error.is_null());
            let before = keys(fixture.session, "K a n j i");
            assert_eq!(message((*before).preedit), "▽かんじ");
            assert_eq!(tgskk_session_set_zenz(fixture.session, zenz), 1);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while tgskk_zenz_status(zenz) != 2 {
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            let diagnostic = tgskk_zenz_take_error(zenz);
            assert!(message(diagnostic).contains("Cannot open Zenz model"));
            tgskk_string_free(diagnostic);
            assert!(tgskk_zenz_take_error(zenz).is_null());
            assert!(tgskk_zenz_take_error(ptr::null()).is_null());
            tgskk_zenz_free(zenz);
            assert_eq!(
                tgskk_session_context(fixture.session, c"駅で".as_ptr(), c"に乗る".as_ptr(), 1),
                1
            );
            assert_eq!(
                tgskk_session_context(fixture.session, c"駅で".as_ptr(), c"".as_ptr(), 1),
                1
            );
            for (left, right) in [
                (ptr::null(), c"に乗る".as_ptr()),
                (c"駅で".as_ptr(), ptr::null()),
            ] {
                assert_eq!(tgskk_session_context(fixture.session, left, right, 1), 0);
                assert_eq!(
                    message(tgskk_session_error(fixture.session)),
                    "Required string is NULL"
                );
            }
            assert_eq!(
                tgskk_session_context(fixture.session, ptr::null(), ptr::null(), 0),
                1
            );
            assert_eq!(
                tgskk_session_context(fixture.session, c"駅で".as_ptr(), c"に乗る".as_ptr(), 0),
                1
            );
            let view = keys(fixture.session, "space");
            assert_eq!(message((*view).preedit), "▼漢字");
            assert_eq!((*view).zenz_applied, 0);
            assert_eq!(tgskk_session_set_zenz(fixture.session, ptr::null()), 1);
            assert_eq!(
                message((*tgskk_session_view(fixture.session)).preedit),
                "▼漢字"
            );
            let view = keys(fixture.session, "Return");
            assert_eq!(message((*view).committed), "漢字");
        }
    }
}
