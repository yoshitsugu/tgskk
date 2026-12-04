//! Surrounding-text policy for the AI context.
//!
//! The adapters only read the text around the caret and the host's
//! capability flags; everything that decides which text reaches the model
//! lives here so the fcitx5 and `IBus` adapters cannot drift apart.
//!
//! Text is measured and cut in `char`s (Unicode scalar values), matching the
//! previous C++ code that used `g_utf8_strlen`/`fcitx::utf8::length` or the
//! number of UTF-16 units per scalar value. Only valid UTF-8 strings are
//! accepted: the adapters own the decoding and hand over `&str`.

/// Characters of text kept immediately left of the caret.
pub const MAX_LEFT_CHARS: usize = 96;
/// Characters of the current line kept right of the caret.
pub const MAX_RIGHT_CHARS: usize = 32;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Surrounding<'a> {
    pub left: &'a str,
    pub right: &'a str,
}

/// Keep the last `max_chars` characters of `text`.
#[must_use]
pub fn truncate_left(text: &str, max_chars: usize) -> &str {
    let count = text.chars().count();
    if count <= max_chars {
        return text;
    }
    let skip = count - max_chars;
    let byte = text
        .char_indices()
        .nth(skip)
        .map_or(text.len(), |(byte, _)| byte);
    &text[byte..]
}

/// Keep up to `max_chars` characters of the first line of `text`.
///
/// The first `\r` or `\n` ends the line, whichever comes first.
#[must_use]
pub fn truncate_right_line(text: &str, max_chars: usize) -> &str {
    let line = match text.find(['\r', '\n']) {
        Some(end) => &text[..end],
        None => text,
    };
    let byte = line
        .char_indices()
        .nth(max_chars)
        .map_or(line.len(), |(byte, _)| byte);
    &line[..byte]
}

/// Whether a query containing surrounding text may reach the network or the
/// local model.
///
/// Sensitive fields (password or the host's disable flag) and selections block
/// it regardless of focus or the AI setting. The four inputs are the whole
/// decision, so separate types would only restate the host flags.
#[must_use]
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "the flags mirror the host capability queries one to one"
)]
pub fn network_allowed(focused: bool, sensitive: bool, selection: bool, ai_enabled: bool) -> bool {
    focused && !sensitive && !selection && ai_enabled
}

/// Which left context a new observation should use.
///
/// The fields are the complete post-observation state, so the adapter stores
/// `left` and `observed` verbatim no matter which variant it receives.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Adopted<'a> {
    pub left: &'a str,
    pub observed: bool,
    /// The notification did not replace `left`.
    pub unchanged: bool,
    /// The host invalidated its text: forget the context.
    pub forgot: bool,
}

/// Decide whether a surrounding-text notification replaces the left context.
///
/// `None` means the host invalidated its surrounding text. An unchanged
/// snapshot is acknowledged after commits in order: it only serves as the
/// remembered snapshot so a newer local commit is kept. `observed_left` is
/// the last snapshot taken from the host and is only meaningful while
/// `observed` is set.
#[must_use]
pub fn adopt_surrounding<'a>(
    observed: bool,
    observed_left: Option<&str>,
    local_left: &'a str,
    incoming_left: Option<&'a str>,
) -> Adopted<'a> {
    match incoming_left {
        None => Adopted {
            left: "",
            observed: false,
            unchanged: false,
            forgot: true,
        },
        Some(incoming) if observed && observed_left == Some(incoming) => Adopted {
            left: local_left,
            observed: true,
            unchanged: true,
            forgot: false,
        },
        Some(incoming) => Adopted {
            left: incoming,
            observed: true,
            unchanged: false,
            forgot: false,
        },
    }
}

/// Roll the local commit back to the last snapshot taken from the host.
///
/// The `IBus` adapter dedupes surrounding-text notifications across composition
/// resets, so the adapter forgets the newer local commit and remembers the
/// snapshot the host originally gave. A subsequent notification that still
/// carries the snapshot then matches `observed_left`, leaving whatever the
/// next local commit writes untouched. Returns the snapshot to use as the
/// new `left`, or `None` if there was no observation to fall back to.
#[must_use]
pub fn rollback_to_snapshot(observed: bool, observed_left: Option<&str>) -> Option<&str> {
    if observed { observed_left } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference implementation of the removed fcitx5 `suffix`, counting
    /// Unicode scalar values instead of `g_utf8_strlen`'s 16-bit units.
    fn cpp_suffix(text: &str, max: usize) -> &str {
        let count = text.chars().count();
        if count > max {
            let skip = count - max;
            let byte = text.char_indices().nth(skip).unwrap().0;
            &text[byte..]
        } else {
            text
        }
    }

    /// Reference implementation of the removed fcitx5 `linePrefix`, which
    /// only cut lines longer than the limit (`truncate_right_line` also
    /// enforces shorter limits the adapters never used).
    fn cpp_line_prefix(text: &str) -> &str {
        let end = text.find(['\r', '\n']).unwrap_or(text.len());
        let line = &text[..end];
        // The old helper only cut when the line exceeded the limit.
        let byte = if line.chars().count() > MAX_RIGHT_CHARS {
            line.char_indices().nth(MAX_RIGHT_CHARS).unwrap().0
        } else {
            line.len()
        };
        &line[..byte]
    }

    #[test]
    fn left_keeps_the_tail_at_every_length() {
        for length in [0, 1, 2, 95, 96, 97, 191, 192, 193] {
            let ascii = "a".repeat(length);
            assert_eq!(truncate_left(&ascii, 96), cpp_suffix(&ascii, 96));
            let wide = "あ".repeat(length);
            assert_eq!(truncate_left(&wide, 96), cpp_suffix(&wide, 96));
        }
        let mixed = "aあb🙂c";
        assert_eq!(truncate_left(mixed, 5), mixed);
        assert_eq!(truncate_left(mixed, 4), "あb🙂c");
        assert_eq!(truncate_left(mixed, 1), "c");
        assert_eq!(truncate_left(mixed, 0), "");
        assert_eq!(truncate_left("", 96), "");
    }

    #[test]
    fn left_96_boundary_is_exact() {
        let text = "あ".repeat(96);
        assert_eq!(truncate_left(&text, 96), text);
        let text = "あ".repeat(97);
        assert_eq!(truncate_left(&text, 96), "あ".repeat(96));
        let text = format!("x{}", "い".repeat(96));
        assert_eq!(truncate_left(&text, 96), "い".repeat(96));
    }

    #[test]
    fn right_stops_at_the_first_line_break() {
        for text in [
            "",
            "\n",
            "\r",
            "\r\n",
            "あいう\n次",
            "あいう\r\n次\n三",
            "a\rb\nc",
            &"あ".repeat(40),
            &"x".repeat(32),
            &"x".repeat(33),
        ] {
            assert_eq!(
                truncate_right_line(text, 32),
                cpp_line_prefix(text),
                "{text:?}"
            );
        }
        assert_eq!(truncate_right_line(&"あ".repeat(32), 32), "あ".repeat(32));
        assert_eq!(
            truncate_right_line(&"あ".repeat(33), 32),
            "あ".repeat(32),
            "32-character boundary"
        );
        assert_eq!(truncate_right_line("aあb🙂c\nzz", 4), "aあb🙂");
        assert_eq!(truncate_right_line("aあb🙂c\nzz", 0), "");
        assert_eq!(truncate_right_line("\nb", 5), "");
        assert_eq!(truncate_right_line("ab\ncd", 32), "ab");
        assert_eq!(truncate_right_line("ab\rcd", 32), "ab");
    }

    #[test]
    fn truncate_matches_reference_for_every_split_point() {
        let text = "駅で🙂\n新聞の\r大学教授";
        for end in 0..=text.chars().count() {
            let prefix: String = text.chars().take(end).collect();
            // The old helper never kept zero characters; compare from one.
            for max in 1..=6 {
                assert_eq!(
                    truncate_left(&prefix, max),
                    cpp_suffix(&prefix, max),
                    "left {prefix:?} {max}"
                );
                // Below the limit the old helper kept the whole line, and it
                // never kept zero characters; compare at the limit and above.
                let line_chars = prefix
                    .chars()
                    .take_while(|c| *c != '\r' && *c != '\n')
                    .count();
                if max >= line_chars {
                    assert_eq!(
                        truncate_right_line(&prefix, max),
                        cpp_line_prefix(&prefix),
                        "right {prefix:?} {max}"
                    );
                } else {
                    // Below the line length the new limit is exact; the old
                    // helper ignored limits under 32 entirely.
                    assert_eq!(
                        truncate_right_line(&prefix, max),
                        prefix.chars().take(max).collect::<String>(),
                        "right {prefix:?} {max}"
                    );
                }
            }
        }
    }

    #[test]
    fn network_needs_focus_visibility_and_ai() {
        for focused in [false, true] {
            for sensitive in [false, true] {
                for selection in [false, true] {
                    for ai_enabled in [false, true] {
                        assert_eq!(
                            network_allowed(focused, sensitive, selection, ai_enabled),
                            focused && !sensitive && !selection && ai_enabled,
                            "focused={focused} sensitive={sensitive} \
                             selection={selection} ai={ai_enabled}"
                        );
                    }
                }
            }
        }
        assert!(network_allowed(true, false, false, true));
        assert!(!network_allowed(true, true, false, true));
        assert!(!network_allowed(true, false, true, true));
        assert!(!network_allowed(true, false, false, false));
        assert!(!network_allowed(false, false, false, true));
    }

    /// Reference implementation of the fcitx5/IBus `updateContext` decision.
    fn cpp_update_context(
        observed: bool,
        observed_left: &str,
        left: &str,
        incoming: Option<&str>,
    ) -> (String, String, bool) {
        let mut observed = observed;
        let mut observed_left = observed_left.to_string();
        let mut left = left.to_string();
        match incoming {
            None => {
                left.clear();
                observed_left.clear();
                observed = false;
            }
            Some(incoming) => {
                let left_incoming = cpp_suffix(incoming, MAX_LEFT_CHARS);
                if !observed || observed_left != left_incoming {
                    left = left_incoming.to_string();
                    observed_left = left_incoming.to_string();
                    observed = true;
                }
            }
        }
        (left, observed_left, observed)
    }

    #[test]
    fn adopt_matches_the_cpp_update_context() {
        let incoming_cases = [
            None,
            Some(""),
            Some("駅で"),
            Some("駅で秘密"),
            Some("あ\r\n次"),
        ];
        let lefts = ["", "駅で", "新聞の"];
        let observed_lefts = ["", "駅で", "大学教授の"];
        for incoming in incoming_cases {
            for observed in [false, true] {
                for left in lefts {
                    for observed_left in observed_lefts {
                        let (want_left, want_observed_left, want_observed) =
                            cpp_update_context(observed, observed_left, left, incoming);
                        // The adapters pass already truncated text.
                        let incoming = incoming.map(|text| cpp_suffix(text, MAX_LEFT_CHARS));
                        let adopted = adopt_surrounding(
                            observed,
                            observed.then_some(observed_left),
                            left,
                            incoming,
                        );
                        let stored_snapshot = if adopted.forgot {
                            String::new()
                        } else if adopted.unchanged {
                            observed_left.to_string()
                        } else {
                            adopted.left.to_string()
                        };
                        assert_eq!(
                            (adopted.left.to_string(), adopted.observed, stored_snapshot),
                            (want_left, want_observed, want_observed_left),
                            "incoming={incoming:?} observed={observed} left={left} \
                             observed_left={observed_left}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn adopt_keeps_local_commits_until_the_snapshot_moves() {
        // An unchanged snapshot after a commit: local text wins.
        let adopted = adopt_surrounding(true, Some("駅で"), "駅で汽車", Some("駅で"));
        assert_eq!(
            adopted,
            Adopted {
                left: "駅で汽車",
                observed: true,
                unchanged: true,
                forgot: false
            }
        );
        // The next distinct snapshot takes over, including our own commit.
        let adopted = adopt_surrounding(true, Some("駅で"), "駅で汽車", Some("駅で汽車"));
        assert_eq!(
            adopted,
            Adopted {
                left: "駅で汽車",
                observed: true,
                unchanged: false,
                forgot: false
            }
        );
        // Before any observation, an empty snapshot is a real observation.
        assert_eq!(
            adopt_surrounding(false, None, "駅で", Some("")),
            Adopted {
                left: "",
                observed: true,
                unchanged: false,
                forgot: false
            }
        );
        // Invalidation forgets everything.
        assert_eq!(
            adopt_surrounding(true, Some("駅で"), "駅で汽車", None),
            Adopted {
                left: "",
                observed: false,
                unchanged: false,
                forgot: true
            }
        );
        // A snapshot equal to the stored observation is not an update even
        // when the local text changed from something else.
        assert_eq!(
            adopt_surrounding(true, Some("駅で"), "新聞の", Some("駅で")),
            Adopted {
                left: "新聞の",
                observed: true,
                unchanged: true,
                forgot: false
            }
        );
    }

    #[test]
    fn adopt_truncates_a_long_snapshot() {
        let long = "あ".repeat(100);
        let incoming = truncate_left(&long, MAX_LEFT_CHARS);
        let adopted = adopt_surrounding(false, None, "", Some(incoming));
        assert_eq!(adopted.left.chars().count(), 96);
        assert_eq!(adopted.left, "あ".repeat(96));
    }

    #[test]
    fn rollback_returns_the_observed_snapshot() {
        assert_eq!(rollback_to_snapshot(true, Some("駅で")), Some("駅で"));
        // No observation yet: the previous C++ `s.left = s.snapshot` would
        // have read an empty string; we forget entirely instead.
        assert_eq!(rollback_to_snapshot(false, None), None);
        // observed_left is only meaningful while observed.
        assert_eq!(rollback_to_snapshot(false, Some("駅で")), None);
    }

    /// Reference implementation of the old `IBus` reset path: `s.left =
    /// s.snapshot` when focused/visible, otherwise `s.forget()`.
    fn cpp_reset(observed: bool, snapshot: &str) -> Option<String> {
        if observed {
            Some(snapshot.to_string())
        } else {
            None
        }
    }

    #[test]
    fn rollback_matches_the_cpp_reset_path() {
        for observed in [false, true] {
            for snapshot in ["", "駅で", "新聞の"] {
                let got = rollback_to_snapshot(observed, observed.then_some(snapshot))
                    .map(str::to_string);
                assert_eq!(got, cpp_reset(observed, snapshot));
            }
        }
    }

    #[test]
    fn limits_are_the_previous_cpp_values() {
        assert_eq!(MAX_LEFT_CHARS, 96);
        assert_eq!(MAX_RIGHT_CHARS, 32);
    }
}
