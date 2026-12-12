//! Line-by-line port of the previous `fcitx5` and `IBus` adapters.
//!
//! Source: commit e7a920efa4f5, `addons/fcitx5/tgskk.cpp` and
//! `addons/ibus/engine.cpp`. Every method keeps the statements and the order
//! of the C++ it cites, including the old mirror-only forgets and the old
//! `tgskk_session_context` calls. Nothing here is a design decision: it is the
//! expected value the scenario tests compare the production ABI against.
//!
//! Old C++ state that the port keeps:
//!
//! - `fcitx5` `TgskkState`: `left`, `right`, `observedLeft`, `observed`,
//!   `sensitive` plus `forgetContext()` (tgskk.cpp L135–L145).
//! - `IBus` `State`: `focused`, `sensitive`, `selection`, `observed`, `left`,
//!   `right`, `snapshot` plus `forget()` (engine.cpp L85–L104).
//!
//! Line numbers refer to that commit. `main` has since rewritten these
//! adapters, so the port is frozen and the citations are not re-checked.
//!
//! Old C++ calls mapped onto fields:
//!
//! - `tgskk_session_network_allowed(session, allowed)` becomes
//!   `self.network = allowed`.
//! - `tgskk_session_context(session, left, right, 1)` becomes
//!   `self.published = Some((left, right, true))`; the `0` variant becomes
//!   `Some(("", "", false))`.
//! - `tgskk_session_free` in `IBus` `render(nullptr)` (engine.cpp L116–L132) is
//!   not modelled; the port only records the mirror forget.

/// Byte offset of the caret in `text`, or `None` when `cursor` is beyond the
/// number of Unicode scalar values.
///
/// The C++ adapters call this operation `utf8::ncharByteLength` (fcitx5) and
/// `g_utf8_offset_to_pointer` (`IBus`). Both work on characters, so the port
/// counts `char`s and refuses positions past the end.
#[must_use]
pub fn caret_offset(text: &str, cursor: usize) -> Option<usize> {
    if cursor > text.chars().count() {
        return None;
    }
    Some(
        text.char_indices()
            .nth(cursor)
            .map_or(text.len(), |(index, _)| index),
    )
}

/// `fcitx5` `TgskkEngine::suffix` (tgskk.cpp L393–L398).
///
/// `utf8::length(text) > 96 ? text.substr(utf8::ncharByteLength(..., length -
/// 96)) : text`
#[must_use]
pub fn suffix(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > 96 {
        chars[chars.len() - 96..].iter().collect()
    } else {
        text.to_owned()
    }
}

/// `fcitx5` `TgskkEngine::linePrefix` (tgskk.cpp L400–L405) and `IBus`
/// `linePrefix` (engine.cpp L77–L84).
///
/// `text.substr(0, text.find_first_of("\r\n"))`, then the first 32 characters.
#[must_use]
pub fn line_prefix(text: &str) -> String {
    let line: String = text
        .chars()
        .take_while(|c| !matches!(c, '\r' | '\n'))
        .collect();
    let chars: Vec<char> = line.chars().collect();
    if chars.len() > 32 {
        chars[..32].iter().collect()
    } else {
        line
    }
}

/// `fcitx5` `TgskkState` (tgskk.cpp L135–L145) plus the engine flags the
/// surrounding paths read.
#[allow(
    clippy::struct_excessive_bools,
    reason = "one field per piece of host state the old adapter kept"
)]
#[derive(Clone, Debug)]
pub struct CppFcitx5 {
    /// `TgskkState::left`.
    pub left: String,
    /// `TgskkState::right`.
    pub right: String,
    /// `TgskkState::observedLeft`.
    pub observed_left: String,
    /// `TgskkState::observed`.
    pub observed: bool,
    /// `TgskkState::sensitive` (set by `updateContext`, read by `render`).
    pub sensitive: bool,
    /// `ic->hasFocus()` as last seen by `updateContext`.
    pub focused: bool,
    /// `surrounding.cursor() != surrounding.anchor()` as last seen.
    pub selection: bool,
    /// Last value passed to `tgskk_session_network_allowed`.
    pub network: bool,
    /// `*config_.zenzEnabled`.
    pub zenz_enabled: bool,
    /// `(left, right, enabled)` of the last `tgskk_session_context` call.
    /// `None` means no `tgskk_session_context` call has happened yet.
    pub published: Option<(String, String, bool)>,
}

impl CppFcitx5 {
    /// `TgskkState` with `left`/`right`/`observedLeft` empty and `observed`
    /// false (tgskk.cpp L135–L145). `sensitive` starts false. `hasFocus()`
    /// is true for a focused input context; `zenzEnabled` defaults to true.
    #[must_use]
    pub fn new() -> Self {
        Self {
            left: String::new(),
            right: String::new(),
            observed_left: String::new(),
            observed: false,
            sensitive: false,
            focused: true,
            selection: false,
            network: false,
            zenz_enabled: true,
            published: None,
        }
    }

    /// `TgskkState::forgetContext` (tgskk.cpp L140–L145).
    pub fn forget_context(&mut self) {
        self.left.clear();
        self.right.clear();
        self.observed_left.clear();
        self.observed = false;
    }

    /// `TgskkEngine::updateContext` (tgskk.cpp L407–L441), called before every
    /// key (tgskk.cpp L201) and when a candidate is confirmed (tgskk.cpp L353).
    ///
    /// `valid` is `surrounding.isValid()`; `focus` is `ic->hasFocus()`.
    ///
    /// The parameters mirror `updateContext` plus the two host values it reads
    /// from the input context.
    #[allow(
        clippy::too_many_arguments,
        clippy::fn_params_excessive_bools,
        reason = "one parameter per host value the old adapter read here"
    )]
    pub fn update_context(
        &mut self,
        valid: bool,
        text: &str,
        cursor: usize,
        anchor: usize,
        focus: bool,
        sensitive: bool,
        zenz: bool,
    ) {
        // L410–L415: sensitivity from the capabilities, selection from the
        // cursor/anchor pair, `allowed` adds hasFocus().
        self.focused = focus;
        let selection = valid && cursor != anchor;
        let allowed = !sensitive && !selection && focus;
        self.sensitive = sensitive;
        self.selection = selection;
        self.zenz_enabled = zenz;
        // L416: tgskk_session_network_allowed(state->session.get(), allowed);
        self.network = allowed;
        if !allowed || !zenz {
            // L417–L421
            self.forget_context();
            // tgskk_session_context(state->session.get(), nullptr, nullptr, 0);
            self.published = Some((String::new(), String::new(), false));
            return;
        }
        if !valid && self.observed {
            // L422–L424
            self.forget_context();
        }
        if valid {
            // L425–L438
            let caret = caret_offset(text, cursor).expect("valid cursor");
            let left = suffix(&text[..caret]);
            // L429–L430: Committing inserts at the caret, so the right side stays
            // current.
            self.right = line_prefix(&text[caret..]);
            // L431–L433: Applications may acknowledge commitString after
            // subsequent keys arrive. An unchanged snapshot must not discard
            // our newer local commits.
            if !self.observed || self.observed_left != left {
                self.left = left.clone();
                self.observed_left = left;
                self.observed = true;
            }
        }
        // L439–L440
        let (left, right) = (self.left.clone(), self.right.clone());
        self.published = Some((left, right, true));
    }

    /// `TgskkEngine::render` commit path (tgskk.cpp L606–L611).
    ///
    /// `if (commit && *view->committed) { if (!state->sensitive) { state->left
    /// = suffix(state->left + view->committed); } ic->commitString(...); }`
    pub fn render_commit(&mut self, text: &str) {
        if !text.is_empty() && !self.sensitive {
            // L607–L609: state->left = suffix(state->left + view->committed);
            self.left = suffix(&format!("{}{text}", self.left));
        }
    }

    /// `TgskkEngine::clear` (tgskk.cpp L567–L579): `forgetContext()` then
    /// `tgskk_session_reset`. The old code changes no assistance state here.
    pub fn clear(&mut self) {
        // L570
        self.forget_context();
    }

    /// Unconsumed key path in `TgskkEngine::keyEvent` (tgskk.cpp L270–L274):
    /// `if (view && !view->consumed) { state->forgetContext();
    /// tgskk_session_context(session, nullptr, nullptr, 0);
    /// tgskk_session_network_allowed(session, 0); }`
    pub fn unconsumed(&mut self) {
        // L271
        self.forget_context();
        // L272
        self.published = Some((String::new(), String::new(), false));
        // L273
        self.network = false;
    }
}

impl Default for CppFcitx5 {
    fn default() -> Self {
        Self::new()
    }
}

/// `IBus` `State` (engine.cpp L85–L104) plus the resource flags the
/// surrounding paths read.
#[allow(
    clippy::struct_excessive_bools,
    reason = "one field per piece of host state the old adapter kept"
)]
#[derive(Clone, Debug)]
pub struct CppIbus {
    /// `State::left`.
    pub left: String,
    /// `State::right`.
    pub right: String,
    /// `State::snapshot`.
    pub snapshot: String,
    /// `State::observed`.
    pub observed: bool,
    /// `State::focused`.
    pub focused: bool,
    /// `State::sensitive`.
    pub sensitive: bool,
    /// `State::selection`.
    pub selection: bool,
    /// Last value passed to `tgskk_session_network_allowed`.
    pub network: bool,
    /// `resources->config.ai`.
    pub ai_enabled: bool,
    /// Whether the client reported `IBUS_CAP_SURROUNDING_TEXT`.
    pub has_surrounding_capability: bool,
    /// `(left, right, enabled)` of the last `tgskk_session_context` call.
    /// `None` means no `tgskk_session_context` call has happened yet.
    pub published: Option<(String, String, bool)>,
}

impl CppIbus {
    /// `State` as constructed by `tgskk_engine_init` (engine.cpp L429–L432):
    /// all flags false, all strings empty.
    #[must_use]
    pub fn new() -> Self {
        Self {
            left: String::new(),
            right: String::new(),
            snapshot: String::new(),
            observed: false,
            focused: false,
            sensitive: false,
            selection: false,
            network: false,
            ai_enabled: true,
            has_surrounding_capability: false,
            published: None,
        }
    }

    /// `State::forget` (engine.cpp L98–L103).
    pub fn forget(&mut self) {
        self.left.clear();
        self.right.clear();
        self.snapshot.clear();
        self.observed = false;
    }

    /// `context` (engine.cpp L215–L225), called at the start of `key`
    /// (engine.cpp L291), at the end of `surrounding` (L391), from `content`
    /// (L406) and from the `set_capabilities` lambda (L448).
    pub fn context(&mut self) {
        // L217
        let allowed = self.focused && !self.sensitive && !self.selection;
        // L218
        self.network = allowed;
        if !allowed || !self.ai_enabled {
            // L219–L222
            self.forget();
            self.published = Some((String::new(), String::new(), false));
        } else {
            // L222–L223
            let (left, right) = (self.left.clone(), self.right.clone());
            self.published = Some((left, right, true));
        }
    }

    /// `reset` (engine.cpp L203–L214).
    pub fn reset(&mut self) {
        // L205–L206: IBus deduplicates unchanged surrounding text across
        // composition resets.
        if self.focused && !self.sensitive && !self.selection && self.observed {
            // L207
            self.left = self.snapshot.clone();
        } else {
            // L209
            self.forget();
        }
        // L211–L213: render(engine, tgskk_session_reset(s.session)) draws the
        // reset view; it does not touch the mirror. The view rendering is not
        // modelled.
    }

    /// `focusIn` (engine.cpp L344–L361). The property registration and
    /// `ibus_engine_get_surrounding_text` have no mirror effect.
    pub fn focus_in(&mut self) {
        // L346–L350
        self.focused = false;
        self.forget();
        self.reset();
        self.focused = true;
        self.selection = false;
    }

    /// `focusOut` (engine.cpp L362–L366), also used for `disable`
    /// (engine.cpp L441).
    pub fn focus_out(&mut self) {
        // L363–L364
        self.focused = false;
        self.reset();
    }

    /// `surrounding` (engine.cpp L367–L392), the `set_surrounding_text`
    /// handler.
    pub fn surrounding(&mut self, text: &str, cursor: usize, anchor: usize) {
        // L370
        let count = text.chars().count();
        if cursor > count || anchor > count {
            // L371–L375
            self.forget();
            self.selection = true;
            self.context();
            return;
        }
        // L377–L379
        self.selection = cursor != anchor;
        if self.sensitive || !self.focused || self.selection {
            self.forget();
        } else {
            // L381–L389
            let caret = caret_offset(text, cursor).expect("in-range cursor");
            let left = suffix(&text[..caret]);
            // L383–L384: Committing inserts at the caret, so the right side stays
            // current.
            self.right = line_prefix(&text[caret..]);
            if !self.observed || self.snapshot != left {
                self.left = left.clone();
                self.snapshot = left;
                self.observed = true;
            }
        }
        // L391
        self.context();
    }

    /// `content` (engine.cpp L393–L407), the `set_content_type` handler.
    ///
    /// `sensitive` is the result of the old expression
    /// `purpose == IBUS_INPUT_PURPOSE_PASSWORD || purpose ==
    /// IBUS_INPUT_PURPOSE_PIN || (hints & (IBUS_INPUT_HINT_PRIVATE | (1u <<
    /// 12)))`.
    pub fn content(&mut self, sensitive: bool) {
        // L395–L405
        let was_sensitive = self.sensitive;
        self.sensitive = sensitive;
        if self.sensitive {
            self.reset();
        }
        if was_sensitive != self.sensitive {
            self.forget();
        }
        // L406
        self.context();
    }

    /// `set_capabilities` (engine.cpp L443–L450). Only the branch taken when
    /// `IBUS_CAP_SURROUNDING_TEXT` is absent touches the mirror. The
    /// capability itself is also recorded for clients that report it later.
    pub fn capabilities(&mut self, surrounding: bool) {
        self.has_surrounding_capability = surrounding;
        if !surrounding {
            // L445–L449
            self.forget();
            self.selection = false;
            self.context();
        }
    }

    /// `render` commit path (engine.cpp L133–L138).
    ///
    /// `if (*view->committed) { if (!s.sensitive) { s.left = suffix(s.left +
    /// view->committed); } ibus_engine_commit_text(...); }`
    pub fn render_commit(&mut self, text: &str) {
        if !text.is_empty() {
            // L133–L135
            if !self.sensitive {
                self.left = suffix(&format!("{}{text}", self.left));
            }
        }
    }

    /// `render(nullptr)` (engine.cpp L116–L132): log the session error, free
    /// the session, hide the UI and call `s.forget()`.
    pub fn render_null(&mut self) {
        // L130
        self.forget();
    }

    /// Unconsumed key path in `key` (engine.cpp L338–L341):
    /// `if (!consumed) { s.forget(); tgskk_session_context(s.session, nullptr,
    /// nullptr, 0); }`. The old code leaves `network_allowed` alone here.
    pub fn unconsumed(&mut self) {
        // L339–L340
        self.forget();
        self.published = Some((String::new(), String::new(), false));
    }
}

impl Default for CppIbus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
pub mod tests;
