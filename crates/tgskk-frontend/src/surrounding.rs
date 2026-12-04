//! Surrounding text around the caret, the local commits that follow it, and
//! the host permissions derived from focus, sensitivity and selection.
//!
//! The previous `fcitx5` and `IBus` adapters each kept `left`, `right`, a host
//! snapshot and their own decision about which one wins. That decision now
//! lives in [`Context`]: `observe` decides whether the host snapshot replaces
//! a newer local commit, and `commit` never touches the snapshot. Adapters only
//! report what the host gave them.
//!
//! The stored values are capped at [`MAX_LEFT_CHARS`] and [`MAX_RIGHT_CHARS`]
//! characters. Those are storage limits; the language model applies its own
//! shorter limits when it consumes the text. None of this touches FFI or OS
//! APIs.

/// Maximum number of Unicode scalar values kept left of the caret.
pub const MAX_LEFT_CHARS: usize = 96;
/// Maximum number of Unicode scalar values kept right of the caret.
pub const MAX_RIGHT_CHARS: usize = 32;

/// Text before the caret, capped at `max_chars` Unicode scalar values.
#[must_use]
pub fn truncate_left(text: &str, max_chars: usize) -> &str {
    let skip = text.chars().count().saturating_sub(max_chars);
    &text[char_boundary_at(text, skip)..]
}

/// Text after the caret up to the first line break, capped at `max_chars`
/// Unicode scalar values.
#[must_use]
pub fn truncate_right_line(text: &str, max_chars: usize) -> &str {
    let line = text.split(['\r', '\n']).next().unwrap_or_default();
    let end = char_boundary_at(line, max_chars);
    &line[..end]
}

/// Byte offset of the `count`-th character boundary, or the text length when
/// the text has fewer characters. Always a valid UTF-8 boundary.
fn char_boundary_at(text: &str, count: usize) -> usize {
    text.char_indices()
        .nth(count)
        .map_or(text.len(), |(index, _)| index)
}

/// Host snapshot left of the caret and the current text right of it.
///
/// `snapshot` is `None` until a valid host snapshot has been observed. The
/// snapshot is the host text only; a local commit never changes it, so an
/// unchanged snapshot arriving after a commit cannot discard that commit.
/// `reset_to_snapshot` restores from the snapshot without consuming it, so
/// repeated resets of unchanged host text restore the same text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Surrounding {
    left: String,
    right: String,
    snapshot: Option<String>,
}

impl Surrounding {
    #[must_use]
    pub fn left(&self) -> &str {
        &self.left
    }

    #[must_use]
    pub fn right(&self) -> &str {
        &self.right
    }

    #[must_use]
    pub fn snapshot(&self) -> Option<&str> {
        self.snapshot.as_deref()
    }

    fn observe(&mut self, left: &str, right: &str) {
        let left = truncate_left(left, MAX_LEFT_CHARS);
        truncate_right_line(right, MAX_RIGHT_CHARS).clone_into(&mut self.right);
        if self.snapshot.as_deref() != Some(left) {
            left.clone_into(&mut self.left);
            self.snapshot = Some(left.to_owned());
        }
    }

    fn commit(&mut self, text: &str) {
        self.left.push_str(text);
        let skip = self.left.chars().count().saturating_sub(MAX_LEFT_CHARS);
        self.left.drain(..char_boundary_at(&self.left, skip));
    }

    fn clear(&mut self) {
        self.left.clear();
        self.right.clear();
        self.snapshot = None;
    }
}

/// What the adapters know about the host when they report surrounding text.
#[allow(
    clippy::struct_excessive_bools,
    reason = "field-for-field mirror of the host focus, sensitivity and selection flags"
)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Access {
    pub focused: bool,
    pub sensitive: bool,
    pub selection: bool,
    pub ai_enabled: bool,
}

/// Whether network and AI use are allowed. Kept separate: turning AI off must
/// not stop the SKK server, and a sensitive field stops both.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Permission {
    pub network: bool,
    pub ai: bool,
}

/// The permission corresponding to one host state. This is the only place the
/// two flags are computed.
#[must_use]
pub fn permission(access: Access) -> Permission {
    let network = access.focused && !access.sensitive && !access.selection;
    Permission {
        network,
        ai: network && access.ai_enabled,
    }
}

/// What the AI assistance should be told. The FFI layer applies this to
/// `Assistance::context`; nothing else in the adapters does. `Enable` borrows
/// the context text, `EnableOwned` carries a copy when the caller cannot keep
/// the context borrowed while applying it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Publication<'a> {
    Enable { left: &'a str, right: &'a str },
    EnableOwned { left: String, right: String },
    Disable,
}

impl Publication<'_> {
    /// Move the publication into an owned form.
    #[must_use]
    pub fn into_owned(self) -> Publication<'static> {
        match self {
            Publication::Enable { left, right } => Publication::EnableOwned {
                left: left.to_owned(),
                right: right.to_owned(),
            },
            Publication::EnableOwned { left, right } => Publication::EnableOwned { left, right },
            Publication::Disable => Publication::Disable,
        }
    }
}

/// Surrounding text state and the last host [`Access`].
#[derive(Debug, Default)]
pub struct Context {
    surrounding: Surrounding,
    access: Access,
}

impl Context {
    #[must_use]
    pub fn surrounding(&self) -> &Surrounding {
        &self.surrounding
    }

    /// Adopt a valid host snapshot. `left` is the raw text before the caret and
    /// is truncated here. The right text is always refreshed because a commit
    /// inserts at the caret. The snapshot replaces the local left text only
    /// when it differs from the previous snapshot, so applications that
    /// acknowledge a commit late cannot discard a newer local commit.
    pub fn observe(&mut self, left: &str, right: &str) {
        self.surrounding.observe(left, right);
    }

    /// The host reported that surrounding text is unavailable. Once anything
    /// was observed, the mirror is dropped; otherwise local commits survive
    /// so hosts without surrounding text can still feed the model.
    pub fn observe_invalid(&mut self) {
        if self.surrounding.snapshot.is_some() {
            self.surrounding.clear();
        }
    }

    /// Append committed text to the left context. Sensitive fields keep no
    /// context, and the snapshot is never changed.
    pub fn commit(&mut self, text: &str) {
        if !self.access.sensitive {
            self.surrounding.commit(text);
        }
    }

    /// `IBus` reset: text is committed, so the host snapshot becomes current
    /// again. Returns `Some(Disable)` when there is no permitted snapshot, in
    /// which case the caller forgets instead. The snapshot is only read: `IBus`
    /// does not resend unchanged text, so a second reset must still restore it.
    pub fn reset_to_snapshot(&mut self) -> Option<Publication<'static>> {
        if permission(self.access).network
            && let Some(snapshot) = self.surrounding.snapshot.as_deref()
        {
            snapshot.clone_into(&mut self.surrounding.left);
            return None;
        }
        Some(self.forget())
    }

    /// Drop all surrounding state. Always disables AI so a forgotten context
    /// cannot keep scoring with stale text.
    pub fn forget(&mut self) -> Publication<'static> {
        self.surrounding.clear();
        Publication::Disable
    }

    /// Store the host state and return the resulting permission and the
    /// publication the AI layer needs.
    pub fn set_access(&mut self, access: Access) -> (Permission, Publication<'_>) {
        self.access = access;
        let permission = permission(access);
        if permission.ai {
            let (left, right) = (self.surrounding.left(), self.surrounding.right());
            (permission, Publication::Enable { left, right })
        } else {
            (permission, self.forget())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use Access as A;

    const FOCUSED: A = A {
        focused: true,
        sensitive: false,
        selection: false,
        ai_enabled: false,
    };

    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "every flag is an independent value from the host"
    )]
    fn access(focused: bool, sensitive: bool, selection: bool, ai_enabled: bool) -> A {
        A {
            focused,
            sensitive,
            selection,
            ai_enabled,
        }
    }

    fn chars(count: usize, fill: char) -> String {
        std::iter::repeat_n(fill, count).collect()
    }

    #[test]
    fn truncate_left_keeps_the_tail_on_character_boundaries() {
        assert_eq!(truncate_left("", 96), "");
        assert_eq!(truncate_left("あ", 0), "");
        assert_eq!(truncate_left("あいうえ", 2), "うえ");
        assert_eq!(truncate_left("あいうえ", 4), "あいうえ");
        assert_eq!(truncate_left("あいうえ", 5), "あいうえ");
        assert_eq!(truncate_left("abcde", 3), "cde");
        assert_eq!(truncate_left("aあい漢", 2), "い漢");
        assert_eq!(truncate_left("aあい漢", 0), "");
        assert_eq!(truncate_left("aあい漢", usize::MAX), "aあい漢");
        assert_eq!(truncate_left("\nあ\r\n漢", 2), "\n漢");
    }

    #[test]
    fn truncate_right_line_stops_at_break_and_character_count() {
        assert_eq!(truncate_right_line("", 32), "");
        assert_eq!(truncate_right_line("abc", 0), "");
        assert_eq!(truncate_right_line("abc", 32), "abc");
        assert_eq!(truncate_right_line("abc", 2), "ab");
        assert_eq!(truncate_right_line("\nあいう", 32), "");
        assert_eq!(truncate_right_line("\r\nあいう", 32), "");
        assert_eq!(truncate_right_line("あい\rうえ", 32), "あい");
        assert_eq!(truncate_right_line("あい\nうえ", 32), "あい");
        assert_eq!(truncate_right_line("あ\x0bい", 32), "あ\x0bい");
        assert_eq!(truncate_right_line(&chars(33, 'あ'), 32), chars(32, 'あ'));
        assert_eq!(truncate_right_line(&chars(32, 'あ'), 32), chars(32, 'あ'));
        assert_eq!(truncate_right_line("aあい漢", 3), "aあい");
        assert_eq!(truncate_right_line("aあい漢", usize::MAX), "aあい漢");
    }

    /// The previous fcitx5 `suffix()` counted Unicode scalar values.
    fn cpp_suffix(text: &str) -> String {
        truncate_left(text, 96).to_owned()
    }

    /// The previous `IBus` `linePrefix()`.
    fn cpp_line_prefix(text: &str) -> String {
        truncate_right_line(text, 32).to_owned()
    }

    #[test]
    fn truncation_cases_match_the_previous_adapters() {
        let samples = [
            String::new(),
            "a".to_owned(),
            "あ".to_owned(),
            "駅で".to_owned(),
            chars(95, 'あ'),
            chars(96, 'あ'),
            chars(97, 'あ'),
            format!("{}{}", chars(94, 'a'), "汽車"),
            format!("{}{}", chars(95, 'a'), "🚗🚗汽車"),
            format!("{}{}", chars(96, '🚗'), "あ"),
            "a\r\nb".to_owned(),
            "\n先頭".to_owned(),
            "\r\n先頭".to_owned(),
            chars(32, 'あ') + "\n" + &chars(33, 'い'),
            chars(33, 'あ') + "\r" + &chars(33, 'い'),
            "改行なしで長い右側".repeat(10),
        ];
        for sample in samples {
            assert_eq!(truncate_left(&sample, MAX_LEFT_CHARS), cpp_suffix(&sample));
            assert_eq!(
                truncate_right_line(&sample, MAX_RIGHT_CHARS),
                cpp_line_prefix(&sample)
            );
            for boundary in 0..=sample.chars().count() + 1 {
                let cut = truncate_left(&sample, boundary);
                assert!(sample.ends_with(cut));
                assert_eq!(cut.chars().count(), boundary.min(sample.chars().count()));
            }
        }
    }

    #[test]
    fn permission_covers_every_host_combination() {
        for bits in 0..16u8 {
            let a = access(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
            let p = permission(a);
            let network = a.focused && !a.sensitive && !a.selection;
            assert_eq!(p.network, network, "{a:?}");
            assert_eq!(p.ai, network && a.ai_enabled, "{a:?}");
        }
    }

    #[test]
    fn ai_off_keeps_network_permission() {
        let p = permission(access(true, false, false, false));
        assert!(p.network);
        assert!(!p.ai);
        assert!(!permission(access(false, false, false, true)).network);
        assert!(!permission(access(true, true, false, true)).network);
        assert!(!permission(access(true, false, true, true)).network);
    }

    fn context(access: A) -> Context {
        let mut context = Context::default();
        context.set_access(access);
        context
    }

    fn snapshot_published(context: &mut Context) -> (String, String) {
        match context.set_access(A {
            ai_enabled: true,
            ..FOCUSED
        }) {
            (
                Permission {
                    network: true,
                    ai: true,
                },
                Publication::Enable { left, right },
            ) => (left.to_owned(), right.to_owned()),
            other => panic!("expected an enabled publication, got {other:?}"),
        }
    }

    fn set_ai(context: &mut Context, ai_enabled: bool) {
        let access = A {
            ai_enabled,
            ..FOCUSED
        };
        let (permission, _) = context.set_access(access);
        assert!(permission.network);
    }

    #[test]
    fn observe_sets_snapshot_and_refreshes_right_text() {
        let mut context = context(FOCUSED);
        assert_eq!(context.surrounding().snapshot(), None);
        context.observe("駅で", "に乗る\n続き");
        assert_eq!(context.surrounding().left(), "駅で");
        assert_eq!(context.surrounding().right(), "に乗る");
        assert_eq!(context.surrounding().snapshot(), Some("駅で"));
        context.observe("駅で", "から");
        assert_eq!(context.surrounding().right(), "から");
        assert_eq!(context.surrounding().left(), "駅で");
    }

    #[test]
    fn commit_appends_but_does_not_change_the_snapshot() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        context.commit("汽車");
        assert_eq!(context.surrounding().left(), "駅で汽車");
        assert_eq!(context.surrounding().snapshot(), Some("駅で"));
    }

    #[test]
    fn unchanged_snapshot_keeps_newer_local_commit() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        context.commit("汽車");
        context.observe("駅で", "");
        assert_eq!(context.surrounding().left(), "駅で汽車");
        assert_eq!(context.surrounding().snapshot(), Some("駅で"));
        context.observe("駅で汽車に", "");
        assert_eq!(context.surrounding().left(), "駅で汽車に");
        assert_eq!(context.surrounding().snapshot(), Some("駅で汽車に"));
    }

    #[test]
    fn commit_truncates_left_on_character_boundaries() {
        let mut context = context(FOCUSED);
        context.observe(&chars(95, 'あ'), "");
        context.commit("🚗🚗汽車");
        assert_eq!(context.surrounding().left().chars().count(), 96);
        assert_eq!(context.surrounding().left(), chars(92, 'あ') + "🚗🚗汽車");
    }

    #[test]
    fn sensitive_access_ignores_commits_and_disables_everything() {
        let mut context = context(A {
            focused: true,
            sensitive: true,
            selection: false,
            ai_enabled: true,
        });
        context.observe("駅で", "に");
        context.commit("汽車");
        assert_eq!(context.surrounding().left(), "駅で");
        let (permission, publication) = context.set_access(A {
            focused: true,
            sensitive: true,
            selection: false,
            ai_enabled: true,
        });
        assert!(!permission.network);
        assert!(!permission.ai);
        assert_eq!(publication, Publication::Disable);
        assert_eq!(context.surrounding().left(), "");
        assert_eq!(context.surrounding().snapshot(), None);
    }

    #[test]
    fn observe_invalid_forgets_only_after_observation() {
        let mut context = context(FOCUSED);
        context.observe_invalid();
        context.commit("汽車");
        assert_eq!(context.surrounding().left(), "汽車");
        assert_eq!(context.surrounding().snapshot(), None);
        context.observe("駅", "");
        context.commit("で");
        context.observe_invalid();
        assert_eq!(context.surrounding().left(), "");
        assert_eq!(context.surrounding().right(), "");
        assert_eq!(context.surrounding().snapshot(), None);
    }

    #[test]
    fn forget_returns_disable_and_clears_everything() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "に");
        context.commit("汽車");
        assert_eq!(context.forget(), Publication::Disable);
        assert_eq!(context.surrounding().left(), "");
        assert_eq!(context.surrounding().right(), "");
        assert_eq!(context.surrounding().snapshot(), None);
    }

    #[test]
    fn reset_restores_the_snapshot_after_a_commit() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        context.commit("汽車");
        assert_eq!(context.reset_to_snapshot(), None);
        assert_eq!(context.surrounding().left(), "駅で");
        assert_eq!(context.surrounding().snapshot(), Some("駅で"));
    }

    #[test]
    fn repeated_resets_restore_the_same_snapshot() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        context.commit("汽車");
        assert_eq!(context.reset_to_snapshot(), None);
        // IBus does not resend unchanged surrounding text between resets.
        assert_eq!(context.reset_to_snapshot(), None);
        assert_eq!(context.surrounding().left(), "駅で");
        context.observe("駅で", "");
        context.commit("汽車");
        assert_eq!(context.reset_to_snapshot(), None);
        assert_eq!(context.surrounding().left(), "駅で");
    }

    #[test]
    fn reset_without_permission_forgets() {
        for access in [
            A {
                focused: false,
                ..FOCUSED
            },
            A {
                selection: true,
                ..FOCUSED
            },
            A {
                sensitive: true,
                ..FOCUSED
            },
        ] {
            let mut context = context(access);
            context.observe("駅で", "");
            assert_eq!(context.reset_to_snapshot(), Some(Publication::Disable));
            assert_eq!(context.surrounding().snapshot(), None);
        }
    }

    #[test]
    fn set_access_enables_with_the_current_text() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "に乗る");
        context.commit("汽車");
        let (permission, publication) = context.set_access(A {
            focused: true,
            sensitive: false,
            selection: false,
            ai_enabled: true,
        });
        assert_eq!(
            permission,
            Permission {
                network: true,
                ai: true
            }
        );
        assert_eq!(
            publication,
            Publication::Enable {
                left: "駅で汽車",
                right: "に乗る"
            }
        );
    }

    #[test]
    fn ai_off_forgets_context_but_keeps_network() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "に");
        let (permission, publication) = context.set_access(access(true, false, false, false));
        assert!(permission.network);
        assert!(!permission.ai);
        assert_eq!(publication, Publication::Disable);
        assert_eq!(context.surrounding().left(), "");
        assert_eq!(context.surrounding().snapshot(), None);
    }

    #[test]
    fn fcitx5_stale_snapshot_keeps_local_commit() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        context.commit("汽車");
        context.observe("駅で", "");
        assert_eq!(context.surrounding().left(), "駅で汽車");
        assert_eq!(context.surrounding().snapshot(), Some("駅で"));
    }

    #[test]
    fn fcitx5_changed_snapshot_replaces_local_commit() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        context.commit("汽車");
        context.observe("駅で汽車に", "");
        assert_eq!(context.surrounding().left(), "駅で汽車に");
        assert_eq!(context.surrounding().snapshot(), Some("駅で汽車に"));
    }

    #[test]
    fn fcitx5_invalid_snapshot_forgets_only_after_observation() {
        let mut context = context(FOCUSED);
        context.commit("汽車");
        context.observe_invalid();
        assert_eq!(context.surrounding().left(), "汽車");
        context.observe("駅", "");
        context.observe_invalid();
        assert_eq!(context.surrounding().left(), "");
        assert_eq!(context.surrounding().snapshot(), None);
    }

    #[test]
    fn commit_truncates_left_to_96_chars_on_char_boundary() {
        let mut context = context(FOCUSED);
        context.observe(&chars(95, '漢'), "継続");
        context.commit("🚗🚗汽車");
        let left = context.surrounding().left();
        assert_eq!(left.chars().count(), 96);
        assert_eq!(left, chars(92, '漢') + "🚗🚗汽車");
    }

    #[test]
    fn right_context_stops_at_line_break_and_32_chars() {
        let mut context = context(FOCUSED);
        context.observe("", "駅で\r\nに乗る");
        assert_eq!(context.surrounding().right(), "駅で");
        context.observe("", "\n先頭");
        assert_eq!(context.surrounding().right(), "");
        context.observe("", "\r先頭");
        assert_eq!(context.surrounding().right(), "");
        context.observe("", &chars(33, 'あ'));
        assert_eq!(context.surrounding().right(), chars(32, 'あ'));
        context.observe("", &format!("{}{}", chars(31, 'あ'), "🚗🚗"));
        assert_eq!(context.surrounding().right(), chars(31, 'あ') + "🚗");
    }

    #[test]
    fn sensitive_field_disables_ai_and_network_and_ignores_commit() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        let (permission, publication) = context.set_access(access(true, true, false, true));
        assert!(!permission.network);
        assert!(!permission.ai);
        assert_eq!(publication, Publication::Disable);
        context.commit("汽車");
        assert_eq!(context.surrounding().left(), "");
    }

    #[test]
    fn unconsumed_key_forgets_and_disables_ai() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        context.commit("汽車");
        assert_eq!(context.forget(), Publication::Disable);
        let (permission, publication) = context.set_access(A {
            focused: false,
            sensitive: false,
            selection: false,
            ai_enabled: true,
        });
        assert!(!permission.network);
        assert_eq!(publication, Publication::Disable);
    }

    #[test]
    fn ibus_reset_restores_host_snapshot_not_local_commit() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        context.commit("汽車");
        assert_eq!(context.reset_to_snapshot(), None);
        assert_eq!(context.surrounding().left(), "駅で");
        assert_eq!(context.reset_to_snapshot(), None);
        assert_eq!(context.surrounding().left(), "駅で");
        let (_, publication) = context.set_access(A {
            focused: true,
            sensitive: false,
            selection: false,
            ai_enabled: true,
        });
        assert_eq!(
            publication,
            Publication::Enable {
                left: "駅で",
                right: ""
            }
        );
    }

    #[test]
    fn ibus_reset_without_permission_forget() {
        let mut context = context(FOCUSED);
        context.observe("駅で", "");
        context.set_access(A {
            focused: false,
            ..FOCUSED
        });
        assert_eq!(context.reset_to_snapshot(), Some(Publication::Disable));
        assert_eq!(context.surrounding().left(), "");
    }

    #[test]
    fn published_enable_follows_the_current_text() {
        let mut context = context(FOCUSED);
        assert_eq!(
            snapshot_published(&mut context),
            (String::new(), String::new())
        );
        context.observe("駅で", "");
        context.commit("汽車");
        assert_eq!(
            snapshot_published(&mut context),
            ("駅で汽車".to_owned(), String::new())
        );
        set_ai(&mut context, false);
        assert_eq!(
            snapshot_published(&mut context),
            (String::new(), String::new())
        );
    }
}
