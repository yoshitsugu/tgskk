//! Session-level tests for the surrounding and display functions.
//!
//! They build real sessions, so they live in their own target: the pure
//! `mirror_tests` inside `surrounding` still run where the FFI library cannot
//! link (no xkbcommon on some development hosts).

#![cfg(test)]

use crate::surrounding::*;
use crate::tests::{Fixture, keys, message};
use crate::{TgskkSession, tgskk_session_choose, tgskk_session_error, tgskk_session_view};
use std::ffi::{CString, c_char};
use std::ptr;
use tgskk_frontend::{
    DisplayState, MAX_LEFT_CHARS, MAX_RIGHT_CHARS, candidate_page_move, candidate_page_start,
    truncate_left,
};

fn cstring(text: &str) -> CString {
    CString::new(text).unwrap()
}

unsafe fn left(session: *const TgskkSession) -> String {
    unsafe { message(tgskk_session_surrounding_left(session)) }
}

unsafe fn right(session: *const TgskkSession) -> String {
    unsafe { message(tgskk_session_surrounding_right(session)) }
}

unsafe fn adopt(session: *mut TgskkSession, text: &str) -> u8 {
    let text = cstring(text);
    unsafe { tgskk_session_adopt_surrounding(session, text.as_ptr(), 1) }
}

#[test]
fn update_truncates_on_character_boundaries() {
    let fixture = Fixture::new();
    let session = fixture.session;
    unsafe {
        let long = "あ".repeat(100);
        let left_text = cstring(&long);
        let right_text = cstring(&format!("{}\nnext line", "x".repeat(40)));
        assert_eq!(
            tgskk_session_update_surrounding(session, left_text.as_ptr(), right_text.as_ptr(), 1),
            1
        );
        assert_eq!(left(session), "あ".repeat(MAX_LEFT_CHARS));
        assert_eq!(right(session), "x".repeat(MAX_RIGHT_CHARS));

        let exact = cstring(&"い".repeat(MAX_LEFT_CHARS));
        assert_eq!(
            tgskk_session_update_surrounding(session, exact.as_ptr(), ptr::null(), 1),
            1,
            "NULL right is an empty right context"
        );
        assert_eq!(left(session), "い".repeat(MAX_LEFT_CHARS));
        assert_eq!(right(session), "");

        let mixed = cstring("aあb🙂c");
        assert_eq!(
            tgskk_session_update_surrounding(session, mixed.as_ptr(), mixed.as_ptr(), 1),
            1
        );
        assert_eq!(left(session), "aあb🙂c");

        assert_eq!(
            tgskk_session_update_surrounding(session, ptr::null(), ptr::null(), 1),
            0,
            "NULL left is an error like tgskk_session_context"
        );
        assert_eq!(
            message(tgskk_session_error(session)),
            "Required string is NULL"
        );

        assert_eq!(
            tgskk_session_update_surrounding(session, ptr::null(), ptr::null(), 0),
            1
        );
        assert_eq!(left(session), "");
        assert_eq!(right(session), "");

        let invalid = [0xff_u8, 0xfe, 0];
        assert_eq!(
            tgskk_session_update_surrounding(
                session,
                invalid.as_ptr().cast::<c_char>(),
                ptr::null(),
                1
            ),
            0
        );
        assert_eq!(
            tgskk_session_update_surrounding(ptr::null_mut(), exact.as_ptr(), ptr::null(), 1),
            0
        );
        assert!(tgskk_session_surrounding_left(ptr::null()).is_null());
        assert!(tgskk_session_surrounding_right(ptr::null()).is_null());
    }
}

/// The mirror must reproduce the fcitx5/IBus `updateContext` state.
fn reference_update(state: &mut (String, String, String, bool), incoming: Option<&str>) {
    let (left, observed_left, _right, observed) = state;
    match incoming {
        None => {
            left.clear();
            observed_left.clear();
            *observed = false;
        }
        Some(incoming) => {
            let cut = truncate_left(incoming, MAX_LEFT_CHARS).to_owned();
            if !*observed || *observed_left != cut {
                *left = cut.clone();
                *observed_left = cut;
                *observed = true;
            }
        }
    }
}

#[test]
fn adopt_matches_the_adapters() {
    let fixture = Fixture::new();
    let session = fixture.session;
    let mut reference = (String::new(), String::new(), String::new(), false);
    let long = "あ".repeat(100);
    let inputs = [
        None,
        Some(""),
        Some("駅で"),
        Some("駅で"),
        Some("駅で秘密"),
        Some("駅で秘密"),
        None,
        Some(long.as_str()),
        Some("新聞の"),
    ];
    for incoming in inputs {
        unsafe {
            let returned = match incoming {
                None => tgskk_session_adopt_surrounding(session, ptr::null(), 0),
                Some(text) => adopt(session, text),
            };
            let before = reference.clone();
            reference_update(&mut reference, incoming);
            let changed = before.0 != reference.0 || before.3 != reference.3;
            assert_eq!(returned, u8::from(changed), "incoming={incoming:?}");
            assert_eq!(left(session), reference.0, "incoming={incoming:?}");
        }
    }
    unsafe {
        assert_eq!(tgskk_session_adopt_surrounding(session, ptr::null(), 1), 0);
        assert_eq!(
            message(tgskk_session_error(session)),
            "Required string is NULL"
        );
        assert_eq!(
            tgskk_session_adopt_surrounding(ptr::null_mut(), ptr::null(), 0),
            0
        );
    }
}

#[test]
fn adopt_replaces_the_observation() {
    // Mirrors the fcitx5 flow: a snapshot, a local commit, then the stale
    // snapshot the application still reports after the commit.
    let fixture = Fixture::new();
    let session = fixture.session;
    unsafe {
        let text = cstring("駅で");
        tgskk_session_update_surrounding(session, text.as_ptr(), ptr::null(), 1);
        assert_eq!(left(session), "駅で");
        // Local commit: the adapters adopt the extended text, which becomes
        // both the local left context and the stored snapshot.
        assert_eq!(adopt(session, "駅で駅"), 1);
        assert_eq!(left(session), "駅で駅");
        // Unchanged snapshot after the commit does not discard the commit.
        assert_eq!(adopt(session, "駅で駅"), 0);
        assert_eq!(left(session), "駅で駅");
        // Focus loss forgets; the next observation is taken as-is.
        tgskk_session_update_surrounding(session, ptr::null(), ptr::null(), 0);
        assert_eq!(left(session), "");
        assert_eq!(adopt(session, "駅で"), 1);
        assert_eq!(left(session), "駅で");
    }
}

#[test]
fn adopt_unchanged_snapshot_keeps_the_local_commit() {
    let fixture = Fixture::new();
    let session = fixture.session;
    unsafe {
        let text = cstring("新聞の");
        tgskk_session_update_surrounding(session, text.as_ptr(), ptr::null(), 1);
        assert_eq!(left(session), "新聞の");
        assert_eq!(adopt(session, "駅で"), 1);
        assert_eq!(left(session), "駅で");
        // The mirror only replaces text when the snapshot moves.
        assert_eq!(adopt(session, "駅で"), 0);
        assert_eq!(left(session), "駅で");
        assert_eq!(adopt(session, "駅で駅"), 1);
        assert_eq!(left(session), "駅で駅");
        assert_eq!(adopt(session, "駅で駅"), 0);
    }
}

#[test]
fn display_state_describes_the_visible_list() {
    let fixture = Fixture::new();
    let session = fixture.session;
    unsafe {
        let initial = tgskk_session_display_state(session, 4, 7);
        assert_eq!(
            initial,
            TgskkDisplayState {
                generation: 0,
                candidate_offset: 0,
                selected: 0,
                count: 0,
                inline_count: 4,
                page_size: 7,
                mode: 0,
            }
        );
        let defaults = tgskk_session_display_state(session, 0, 0);
        assert_eq!(
            defaults.inline_count,
            tgskk_frontend::DEFAULT_INLINE_CANDIDATES
        );
        assert_eq!(defaults.page_size, tgskk_frontend::CANDIDATE_PAGE_SIZE);

        keys(session, "K a n j i");
        let selecting = tgskk_session_display_state(session, 4, 7);
        assert_eq!(
            selecting.count,
            (*tgskk_session_view(session)).candidate_count
        );
        assert!(selecting.count > 0);
        assert_eq!(selecting.selected, 0);
        assert_eq!(
            selecting.candidate_offset, 0,
            "inline candidates show no list"
        );

        let mut selected = 0;
        while tgskk_session_display_state(session, 4, 7).selected < 5 {
            selected += 1;
            assert!(selected < 100, "candidate list too short");
            tgskk_session_choose(session, selected);
        }
        let state = tgskk_session_display_state(session, 4, 7);
        assert_eq!(state.selected, selected);
        assert_eq!(state.candidate_offset, 4);
        let absolute = DisplayState::split(state.selected, state.count, 4, 7);
        assert_eq!(
            absolute.page_move(true, false),
            candidate_page_move(state.count, state.selected, 4, true, false, 7)
        );
        assert_eq!(
            absolute.page_start(),
            candidate_page_start(state.selected, 4, 7)
        );
        assert!(state.selected >= state.candidate_offset);

        assert_eq!(
            tgskk_session_display_mode(session, 41, 4),
            0,
            "first display records without a predecessor"
        );
        assert_eq!(tgskk_session_display_mode(session, 42, 4), 41);
        let noted = tgskk_session_display_state(session, 4, 7);
        assert_eq!(noted.generation, 42);
        assert_eq!(noted.mode, 4);
        assert_eq!(tgskk_session_display_mode(ptr::null_mut(), 1, 0), 0);
        assert_eq!(
            tgskk_session_display_state(ptr::null(), 4, 7),
            TgskkDisplayState::default()
        );
    }
}

#[test]
fn ai_permission_covers_every_combination() {
    let fixture = Fixture::new();
    let session = fixture.session;
    for focused in [0, 1] {
        for sensitive in [0, 1] {
            for selection in [0, 1] {
                for ai in [0, 1] {
                    let got = unsafe {
                        tgskk_session_ai_allowed(session, focused, sensitive, selection, ai)
                    };
                    let want =
                        u8::from(focused != 0 && sensitive == 0 && selection == 0 && ai != 0);
                    assert_eq!(got, want, "{focused}{sensitive}{selection}{ai}");
                }
            }
        }
    }
    assert_eq!(
        unsafe { tgskk_session_ai_allowed(ptr::null_mut(), 1, 0, 0, 1) },
        0
    );
}
