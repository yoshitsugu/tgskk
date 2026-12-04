//! Where the candidate list is shown and which candidate it starts at.
//!
//! The first `inline_count` candidates are inline; the visible list starts at
//! `inline_count` and continues through the rest. `inline_count == 0` is a
//! valid setting that shows the whole list from the first candidate, never a
//! sentinel for "unset".

use crate::candidates::candidate_page_start;

/// The list position the previous adapters computed by hand.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DisplayState {
    /// The list is shown instead of only inline candidates.
    pub visible: bool,
    /// First candidate index in the list (0 while inline).
    pub offset: usize,
    /// `selected` relative to `offset`, as the list cursor.
    pub cursor: usize,
    /// First candidate index of the page containing `selected`.
    pub page_start: usize,
}

/// Compute the display position for the current candidate selection.
#[must_use]
pub fn display_state(
    selecting: bool,
    count: usize,
    selected: usize,
    inline_count: usize,
    page_size: usize,
) -> DisplayState {
    let visible = selecting && count != 0 && selected >= inline_count;
    let offset = if visible { inline_count } else { 0 };
    DisplayState {
        visible,
        offset,
        cursor: selected.wrapping_sub(offset),
        page_start: candidate_page_start(selected, offset, page_size),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: usize = 7;

    /// The `fcitx5` `render()` and `IBus` `render()` arithmetic before this change,
    /// kept as an independent reference (not shared code).
    struct CppRender {
        show_candidates: bool,
        offset: usize,
        cursor: usize,
        /// Value passed to `fcitx5` `setPage(cursor / selectionKeys_.size())`.
        page: usize,
        /// Value passed to `IBus` `candidatePageStart(selected, offset)`.
        ibus_page_start: usize,
    }

    fn cpp_render(
        selecting: bool,
        count: usize,
        selected: usize,
        inline: usize,
        page_size: usize,
    ) -> CppRender {
        let show_candidates = selecting && count != 0 && selected >= inline;
        let offset = if show_candidates { inline } else { 0 };
        let cursor = selected.wrapping_sub(offset);
        CppRender {
            show_candidates,
            offset,
            cursor,
            page: cursor / PAGE,
            ibus_page_start: tgskk_cpp_page_start(selected, offset, page_size),
        }
    }

    /// `IBus` `candidatePageStart` before Phase 1, reproduced here. The first
    /// list page starts at the inline count, which is 0 without inline
    /// candidates.
    fn tgskk_cpp_page_start(selected: usize, offset: usize, page_size: usize) -> usize {
        if selected < offset || page_size == 0 {
            return 0;
        }
        let page = (selected - offset) / page_size;
        offset + page * page_size
    }

    #[test]
    fn hidden_list_has_zero_offset() {
        for (count, selected, inline) in [(0, 0, 4), (14, 0, 4), (14, 3, 4), (14, 4, 7)] {
            let state = display_state(true, count, selected, inline, PAGE);
            assert!(
                !state.visible || selected >= inline,
                "count={count} selected={selected} inline={inline}"
            );
            if !state.visible {
                assert_eq!(state.offset, 0);
                assert_eq!(state.page_start, 0);
                assert_eq!(state.cursor, selected);
            }
        }
        let state = display_state(false, 14, 10, 4, PAGE);
        assert!(!state.visible);
        assert_eq!(state.offset, 0);
    }

    #[test]
    fn zero_inline_candidates_show_the_list_from_the_first_candidate() {
        assert_eq!(
            display_state(true, 14, 0, 0, PAGE),
            DisplayState {
                visible: true,
                offset: 0,
                cursor: 0,
                page_start: 0,
            }
        );
        assert_eq!(
            display_state(true, 14, 7, 0, PAGE),
            DisplayState {
                visible: true,
                offset: 0,
                cursor: 7,
                page_start: 7,
            }
        );
    }

    #[test]
    fn visible_list_starts_after_inline_candidates() {
        assert_eq!(
            display_state(true, 14, 4, 4, PAGE),
            DisplayState {
                visible: true,
                offset: 4,
                cursor: 0,
                page_start: 4,
            }
        );
        assert_eq!(
            display_state(true, 14, 11, 4, PAGE),
            DisplayState {
                visible: true,
                offset: 4,
                cursor: 7,
                page_start: 11,
            }
        );
        assert_eq!(display_state(true, 3, 2, 0, 7).page_start, 0);
    }

    #[test]
    fn zero_page_size_has_zero_page_start() {
        assert_eq!(
            display_state(true, 14, 10, 4, 0),
            DisplayState {
                visible: true,
                offset: 4,
                cursor: 6,
                page_start: 0,
            }
        );
    }

    #[test]
    fn display_state_matches_previous_adapters_on_grid() {
        let mut cases = 0;
        for selecting in [false, true] {
            for count in 0..=20 {
                for selected in 0..=21 {
                    for inline in [0, 1, 4, 7, 20] {
                        for page in [0, 1, 7] {
                            let state = display_state(selecting, count, selected, inline, page);
                            let reference = cpp_render(selecting, count, selected, inline, page);
                            let label = format!(
                                "selecting={selecting} count={count} selected={selected} \
                                 inline={inline} page={page}"
                            );
                            assert_eq!(state.visible, reference.show_candidates, "{label}");
                            assert_eq!(state.offset, reference.offset, "{label}");
                            // Both adapters only build the list for a visible
                            // list. Paging starts at the inline count, so only
                            // candidates inside the list reach it.
                            if reference.show_candidates {
                                assert_eq!(state.cursor, reference.cursor, "{label}");
                            }
                            if reference.show_candidates && selected >= inline && selected < count {
                                assert_eq!(state.page_start, reference.ibus_page_start, "{label}");
                            }
                            if reference.show_candidates
                                && selected >= inline
                                && selected < count
                                && page == PAGE
                            {
                                // fcitx5 paged by the list page size, which is
                                // the same 7 here.
                                assert_eq!(
                                    (reference.ibus_page_start - state.offset) / PAGE,
                                    reference.page,
                                    "{label}"
                                );
                            }
                            cases += 1;
                        }
                    }
                }
            }
        }
        assert!(cases > 9000, "grid covered {cases} cases");
    }
}
