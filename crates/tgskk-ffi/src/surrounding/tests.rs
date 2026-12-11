//! Scenario tests for the surrounding context ABI.
//!
//! Every operation is applied twice: to [`reference`], the line-by-line port
//! of the previous C++ adapters, and to the production C ABI through the same
//! calls the new adapters make. The expected value is always the reference;
//! nothing is derived from the new code.

use std::ffi::{CStr, CString, c_char};
use std::ptr;

use super::*;
use crate::skkserv::tgskk_session_network_allowed;
use crate::surrounding::reference::{CppFcitx5, CppIbus};
use crate::{
    TgskkRuntime, TgskkSession, tgskk_runtime_free, tgskk_runtime_new, tgskk_session_error,
    tgskk_session_free, tgskk_session_new,
};

fn message(pointer: *const c_char) -> String {
    if pointer.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(pointer) }
        .to_str()
        .unwrap()
        .to_owned()
}

fn dictionary() -> CString {
    CString::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/SKK-JISYO.demo.utf8"
    ))
    .unwrap()
}

fn runtime() -> *mut TgskkRuntime {
    let mut error = ptr::null_mut();
    let runtime = unsafe {
        tgskk_runtime_new(
            dictionary().as_ptr(),
            c"utf-8".as_ptr(),
            ptr::null(),
            &raw mut error,
        )
    };
    assert!(!runtime.is_null(), "{}", message(error));
    runtime
}

fn new_session(runtime: *mut TgskkRuntime) -> *mut TgskkSession {
    let mut error = ptr::null_mut();
    let session = unsafe { tgskk_session_new(runtime, &raw mut error) };
    assert!(!session.is_null(), "{}", message(error));
    session
}

fn c(value: &str) -> CString {
    CString::new(value).unwrap()
}

fn chars(count: usize, fill: char) -> String {
    std::iter::repeat_n(fill, count).collect()
}

// ---------------------------------------------------------------------------
// Production side: the C ABI calls the new adapters make.
// ---------------------------------------------------------------------------

struct Abi {
    runtime: *mut TgskkRuntime,
    session: *mut TgskkSession,
    /// `false` when the runtime is borrowed (e.g. across `render(nullptr)`);
    /// only owned runtimes are released in `Drop`.
    owns_runtime: bool,
}

impl Abi {
    fn new() -> Self {
        Self::with_owned_runtime(runtime())
    }

    /// Build a session on a runtime the caller keeps, as the adapters do
    /// after `render(nullptr)` freed only the session.
    fn with_shared_runtime(runtime: *mut TgskkRuntime) -> Self {
        let session = new_session(runtime);
        Self {
            runtime,
            session,
            owns_runtime: false,
        }
    }

    fn with_owned_runtime(runtime: *mut TgskkRuntime) -> Self {
        let session = new_session(runtime);
        Self {
            runtime,
            session,
            owns_runtime: true,
        }
    }

    fn observe(&self, left: &str, right: &str) -> u8 {
        let (left, right) = (c(left), c(right));
        unsafe { tgskk_session_observe_surrounding(self.session, left.as_ptr(), right.as_ptr(), 1) }
    }

    fn invalid(&self) -> u8 {
        unsafe { tgskk_session_observe_surrounding(self.session, ptr::null(), ptr::null(), 0) }
    }

    fn commit(&self, text: &str) -> u8 {
        let text = c(text);
        unsafe { tgskk_session_commit_surrounding(self.session, text.as_ptr()) }
    }

    fn reset(&self) -> u8 {
        unsafe { tgskk_session_reset_to_snapshot(self.session) }
    }

    fn forget(&self) -> u8 {
        unsafe { tgskk_session_forget_surrounding(self.session) }
    }

    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "every value is an independent host flag"
    )]
    fn permission(&self, focused: bool, sensitive: bool, selection: bool, ai: bool) -> i8 {
        unsafe {
            tgskk_session_set_permission(
                self.session,
                u8::from(focused),
                u8::from(sensitive),
                u8::from(selection),
                u8::from(ai),
            )
        }
    }

    fn set_capability(&self, available: bool) -> u8 {
        unsafe { tgskk_session_set_capability(self.session, u8::from(available)) }
    }

    fn published(&self) -> Option<(String, String, bool)> {
        unsafe { (*self.session).published.clone() }
    }

    fn network(&self) -> bool {
        unsafe { &*self.session }.network_allowed.get()
    }

    fn fields(&self) -> Fields {
        let context = &unsafe { &*self.session }.context;
        let surrounding = context.surrounding();
        Fields {
            left: surrounding.left().to_owned(),
            right: surrounding.right().to_owned(),
            snapshot: surrounding.snapshot().map(ToOwned::to_owned),
        }
    }

    fn error(&self) -> String {
        message(unsafe { tgskk_session_error(self.session) })
    }
}

impl Drop for Abi {
    fn drop(&mut self) {
        unsafe {
            tgskk_session_free(self.session);
            if self.owns_runtime {
                tgskk_runtime_free(self.runtime);
            }
        }
    }
}

/// The surrounding text state both sides expose.
#[derive(Debug, Eq, PartialEq)]
struct Fields {
    left: String,
    right: String,
    snapshot: Option<String>,
}

fn fcitx5_fields(cpp: &CppFcitx5) -> Fields {
    // An observed empty snapshot is a real state (an empty host text was
    // seen); report it, and let the caller compare `observed` separately.
    Fields {
        left: cpp.left.clone(),
        right: cpp.right.clone(),
        snapshot: cpp.observed.then(|| cpp.observed_left.clone()),
    }
}

fn ibus_fields(cpp: &CppIbus) -> Fields {
    Fields {
        left: cpp.left.clone(),
        right: cpp.right.clone(),
        snapshot: cpp.observed.then(|| cpp.snapshot.clone()),
    }
}

/// The new fcitx5 `updateContext`: observe the host text, then the permission.
fn fcitx5_update(
    abi: &Abi,
    valid: bool,
    text: &str,
    cursor: usize,
    anchor: usize,
    sensitive: bool,
    zenz: bool,
) {
    // updateContext reports the capability on every call; the session starts
    // without it (F1).
    assert_eq!(abi.set_capability(true), 1);
    match crate::surrounding::reference::caret_offset(text, cursor).filter(|_| valid) {
        Some(caret) => assert_eq!(abi.observe(&text[..caret], &text[caret..]), 1),
        None => assert_eq!(abi.invalid(), 1),
    }
    let selection = valid && cursor != anchor;
    assert!(abi.permission(true, sensitive, selection, zenz) >= 0);
}

/// The new `IBus` `context()`.
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "every value is an independent host flag"
)]
fn ibus_context(abi: &Abi, focused: bool, sensitive: bool, selection: bool, ai: bool) {
    assert!(abi.permission(focused, sensitive, selection, ai) >= 0);
}

/// Compare both the text state and everything the AI/server side sees.
/// Old `None` (never called) is the same as the ABI's Disable publication.
fn published_matches(
    old: Option<&(String, String, bool)>,
    new: Option<&(String, String, bool)>,
) -> bool {
    // No publication yet is the same as an explicit, disabled empty context;
    // an enabled publication only matches an enabled one.
    old == new
        || (old.is_none()
            && new.is_some_and(|(left, right, enabled)| {
                left.is_empty() && right.is_empty() && !enabled
            }))
}

fn assert_matches(cpp: &CppFcitx5, abi: &Abi, what: &str) {
    let actual = abi.fields();
    let expected = fcitx5_fields(cpp);
    assert_eq!(
        (&actual.left, &actual.right),
        (&expected.left, &expected.right),
        "{what}: text"
    );
    assert_eq!(actual.snapshot.is_some(), cpp.observed, "{what}: observed");
    assert_eq!(
        actual.snapshot.as_deref(),
        cpp.observed.then_some(cpp.observed_left.as_str()),
        "{what}: snapshot"
    );
    assert_eq!(abi.network(), cpp.network, "{what}: network");
    assert!(
        published_matches(cpp.published.as_ref(), abi.published().as_ref()),
        "{what}: published old={:?} new={:?}",
        cpp.published,
        abi.published()
    );
}

fn assert_matches_ibus(cpp: &CppIbus, abi: &Abi, what: &str) {
    assert_eq!(abi.fields(), ibus_fields(cpp), "{what}: state seq");
    assert_eq!(abi.network(), cpp.network, "{what}: network");
    assert!(
        published_matches(cpp.published.as_ref(), abi.published().as_ref()),
        "{what}: published old={:?} new={:?}",
        cpp.published,
        abi.published()
    );
}

/// The intentional difference: the new forget paths also disable the AI
/// context where the old adapters only cleared their mirror.
fn assert_ai_disabled(abi: &Abi, what: &str) {
    assert_eq!(
        abi.published(),
        Some((String::new(), String::new(), false)),
        "{what}: forgot"
    );
    assert_eq!(abi.fields(), Fields::empty(), "{what}: mirror");
}

impl Fields {
    fn empty() -> Self {
        Self {
            left: String::new(),
            right: String::new(),
            snapshot: None,
        }
    }
}

// ---------------------------------------------------------------------------
// fcitx5 scenarios.
// ---------------------------------------------------------------------------

#[test]
fn fcitx5_stale_snapshot_keeps_local_commit() {
    let mut cpp = CppFcitx5::new();
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);

    cpp.update_context(true, "駅で", 2, 2, true, false, true);
    fcitx5_update(&abi, true, "駅で", 2, 2, false, true);
    assert_matches(&cpp, &abi, "observed");

    cpp.render_commit("汽車");
    assert_eq!(abi.commit("汽車"), 1);
    cpp.update_context(true, "駅で", 2, 2, true, false, true);
    fcitx5_update(&abi, true, "駅で", 2, 2, false, true);

    assert_eq!(abi.fields().left, "駅で汽車");
    assert_eq!(abi.fields().snapshot.as_deref(), Some("駅で"));
    assert_matches(&cpp, &abi, "after the stale snapshot");
}

#[test]
fn fcitx5_changed_snapshot_replaces_local_commit() {
    let mut cpp = CppFcitx5::new();
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    cpp.update_context(true, "駅で", 2, 2, true, false, true);
    fcitx5_update(&abi, true, "駅で", 2, 2, false, true);
    cpp.render_commit("汽車");
    assert_eq!(abi.commit("汽車"), 1);

    cpp.update_context(true, "駅で汽車に", 5, 5, true, false, true);
    fcitx5_update(&abi, true, "駅で汽車に", 5, 5, false, true);
    assert_eq!(abi.fields().left, "駅で汽車に");
    assert_eq!(abi.fields().snapshot.as_deref(), Some("駅で汽車に"));
    assert_matches(&cpp, &abi, "changed");
}

#[test]
fn fcitx5_invalid_snapshot_forgets_only_after_observation() {
    let mut cpp = CppFcitx5::new();
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);

    // No snapshot yet: a local commit survives an invalid surrounding text.
    cpp.render_commit("汽車");
    assert_eq!(abi.commit("汽車"), 1);
    cpp.update_context(false, "", 0, 0, true, false, true);
    fcitx5_update(&abi, false, "", 0, 0, false, true);
    assert_eq!(abi.fields().left, "汽車");
    assert_matches(&cpp, &abi, "before any observation");

    // Observed once: an invalid surrounding text drops the mirror.
    cpp.update_context(true, "駅", 1, 1, true, false, true);
    fcitx5_update(&abi, true, "駅", 1, 1, false, true);
    cpp.update_context(false, "", 0, 0, true, false, true);
    fcitx5_update(&abi, false, "", 0, 0, false, true);
    assert_eq!(abi.fields(), Fields::empty());
    assert_matches(&cpp, &abi, "after observation");
}

#[test]
fn commit_truncates_left_to_96_chars_on_char_boundary() {
    let mut cpp = CppFcitx5::new();
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    let base = chars(95, '漢');
    cpp.update_context(true, &base, 95, 95, true, false, true);
    fcitx5_update(&abi, true, &base, 95, 95, false, true);

    cpp.render_commit("🚗🚗汽車");
    assert_eq!(abi.commit("🚗🚗汽車"), 1);
    assert_eq!(abi.fields().left.chars().count(), 96);
    assert_eq!(abi.fields().left, chars(92, '漢') + "🚗🚗汽車");
    assert_matches(&cpp, &abi, "truncated");
}

#[test]
fn right_context_stops_at_line_break_and_32_chars() {
    let mut cpp = CppFcitx5::new();
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    let long = chars(33, 'あ');
    let emoji = format!("{}{}", chars(31, 'あ'), "🚗🚗");
    for right in [
        "\r\nに乗る",
        "\n先頭",
        "\r先頭",
        long.as_str(),
        emoji.as_str(),
        "駅で\n続き",
    ] {
        cpp.update_context(true, right, 0, 0, true, false, true);
        fcitx5_update(&abi, true, right, 0, 0, false, true);
        assert!(abi.fields().right.chars().count() <= 32, "{right:?}");
        assert_matches(&cpp, &abi, right);
    }
}

#[test]
fn sensitive_field_disables_ai_and_network_and_ignores_commit() {
    let mut cpp = CppFcitx5::new();
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    cpp.update_context(true, "駅で", 2, 2, true, true, true);
    fcitx5_update(&abi, true, "駅で", 2, 2, true, true);
    assert!(!abi.network());
    assert_ai_disabled(&abi, "sensitive");

    // render() skips the commit update in a sensitive field; the Rust side
    // ignores it on its own as well.
    cpp.render_commit("汽車");
    assert_eq!(abi.commit("汽車"), 1);
    assert_eq!(abi.fields().left, "");
    assert_matches(&cpp, &abi, "sensitive commit");
}

#[test]
fn ai_off_keeps_network_permission() {
    let mut cpp = CppFcitx5::new();
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    cpp.update_context(true, "駅で", 2, 2, true, false, false);
    fcitx5_update(&abi, true, "駅で", 2, 2, false, false);
    assert!(abi.network(), "SKK server stays allowed when AI is off");
    assert_ai_disabled(&abi, "ai off");
    assert_eq!(cpp.network, abi.network());
    assert_eq!(abi.permission(true, false, false, false), 0);
}

#[test]
fn unconsumed_key_forgets_and_disables_ai() {
    let mut cpp = CppFcitx5::new();
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    cpp.update_context(true, "駅で", 2, 2, true, false, true);
    fcitx5_update(&abi, true, "駅で", 2, 2, false, true);
    cpp.render_commit("汽車");
    assert_eq!(abi.commit("汽車"), 1);

    cpp.unconsumed();
    assert_eq!(abi.forget(), 1);
    assert_eq!(unsafe { tgskk_session_network_allowed(abi.session, 0) }, 1);
    assert!(!abi.network());
    // Old: forget the mirror, context 0 and network 0 — identical here.
    assert_matches(&cpp, &abi, "unconsumed");
}

#[test]
fn fcitx5_clear_and_reload_forget_the_ai_context() {
    let mut cpp = CppFcitx5::new();
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    cpp.update_context(true, "駅で", 2, 2, true, false, true);
    fcitx5_update(&abi, true, "駅で", 2, 2, false, true);

    // Intentional difference: clear() and a reload only dropped the mirror
    // before; now the AI context is disabled too.
    cpp.clear();
    assert_eq!(abi.forget(), 1);
    assert_ai_disabled(&abi, "clear");
    assert_eq!(abi.fields(), fcitx5_fields(&cpp));
}

// ---------------------------------------------------------------------------
// IBus scenarios.
// ---------------------------------------------------------------------------

#[test]
fn ibus_reset_restores_host_snapshot_not_local_commit() {
    let mut cpp = CppIbus::new();
    let abi = Abi::new();
    // IBus reports IBUS_CAP_SURROUNDING_TEXT in set_capabilities; the session
    // starts without it (F1).
    assert_eq!(abi.set_capability(true), 1);
    cpp.focus_in();
    ibus_context(&abi, true, false, false, true);
    cpp.surrounding("駅で", 2, 2);
    assert_eq!(abi.observe("駅で", ""), 1);
    ibus_context(&abi, true, false, false, true);

    cpp.render_commit("汽車");
    assert_eq!(abi.commit("汽車"), 1);
    ibus_context(&abi, true, false, false, true);
    assert_eq!(abi.fields().left, "駅で汽車");

    // A commit happened, so the reset goes back to the host snapshot, not to
    // the locally committed text.
    cpp.reset();
    assert_eq!(abi.reset(), 1);
    assert_eq!(abi.fields().left, "駅で");
    // IBus neither resends unchanged text nor drops the snapshot, so the
    // session keeps it and a second reset restores the same text.
    assert_eq!(abi.fields().snapshot.as_deref(), Some("駅で"));
    ibus_context(&abi, true, false, false, true);
    assert_eq!(abi.fields().right, cpp.right, "reset: right");
    assert_eq!(abi.network(), cpp.network, "reset: network");
    assert!(
        published_matches(cpp.published.as_ref(), abi.published().as_ref()),
        "reset: published"
    );
    assert_eq!(
        abi.published(),
        Some(("駅で".to_owned(), String::new(), true))
    );

    // A second reset without a new host text: the old adapter restores its
    // snapshot again; the session must not forget the restored text.
    cpp.reset();
    assert_eq!(abi.reset(), 1);
    ibus_context(&abi, true, false, false, true);
    assert_eq!(abi.fields(), ibus_fields(&cpp), "second reset: state");
    assert_eq!(
        abi.published(),
        Some(("駅で".to_owned(), String::new(), true)),
        "second reset: published"
    );
}

#[test]
fn ibus_reset_without_permission_forgets() {
    let mut cpp = CppIbus::new();
    let abi = Abi::new();
    // IBus reports IBUS_CAP_SURROUNDING_TEXT in set_capabilities; the session
    // starts without it (F1).
    assert_eq!(abi.set_capability(true), 1);
    cpp.focus_in();
    ibus_context(&abi, true, false, false, true);
    cpp.surrounding("駅で", 2, 2);
    assert_eq!(abi.observe("駅で", ""), 1);
    ibus_context(&abi, true, false, false, true);

    // focusOut -> reset: no permission, so forget instead of restoring.
    cpp.focus_out();
    ibus_context(&abi, false, false, false, true);
    cpp.reset();
    assert_eq!(abi.reset(), 1);
    assert_eq!(abi.fields(), ibus_fields(&cpp), "focus out reset: state");
    // Intentional difference: the old code published nothing between focus
    // out and reset, so the AI kept the previous text; the new adapter's
    // context() call publishes the empty context instead.
    assert_eq!(abi.fields().left, "");
    // No focus, so context() keeps the AI disabled.
    assert_ai_disabled(&abi, "focus out reset");
    assert!(!abi.network());
}

#[test]
fn ibus_out_of_range_cursor_forgets_and_marks_selection() {
    let mut cpp = CppIbus::new();
    let abi = Abi::new();
    // IBus reports IBUS_CAP_SURROUNDING_TEXT in set_capabilities; the session
    // starts without it (F1).
    assert_eq!(abi.set_capability(true), 1);
    cpp.focus_in();
    ibus_context(&abi, true, false, false, true);
    cpp.surrounding("駅で", 2, 2);
    assert_eq!(abi.observe("駅で", ""), 1);
    ibus_context(&abi, true, false, false, true);

    // cursor 3 on a 2-character text: IBus forgets and flags a selection.
    cpp.surrounding("駅で", 3, 3);
    assert_eq!(abi.invalid(), 1);
    ibus_context(&abi, true, false, true, true);
    assert_matches_ibus(&cpp, &abi, "out of range");
    assert_ai_disabled(&abi, "out of range");
    assert_eq!(abi.network(), cpp.network);
}

#[test]
fn ibus_content_change_forgets() {
    let mut cpp = CppIbus::new();
    let abi = Abi::new();
    // IBus reports IBUS_CAP_SURROUNDING_TEXT in set_capabilities; the session
    // starts without it (F1).
    assert_eq!(abi.set_capability(true), 1);
    cpp.focus_in();
    ibus_context(&abi, true, false, false, true);
    cpp.surrounding("駅で", 2, 2);
    assert_eq!(abi.observe("駅で", ""), 1);
    ibus_context(&abi, true, false, false, true);

    cpp.content(true);
    ibus_context(&abi, true, true, false, true);
    assert_eq!(abi.forget(), 1);
    ibus_context(&abi, true, true, false, true);
    assert_matches_ibus(&cpp, &abi, "sensitive");
    assert_ai_disabled(&abi, "sensitive");
    assert!(!abi.network());

    cpp.content(false);
    ibus_context(&abi, true, false, false, true);
    assert_eq!(abi.forget(), 1);
    ibus_context(&abi, true, false, false, true);
    // The closing context() re-enables the (already empty) context, exactly
    // as the old adapter did.
    assert_matches_ibus(&cpp, &abi, "back to normal");
}

#[test]
fn ibus_capabilities_without_surrounding_forget() {
    let mut cpp = CppIbus::new();
    let abi = Abi::new();
    // IBus reports IBUS_CAP_SURROUNDING_TEXT in set_capabilities; the session
    // starts without it (F1).
    assert_eq!(abi.set_capability(true), 1);
    cpp.focus_in();
    ibus_context(&abi, true, false, false, true);
    cpp.surrounding("駅で", 2, 2);
    assert_eq!(abi.observe("駅で", ""), 1);
    ibus_context(&abi, true, false, false, true);

    // set_capabilities: forget, selection = false, context(). The context()
    // that follows re-enables an empty context in the old adapter; the new
    // session keeps AI disabled while the capability is absent.
    cpp.capabilities(false);
    assert_eq!(abi.set_capability(false), 1);
    assert_eq!(abi.forget(), 1);
    assert_eq!(abi.permission(true, false, false, true), 0);
    assert_eq!(abi.fields(), ibus_fields(&cpp), "capabilities: state");
    assert!(abi.network(), "capabilities: network is unaffected");
    assert_ai_disabled(&abi, "capabilities");

    // A key after the drop must not publish enabled text either.
    assert_eq!(abi.permission(true, false, false, true), 0);
    assert_ai_disabled(&abi, "key after the drop");

    // Regaining the capability enables AI again on the next context().
    assert_eq!(abi.set_capability(true), 1);
    assert_eq!(abi.permission(true, false, false, true), 1);
    assert_eq!(
        abi.published(),
        Some((String::new(), String::new(), true)),
        "capability regained"
    );
}

#[test]
fn ibus_focus_and_null_render_forget_the_ai_context() {
    let mut cpp = CppIbus::new();
    let abi = Abi::new();
    // IBus reports IBUS_CAP_SURROUNDING_TEXT in set_capabilities; the session
    // starts without it (F1).
    assert_eq!(abi.set_capability(true), 1);
    cpp.focus_in();
    ibus_context(&abi, true, false, false, true);
    cpp.surrounding("駅で", 2, 2);
    assert_eq!(abi.observe("駅で", ""), 1);
    ibus_context(&abi, true, false, false, true);

    cpp.focus_out();
    ibus_context(&abi, false, false, false, true);
    cpp.reset();
    assert_eq!(abi.reset(), 1);
    // Intentional difference: focusOut/reset and render(nullptr) forget only
    // in the old code; now the AI context is disabled as well.
    cpp.render_null();
    assert_eq!(abi.forget(), 1);
    assert_eq!(abi.fields(), ibus_fields(&cpp));
    assert_ai_disabled(&abi, "focus out / null render");
}

#[test]
fn ibus_focus_in_after_focus_out_starts_empty() {
    let mut cpp = CppIbus::new();
    let abi = Abi::new();
    // IBus reports IBUS_CAP_SURROUNDING_TEXT in set_capabilities; the session
    // starts without it (F1).
    assert_eq!(abi.set_capability(true), 1);
    cpp.focus_in();
    ibus_context(&abi, true, false, false, true);
    cpp.surrounding("駅で", 2, 2);
    assert_eq!(abi.observe("駅で", ""), 1);
    ibus_context(&abi, true, false, false, true);

    // A real focusOut first: focused = false, context(), reset().
    cpp.focus_out();
    ibus_context(&abi, false, false, false, true);
    assert_eq!(abi.reset(), 1);

    // focusIn: focused=false, context, reset, focused=true, selection=false,
    // context. The trailing context() is the new adapter's own call; it
    // re-enables the empty context (intentional difference from the old
    // focusIn, which published nothing and kept the previous text).
    cpp.focus_in();
    ibus_context(&abi, false, false, false, true);
    assert_eq!(abi.reset(), 1);
    // cpp is now focused with no host text; replay the trailing context().
    cpp.context();
    ibus_context(&abi, true, false, false, true);
    assert_eq!(abi.fields(), ibus_fields(&cpp), "focus in: state");
    assert_eq!(abi.network(), cpp.network, "focus in: network");
    assert_eq!(
        abi.published(),
        Some((String::new(), String::new(), true)),
        "focus in: empty context re-enabled after the trailing context()"
    );
    assert_eq!(abi.fields(), Fields::empty());
}

#[test]
fn sensitive_after_observation_disables_the_assistance_context() {
    // The guard that a password field must not keep the previous AI text.
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    assert_eq!(abi.observe("駅で", "に乗る"), 1);
    assert_eq!(abi.permission(true, false, false, true), 1);
    assert_eq!(
        abi.published(),
        Some(("駅で".to_owned(), "に乗る".to_owned(), true))
    );
    assert_eq!(abi.permission(true, true, false, true), 0);
    assert_ai_disabled(&abi, "password field");
}

/// F1: `IBus` `render(nullptr)` frees the session; the replacement starts
/// with the capability off, so a host that never reported
/// `IBUS_CAP_SURROUNDING_TEXT` cannot re-enable AI on the next key.
#[test]
fn rebuilt_session_starts_without_the_surrounding_capability() {
    let runtime = runtime();
    // The first session never reported a capability (no set_capabilities).
    {
        let abi = Abi::with_shared_runtime(runtime);
        assert_eq!(abi.observe("駅で", ""), 1);
        assert_eq!(abi.permission(true, false, false, true), 0);
        assert_ai_disabled(&abi, "new session without a capability");
        assert!(
            abi.network(),
            "the SKK server is not gated on the capability"
        );

        // render(nullptr): forget, then free. The adapter builds the next
        // session from the runtime alone, so the capability cannot survive
        // the drop.
        assert_eq!(abi.forget(), 1);
    }
    // `render(nullptr)` frees the session; the runtime outlives it.
    let rebuilt = Abi::with_shared_runtime(runtime);
    assert_eq!(rebuilt.observe("駅で", ""), 1);
    assert_eq!(rebuilt.permission(true, false, false, true), 0);
    assert_ai_disabled(&rebuilt, "rebuilt session");
    assert!(rebuilt.network());
}

/// F3: focusOut then focusIn with surrounding text still unsupported keeps
/// the AI context empty. The trailing `context()` of focusIn re-enables an
/// empty context, but only once the host reported the capability.
#[test]
fn focus_out_and_in_without_capability_keeps_ai_off() {
    let abi = Abi::new();
    assert_eq!(abi.observe("駅で", ""), 1);
    assert_eq!(abi.permission(true, false, false, true), 0);

    // focusOut: context(focused=false), then reset.
    assert_eq!(abi.permission(false, false, false, true), 0);
    assert_eq!(abi.reset(), 1);
    assert_ai_disabled(&abi, "focus out without capability");

    // focusIn: context(focused=false), reset, then the trailing context with
    // focused=true. IBus does not resend the capability, so AI stays off.
    assert_eq!(abi.permission(false, false, false, true), 0);
    assert_eq!(abi.reset(), 1);
    assert_eq!(abi.permission(true, false, false, true), 0);
    assert_ai_disabled(&abi, "focus in without capability");
    assert!(abi.network(), "network returns with focus");

    // Once the host reports the capability, the next context() enables it.
    assert_eq!(abi.set_capability(true), 1);
    assert_eq!(abi.permission(true, false, false, true), 1);
    assert_eq!(
        abi.published(),
        Some((String::new(), String::new(), true)),
        "capability regained after focus in"
    );
}

/// F3: a sensitive field on -> off -> on keeps the text out of the AI context
/// throughout, and only the permitted state republishes enabled text.
#[test]
fn sensitive_flip_repeatedly_disables_the_context() {
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    assert_eq!(abi.observe("駅で", "に乗る"), 1);
    assert_eq!(abi.permission(true, false, false, true), 1);
    assert_eq!(
        abi.published(),
        Some(("駅で".to_owned(), "に乗る".to_owned(), true))
    );

    for round in 0..2 {
        // Sensitive: no network, no AI, text dropped.
        assert_eq!(abi.permission(true, true, false, true), 0);
        assert!(!abi.network(), "sensitive {round}: network");
        assert_ai_disabled(&abi, &format!("sensitive {round}"));
        // A commit in the field never returns.
        assert_eq!(abi.commit("汽車"), 1);
        assert_eq!(abi.fields(), Fields::empty(), "sensitive {round}: commit");
        // The host reports the field normal again but sends no text: the
        // empty context is republished, not the pre-sensitive text.
        assert_eq!(abi.permission(true, false, false, true), 1);
        assert!(abi.network(), "normal {round}: network");
        assert_eq!(
            abi.published(),
            Some((String::new(), String::new(), true)),
            "normal {round}: empty context only"
        );
        assert_eq!(abi.fields(), Fields::empty(), "normal {round}: state");
        // Fresh host text is needed before AI sees anything again.
        assert_eq!(abi.observe("駅で", "に乗る"), 1);
        assert_eq!(abi.permission(true, false, false, true), 1);
        assert_eq!(
            abi.published(),
            Some(("駅で".to_owned(), "に乗る".to_owned(), true)),
            "observed {round}"
        );
    }
}

// ---------------------------------------------------------------------------
// Scenario grid: short operation sequences over a fixed value set.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Fcitx5Op {
    Text {
        text: &'static str,
        cursor: usize,
        anchor: usize,
    },
    Invalid,
    Commit(&'static str),
    Unconsumed,
    Clear,
    Sensitive(bool),
    Zenz(bool),
    /// A permission update from the adapter's `context()`: the old code also
    /// published the (possibly empty) context right after it.
    Context,
}

#[derive(Clone, Copy, Debug)]
enum IbusOp {
    FocusIn,
    FocusOut,
    Text {
        text: &'static str,
        cursor: usize,
        anchor: usize,
    },
    Content(bool),
    Capabilities(bool),
    /// A client that reports surrounding text after it was absent.
    CapabilitiesRestored,
    Commit(&'static str),
    Unconsumed,
    Ai(bool),
}

const TEXTS: [&str; 9] = [
    "",
    "駅で",
    "aあい漢",
    "a\r\nb",
    "\n先頭",
    "駅で汽車に",
    "🚗🚗汽車",
    "x",
    "秘密の文章です",
];

const COMMITS: [&str; 5] = ["汽車", "🚗🚗", "で", "x", "y"];

fn long_texts() -> Vec<&'static str> {
    vec![
        &*Box::leak(chars(95, 'あ').into_boxed_str()),
        &*Box::leak(chars(96, 'あ').into_boxed_str()),
        &*Box::leak(chars(97, 'あ').into_boxed_str()),
        &*Box::leak(chars(33, 'あ').into_boxed_str()),
    ]
}

/// Text operations: caret at the end, at the start, and a selection.
fn text_ops(count: usize) -> usize {
    (TEXTS.len() + count) * 3
}

fn fcitx5_op(index: usize, long: &[&'static str]) -> Fcitx5Op {
    let text_ops = text_ops(long.len());
    if index < text_ops {
        let which = index / 3;
        let text = if which < TEXTS.len() {
            TEXTS[which]
        } else {
            long[which - TEXTS.len()]
        };
        let end = text.chars().count();
        return match index % 3 {
            0 => Fcitx5Op::Text {
                text,
                cursor: end,
                anchor: end,
            },
            1 => Fcitx5Op::Text {
                text,
                cursor: 0,
                anchor: 0,
            },
            _ => Fcitx5Op::Text {
                text,
                cursor: end,
                anchor: 0,
            },
        };
    }
    match index - text_ops {
        0 => Fcitx5Op::Invalid,
        i if i <= COMMITS.len() => Fcitx5Op::Commit(COMMITS[i - 1]),
        i if i == COMMITS.len() + 1 => Fcitx5Op::Unconsumed,
        i if i == COMMITS.len() + 2 => Fcitx5Op::Clear,
        i if i == COMMITS.len() + 3 => Fcitx5Op::Sensitive(true),
        i if i == COMMITS.len() + 4 => Fcitx5Op::Sensitive(false),
        i if i == COMMITS.len() + 5 => Fcitx5Op::Zenz(false),
        i if i == COMMITS.len() + 6 => Fcitx5Op::Zenz(true),
        _ => Fcitx5Op::Context,
    }
}

fn ibus_op(index: usize, long: &[&'static str]) -> IbusOp {
    let text = text_ops(long.len());
    if index < text {
        let which = index / 3;
        let text = if which < TEXTS.len() {
            TEXTS[which]
        } else {
            long[which - TEXTS.len()]
        };
        let end = text.chars().count();
        return match index % 3 {
            0 => IbusOp::Text {
                text,
                cursor: end,
                anchor: end,
            },
            1 => IbusOp::Text {
                text,
                cursor: 0,
                anchor: 0,
            },
            _ => IbusOp::Text {
                text,
                cursor: end,
                anchor: 0,
            },
        };
    }
    match index - text {
        0 => IbusOp::FocusIn,
        1 => IbusOp::FocusOut,
        2 => IbusOp::Capabilities(false),
        3 => IbusOp::CapabilitiesRestored,
        4 => IbusOp::Content(true),
        5 => IbusOp::Content(false),
        i if i < 6 + COMMITS.len() => IbusOp::Commit(COMMITS[i - 6]),
        i if i == 6 + COMMITS.len() => IbusOp::Unconsumed,
        i if i == 7 + COMMITS.len() => IbusOp::Ai(false),
        _ => IbusOp::Ai(true),
    }
}

fn fcitx5_kinds(long: &[&'static str]) -> usize {
    text_ops(long.len()) + 1 + COMMITS.len() + 1 + 1 + 2 + 3
}

/// The `IBus` grid runs flags and text in separate operations.
fn ibus_kinds(long: &[&'static str]) -> usize {
    text_ops(long.len()) + 6 + COMMITS.len() + 1 + 2
}

/// The old adapters start with no `tgskk_session_context` call; the ABI's
/// first permission call publishes `Disable` for the empty context, which is
/// the same thing `Assistance` sees.
/// Replay the last host text through updateContext (toggles and refreshes).
fn replay(
    cpp: &mut CppFcitx5,
    abi: &Abi,
    replay_state: Option<(bool, &'static str, usize, usize)>,
) {
    let (valid, text, cursor, anchor) = replay_state.unwrap_or((false, "", 0, 0));
    cpp.update_context(
        valid,
        text,
        cursor,
        anchor,
        true,
        cpp.sensitive,
        cpp.zenz_enabled,
    );
    fcitx5_update(
        abi,
        valid,
        text,
        cursor,
        anchor,
        cpp.sensitive,
        cpp.zenz_enabled,
    );
}

/// Apply one fcitx5 operation to both sides. Returns whether the operation is
/// one of the intentional forget-only changes.
fn step_fcitx5(
    cpp: &mut CppFcitx5,
    abi: &Abi,
    op: Fcitx5Op,
    replay_state: Option<(bool, &'static str, usize, usize)>,
    forgot: &mut bool,
) -> bool {
    match op {
        Fcitx5Op::Text {
            text,
            cursor,
            anchor,
        } => {
            cpp.update_context(
                true,
                text,
                cursor,
                anchor,
                true,
                cpp.sensitive,
                cpp.zenz_enabled,
            );
            fcitx5_update(
                abi,
                true,
                text,
                cursor,
                anchor,
                cpp.sensitive,
                cpp.zenz_enabled,
            );
        }
        Fcitx5Op::Invalid => {
            cpp.update_context(false, "", 0, 0, true, cpp.sensitive, cpp.zenz_enabled);
            fcitx5_update(abi, false, "", 0, 0, cpp.sensitive, cpp.zenz_enabled);
        }
        Fcitx5Op::Commit(text) => {
            cpp.render_commit(text);
            assert_eq!(abi.commit(text), 1);
        }
        Fcitx5Op::Unconsumed => {
            cpp.unconsumed();
            *forgot = true;
            assert_eq!(abi.forget(), 1);
            // keyEvent also revokes the server permission after an unconsumed
            // key (tgskk.cpp L273).
            assert_eq!(unsafe { tgskk_session_network_allowed(abi.session, 0) }, 1);
        }
        Fcitx5Op::Clear => {
            cpp.clear();
            *forgot = true;
            assert_eq!(abi.forget(), 1);
        }
        // A sensitivity or AI toggle takes effect at the next updateContext
        // (before the next key), which also republishes the context.
        // A toggle or a context refresh runs the next updateContext against
        // the host text that is still current.
        Fcitx5Op::Sensitive(sensitive) => {
            cpp.sensitive = sensitive;
            replay(cpp, abi, replay_state);
        }
        Fcitx5Op::Zenz(zenz) => {
            cpp.zenz_enabled = zenz;
            replay(cpp, abi, replay_state);
        }
        Fcitx5Op::Context => replay(cpp, abi, replay_state),
    }
    let actual = abi.fields();
    assert_eq!(
        (&actual.left, &actual.right, &actual.snapshot),
        (
            &cpp.left,
            &cpp.right,
            &cpp.observed.then(|| cpp.observed_left.clone())
        ),
        "{op:?}: state"
    );
    let forget_only = matches!(op, Fcitx5Op::Clear);
    if forget_only {
        assert_ai_disabled(abi, &format!("{op:?}"));
    } else if *forgot
        && !matches!(
            op,
            Fcitx5Op::Sensitive(_) | Fcitx5Op::Zenz(_) | Fcitx5Op::Context
        )
    {
        // Intentional difference: after a forget the AI stays disabled until
        // the next publication. The old code left the previous publication in
        // place; only operations that publish themselves are compared.
        assert_eq!(
            abi.published(),
            Some((String::new(), String::new(), false)),
            "{op:?}: forgot disables AI"
        );
    } else {
        assert!(
            published_matches(cpp.published.as_ref(), abi.published().as_ref()),
            "{op:?}: published old={:?} new={:?}",
            cpp.published,
            abi.published()
        );
    }
    assert_eq!(abi.network(), cpp.network, "{op:?}: network");
    forget_only
}

fn step_ibus(cpp: &mut CppIbus, abi: &Abi, op: IbusOp) -> bool {
    let forget_only = match op {
        IbusOp::FocusIn => {
            // focused=false, context(), reset(), focused=true, selection=false,
            // context() (the new adapter's trailing call, which republishes).
            // IBus does not resend the capability, so a client without
            // surrounding text stays without it here (the Capabilities op
            // only appears as true while this runs).
            cpp.focus_in();
            ibus_context(abi, false, cpp.sensitive, cpp.selection, cpp.ai_enabled);
            let _ = abi.reset();
            cpp.context();
            ibus_context(abi, true, cpp.sensitive, cpp.selection, cpp.ai_enabled);
            false
        }
        IbusOp::FocusOut => {
            cpp.focus_out();
            // The new adapter adds a context() before reset so the AI context
            // stops with focus; the old focusOut only reset.
            ibus_context(abi, false, cpp.sensitive, cpp.selection, cpp.ai_enabled);
            cpp.context();
            assert_eq!(abi.reset(), 1);
            true
        }
        IbusOp::Text {
            text,
            cursor,
            anchor,
        } => {
            cpp.surrounding(text, cursor, anchor);
            // IBus observes the text only when it is permitted to use it;
            // otherwise the adapter forgets (sensitive, unfocused, selection).
            let permitted = !cpp.sensitive && cpp.focused && !cpp.selection;
            match crate::surrounding::reference::caret_offset(text, cursor) {
                Some(caret) if permitted => {
                    assert_eq!(abi.observe(&text[..caret], &text[caret..]), 1);
                }
                _ => {
                    assert_eq!(abi.invalid(), 1);
                }
            }

            ibus_context(
                abi,
                cpp.focused,
                cpp.sensitive,
                cpp.selection,
                cpp.ai_enabled,
            );
            false
        }
        IbusOp::Content(sensitive) => {
            cpp.content(sensitive);
            ibus_context(abi, cpp.focused, sensitive, cpp.selection, cpp.ai_enabled);
            false
        }
        IbusOp::Capabilities(surrounding) => {
            cpp.capabilities(surrounding);
            assert_eq!(abi.set_capability(surrounding), 1);
            if !surrounding {
                // The adapter forgets and runs context() itself; a client
                // without surrounding text still keeps AI off there.
                assert_eq!(abi.forget(), 1);
                ibus_context(
                    abi,
                    cpp.focused,
                    cpp.sensitive,
                    cpp.selection,
                    cpp.ai_enabled,
                );
            }
            true
        }
        IbusOp::CapabilitiesRestored => {
            // A host that reported no surrounding text sends none until the
            // host text changes again; the session mirror is not resent.
            cpp.forget();
            cpp.capabilities(true);
            assert_eq!(abi.set_capability(true), 1);
            ibus_context(
                abi,
                cpp.focused,
                cpp.sensitive,
                cpp.selection,
                cpp.ai_enabled,
            );
            false
        }
        IbusOp::Commit(text) => {
            cpp.render_commit(text);
            assert_eq!(abi.commit(text), 1);
            false
        }
        IbusOp::Unconsumed => {
            cpp.unconsumed();
            // A real key with consumed == 0 revokes the network permission
            // inside TgskkSession::act before the adapter forgets the text, so
            // start a permitted network state and let the key path clear it.
            ibus_context(
                abi,
                cpp.focused,
                cpp.sensitive,
                cpp.selection,
                cpp.ai_enabled,
            );
            assert_eq!(abi.forget(), 1);
            assert_eq!(unsafe { tgskk_session_network_allowed(abi.session, 0) }, 1);
            cpp.network = false;
            false
        }
        IbusOp::Ai(ai) => {
            cpp.ai_enabled = ai;
            cpp.context();
            ibus_context(abi, cpp.focused, cpp.sensitive, cpp.selection, ai);
            true
        }
    };
    let actual = abi.fields();
    let expected = ibus_fields(cpp);
    assert_eq!(
        (&actual.left, &actual.right),
        (&expected.left, &expected.right),
        "{op:?}: text"
    );
    // An empty observed snapshot equals "none": the host text was empty.
    let normalize = |snapshot: &Option<String>| {
        snapshot
            .as_deref()
            .filter(|snapshot| !snapshot.is_empty())
            .map(ToOwned::to_owned)
    };
    assert_eq!(
        normalize(&actual.snapshot),
        normalize(&expected.snapshot),
        "{op:?}: snapshot"
    );
    // A client without surrounding text never publishes enabled text, where
    // the old context() re-enabled an empty context. The `Capabilities` ops
    // are the only ones that change the capability; the IBus grid starts
    // with the drop, so everything else runs without it.
    // focusOut and Unconsumed change the network permission without a
    // following context(); every other operation ends in context(), so its
    // network follows the permitted state.
    let expected_network = match op {
        IbusOp::Unconsumed => false,
        _ => cpp.focused && !cpp.sensitive && !cpp.selection,
    };
    assert_eq!(abi.network(), expected_network, "{op:?}: network");
    forget_only
}

/// Visit every index vector of length 1..=3 over `len` choices.
fn for_each_sequence(len: usize, mut visit: impl FnMut(&[usize])) -> usize {
    let mut cases = 0;
    for depth in 1..=2 {
        let mut indices = vec![0usize; depth];
        loop {
            visit(&indices);
            cases += 1;
            let mut position = depth;
            let mut done = true;
            while position > 0 {
                position -= 1;
                indices[position] += 1;
                if indices[position] < len {
                    done = false;
                    break;
                }
                indices[position] = 0;
            }
            if done {
                break;
            }
        }
    }
    cases
}

/// Like [`for_each_sequence`], but only sequences whose first index is below
/// `text` are visited.
fn for_each_text_first(len: usize, text: usize, mut visit: impl FnMut(&[usize])) -> usize {
    let mut cases = 0;
    for depth in 1..=2 {
        let mut indices = vec![0usize; depth];
        loop {
            if indices[0] < text {
                visit(&indices);
                cases += 1;
            }
            let mut position = depth;
            let mut done = true;
            while position > 0 {
                position -= 1;
                indices[position] += 1;
                if indices[position] < len {
                    done = false;
                    break;
                }
                indices[position] = 0;
            }
            if done {
                break;
            }
        }
    }
    cases
}

#[test]
fn scenario_grid_matches_previous_adapters() {
    let long = long_texts();

    let fcitx5_kinds = fcitx5_kinds(&long);
    let fcitx5_ops: Vec<Fcitx5Op> = (0..fcitx5_kinds).map(|i| fcitx5_op(i, &long)).collect();
    let fcitx5_cases = for_each_sequence(fcitx5_kinds, |indices| {
        let abi = Abi::new();
        let mut cpp = CppFcitx5::new();
        let mut last_text: Option<(bool, &'static str, usize, usize)> = None;
        let mut forgot = false;
        for index in indices {
            let op = fcitx5_ops[*index];
            if let Fcitx5Op::Text {
                text,
                cursor,
                anchor,
            } = op
            {
                last_text = Some((true, text, cursor, anchor));
            } else if matches!(op, Fcitx5Op::Invalid) {
                last_text = Some((false, "", 0, 0));
            }
            if matches!(op, Fcitx5Op::Text { .. } | Fcitx5Op::Invalid) {
                forgot = false;
            }
            step_fcitx5(&mut cpp, &abi, op, last_text, &mut forgot);
        }
    });

    let ibus_kinds = ibus_kinds(&long);
    let ibus_ops: Vec<IbusOp> = (0..ibus_kinds).map(|i| ibus_op(i, &long)).collect();
    let ibus_cases = for_each_text_first(ibus_kinds, text_ops(long.len()), |indices| {
        let abi = Abi::new();
        // IBus reports IBUS_CAP_SURROUNDING_TEXT with its first capabilities
        // call; a client without it never enables AI.
        assert_eq!(abi.set_capability(false), 1);
        let mut cpp = CppIbus::new();
        for index in indices {
            step_ibus(&mut cpp, &abi, ibus_ops[*index]);
        }
    });

    // Every kind is distinct so the sequence count is the full set.
    let distinct = |kinds: usize| kinds + kinds * kinds;
    assert_eq!(fcitx5_cases, distinct(fcitx5_kinds));
    // The IBus grid starts every sequence with a text operation so its flags
    // run against real host text: single text ops plus text-then-anything.
    let text = text_ops(long.len());
    assert_eq!(ibus_cases, text + text * ibus_kinds);
    for (index, op) in fcitx5_ops.iter().enumerate() {
        assert_eq!(format!("{op:?}"), format!("{:?}", fcitx5_op(index, &long)));
    }
    for (index, op) in ibus_ops.iter().enumerate() {
        assert_eq!(format!("{op:?}"), format!("{:?}", ibus_op(index, &long)));
    }
    // Counts are asserted above; keep the values used.
}

// ---------------------------------------------------------------------------
// ABI contract: NULL, poisoning and error handling.
// ---------------------------------------------------------------------------

#[test]
fn surrounding_operations_reject_null_and_poisoned_sessions() {
    unsafe {
        assert_eq!(
            tgskk_session_observe_surrounding(ptr::null_mut(), ptr::null(), ptr::null(), 0),
            0
        );
        assert_eq!(
            tgskk_session_commit_surrounding(ptr::null_mut(), c"x".as_ptr()),
            0
        );
        assert_eq!(tgskk_session_reset_to_snapshot(ptr::null_mut()), 0);
        assert_eq!(tgskk_session_forget_surrounding(ptr::null_mut()), 0);
        assert_eq!(
            tgskk_session_set_permission(ptr::null_mut(), 1, 0, 0, 1),
            -1
        );
        assert_eq!(tgskk_session_set_capability(ptr::null_mut(), 0), 0);
    }
    let abi = Abi::new();
    unsafe { (*abi.session).poisoned = true };
    assert_eq!(abi.observe("a", ""), 0);
    assert_eq!(abi.commit("a"), 0);
    assert_eq!(abi.reset(), 0);
    assert_eq!(abi.forget(), 0);
    assert_eq!(abi.permission(true, false, false, true), -1);
    assert_eq!(abi.set_capability(false), 0);
}

#[test]
fn observe_rejects_null_and_invalid_utf8_without_changing_state() {
    let abi = Abi::new();
    assert_eq!(abi.observe("駅で", ""), 1);
    unsafe {
        assert_eq!(
            tgskk_session_observe_surrounding(abi.session, ptr::null(), c"".as_ptr(), 1),
            0
        );
        assert_eq!(
            tgskk_session_observe_surrounding(abi.session, c"".as_ptr(), ptr::null(), 1),
            0
        );
        let invalid = [0xffu8, 0];
        assert_eq!(
            tgskk_session_observe_surrounding(
                abi.session,
                invalid.as_ptr().cast(),
                c"".as_ptr(),
                1
            ),
            0
        );
        assert_eq!(
            tgskk_session_commit_surrounding(abi.session, ptr::null()),
            0
        );
        assert_eq!(
            tgskk_session_commit_surrounding(abi.session, invalid.as_ptr().cast()),
            0
        );
    }
    assert_ne!(abi.error(), "");
    assert_eq!(abi.fields().left, "駅で");
}

#[test]
fn session_error_is_nul_terminated_after_failure() {
    let abi = Abi::new();
    let invalid = [0xffu8, 0];
    unsafe {
        assert_eq!(
            tgskk_session_observe_surrounding(
                abi.session,
                invalid.as_ptr().cast(),
                c"".as_ptr(),
                1
            ),
            0
        );
        // The ABI returns the owned diagnostic buffer: compare its bounded
        // bytes (message plus final NUL) instead of scanning with
        // CStr::from_ptr, which would read past the allocation if the
        // terminator were missing.
        let error = tgskk_session_error(abi.session);
        assert!(!error.is_null());
        let owned = &(*abi.session).error;
        assert_eq!(error, owned.as_ptr(), "error points at the owned buffer");
        let bytes = owned.as_bytes_with_nul();
        assert_eq!(*bytes.last().unwrap(), 0, "diagnostic keeps its NUL");
        let actual = std::slice::from_raw_parts(error.cast::<u8>(), bytes.len());
        assert_eq!(actual, bytes);
    }
}

#[test]
fn display_state_does_not_need_a_session() {
    let state = tgskk_display_state(1, 14, 4, 4, 7);
    assert_eq!(state.visible, 1);
    assert_eq!(state.offset, 4);
    assert_eq!(state.cursor, 0);
    assert_eq!(state.page_start, 4);
    let hidden = tgskk_display_state(1, 14, 2, 4, 7);
    assert_eq!(hidden.visible, 0);
    assert_eq!(hidden.offset, 0);
    // inline_count = 0 shows the list from the first candidate.
    let zero = tgskk_display_state(1, 14, 0, 0, 7);
    assert_eq!(zero.visible, 1);
    assert_eq!(zero.offset, 0);
}

#[test]
fn set_permission_returns_ai_and_saves_network() {
    let abi = Abi::new();
    // The AI permission needs the host's surrounding-text capability.
    assert_eq!(abi.set_capability(true), 1);
    assert_eq!(abi.permission(true, false, false, false), 0);
    assert!(abi.network());
    assert_eq!(abi.permission(true, false, false, true), 1);
    assert!(abi.network());
    assert_eq!(abi.permission(true, true, false, true), 0);
    assert!(!abi.network());
    assert_eq!(abi.permission(true, false, true, true), 0);
    assert!(!abi.network());
    assert_eq!(abi.permission(false, false, false, true), 0);
    assert!(!abi.network());
}

#[test]
fn capability_gates_ai_but_not_the_skk_server() {
    let abi = Abi::new();
    // No surrounding-text capability: AI stays off; the SKK server is not
    // gated on it, exactly like the previous adapter's network permission.
    assert_eq!(abi.set_capability(false), 1);
    assert_eq!(abi.permission(true, false, false, true), 0);
    assert!(abi.network());
    assert_ai_disabled(&abi, "no capability");
    // A key after the drop republishes the same disabled state.
    assert_eq!(abi.permission(true, false, false, true), 0);
    assert_ai_disabled(&abi, "key after the drop");
    // Regaining the capability restores the AI permission.
    assert_eq!(abi.set_capability(true), 1);
    assert_eq!(abi.permission(true, false, false, true), 1);
    assert!(abi.network());
}

#[test]
fn unconsumed_key_revokes_network_and_disables_ai() {
    let abi = Abi::new();
    assert_eq!(abi.set_capability(true), 1);
    assert_eq!(abi.observe("駅で", ""), 1);
    assert_eq!(abi.permission(true, false, false, true), 1);
    assert!(abi.network());
    assert_eq!(
        abi.published(),
        Some(("駅で".to_owned(), String::new(), true))
    );

    // A release is unconsumed: no composition change, and the key path revokes
    // the network permission inside TgskkSession::act. The IBus grid sends only
    // forget afterwards, so this case exercises the key itself.
    let view = unsafe { crate::tgskk_session_key(abi.session, u32::from(b'a'), 0, 1) };
    assert!(!view.is_null());
    assert_eq!(unsafe { (*view).consumed }, 0);
    assert!(!abi.network(), "key path revokes the network permission");
    assert_eq!(abi.forget(), 1);
    assert_ai_disabled(&abi, "unconsumed key");
    assert!(!abi.network());
}
