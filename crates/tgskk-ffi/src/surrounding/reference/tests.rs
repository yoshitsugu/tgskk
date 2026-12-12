//! Helper tests for [`super`].
//!
//! These only pin the shared `suffix` / `linePrefix` / caret helpers against
//! the values the old adapters produced. The adapter state machines are
//! exercised by the scenario tests in `../tests.rs`.

use super::*;

use std::iter::repeat_n;

fn chars(count: usize, fill: char) -> String {
    repeat_n(fill, count).collect()
}

#[test]
fn caret_offset_matches_character_counting() {
    // fcitx5 tgskk.cpp L427 uses utf8::ncharByteLength, IBus engine.cpp L381
    // uses g_utf8_offset_to_pointer; both count characters.
    assert_eq!(caret_offset("", 0), Some(0));
    assert_eq!(caret_offset("駅で", 2), Some(6));
    assert_eq!(caret_offset("駅で", 1), Some(3));
    assert_eq!(caret_offset("駅で", 3), None);
}

#[test]
fn suffix_keeps_the_last_96_chars() {
    // tgskk.cpp L393–L398.
    let text = chars(97, 'あ');
    assert_eq!(suffix(&text), chars(96, 'あ'));
    assert_eq!(suffix("駅で"), "駅で");
}

#[test]
fn line_prefix_stops_at_break_then_32_chars() {
    // tgskk.cpp L400–L405, engine.cpp L77–L84.
    assert_eq!(line_prefix("駅で\r\nに乗る"), "駅で");
    assert_eq!(line_prefix("\n先頭"), "");
    assert_eq!(line_prefix(&chars(33, 'あ')), chars(32, 'あ'));
    assert_eq!(
        line_prefix(&format!("{}{}", chars(31, 'あ'), "🚗🚗")),
        format!("{}🚗", chars(31, 'あ'))
    );
}
