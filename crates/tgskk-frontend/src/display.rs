//! Display state shared by every adapter: the current generation of the
//! candidate list together with the inline/list split and page position.
//!
//! `generation` is the commit token that async candidate selections carry;
//! `candidate_offset`, `selected` and `count` describe the list the host is
//! showing. Page arithmetic stays in `candidates`; the methods here only add
//! the offset split, so a page start can be expressed absolutely or relative
//! to the visible list.

use crate::candidates::{CandidateMove, candidate_page_move, candidate_page_start};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DisplayState {
    pub generation: u64,
    pub candidate_offset: usize,
    pub selected: usize,
    pub count: usize,
    pub inline_count: usize,
    pub page_size: usize,
    pub mode: u8,
}

impl DisplayState {
    /// Inline candidates plus the offset rule: the offset is the inline count
    /// exactly when a list is shown below the inline candidates.
    #[must_use]
    pub fn split(selected: usize, count: usize, inline_count: usize, page_size: usize) -> Self {
        Self {
            candidate_offset: list_offset(selected, count, inline_count),
            selected,
            count,
            inline_count,
            page_size,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn shows_list(&self) -> bool {
        self.count != 0 && self.selected >= self.inline_count
    }

    /// First candidate of the page holding `selected`, as an absolute
    /// candidate index (the same value the hosts display as the list start).
    #[must_use]
    pub fn page_start(&self) -> usize {
        candidate_page_start(self.selected, self.inline_count, self.page_size)
    }

    /// Page navigation over the whole candidate list. The result indexes the
    /// full list, not the visible window.
    #[must_use]
    pub fn page_move(&self, forward: bool, register_at_end: bool) -> CandidateMove {
        candidate_page_move(
            self.count,
            self.selected,
            self.inline_count,
            forward,
            register_at_end,
            self.page_size,
        )
    }

    /// `selected` expressed relative to the visible list (`candidate_offset`).
    #[must_use]
    pub fn relative_selected(&self) -> usize {
        self.selected.wrapping_sub(self.candidate_offset)
    }

    /// Page start relative to the visible list, for lookup-table cursors.
    #[must_use]
    pub fn relative_page_start(&self) -> usize {
        self.page_start().wrapping_sub(self.candidate_offset)
    }
}

/// Where the candidate list starts when `selected` is highlighted.
///
/// The list begins at the inline count only while a list is actually shown;
/// otherwise candidates before the inline count have no offset.
#[must_use]
pub fn list_offset(selected: usize, count: usize, inline_count: usize) -> usize {
    if count != 0 && selected >= inline_count {
        inline_count
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candidates::{CANDIDATE_PAGE_SIZE, CandidateMoveKind, candidate_page_start};

    fn reference_offset(selected: usize, count: usize, inline: usize) -> usize {
        // The previous C++ expression, verbatim.
        if count != 0 && selected >= inline {
            inline
        } else {
            0
        }
    }

    #[test]
    fn offset_matches_the_cpp_expression() {
        for inline in [0, 1, 4, 7] {
            for count in [0, 1, 3, 14] {
                for selected in [0, 1, 3, 4, 6, 13, 14, 1000] {
                    assert_eq!(
                        list_offset(selected, count, inline),
                        reference_offset(selected, count, inline),
                        "selected={selected} count={count} inline={inline}"
                    );
                }
            }
        }
        assert_eq!(list_offset(0, 0, 4), 0);
        assert_eq!(list_offset(4, 14, 4), 4);
        assert_eq!(list_offset(3, 14, 4), 0);
        assert_eq!(list_offset(0, 14, 0), 0, "no inline candidates");
    }

    #[test]
    fn split_fills_the_list_fields() {
        let state = DisplayState::split(6, 14, 4, CANDIDATE_PAGE_SIZE);
        assert_eq!(state.candidate_offset, 4);
        assert_eq!(state.selected, 6);
        assert_eq!(state.count, 14);
        assert_eq!(state.inline_count, 4);
        assert_eq!(state.page_size, 7);
        assert_eq!(state.generation, 0);
        assert_eq!(state.mode, 0);
        assert!(state.shows_list());
        assert!(!DisplayState::split(2, 14, 4, CANDIDATE_PAGE_SIZE).shows_list());
        assert!(!DisplayState::split(0, 0, 4, CANDIDATE_PAGE_SIZE).shows_list());
    }

    #[test]
    fn page_start_matches_the_candidate_helper() {
        for count in [0, 1, 3, 14, 25] {
            for selected in [0, 3, 4, 6, 7, 10, 11, 13, 24] {
                for inline in [0, 4] {
                    let state = DisplayState::split(selected, count, inline, CANDIDATE_PAGE_SIZE);
                    assert_eq!(
                        state.page_start(),
                        candidate_page_start(selected, inline, CANDIDATE_PAGE_SIZE)
                    );
                    assert_eq!(
                        state.relative_selected(),
                        selected.saturating_sub(state.candidate_offset)
                    );
                    assert_eq!(
                        state.relative_page_start(),
                        state.page_start().saturating_sub(state.candidate_offset)
                    );
                    for forward in [false, true] {
                        for register in [false, true] {
                            assert_eq!(
                                state.page_move(forward, register),
                                crate::candidates::candidate_page_move(
                                    count,
                                    selected,
                                    inline,
                                    forward,
                                    register,
                                    CANDIDATE_PAGE_SIZE
                                )
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn page_navigation_from_the_list_matches_broker_values() {
        // The broker reports start absolutely and selected relative to it.
        let state = DisplayState::split(11, 14, 4, CANDIDATE_PAGE_SIZE);
        assert_eq!(state.page_start(), 11);
        assert_eq!(state.relative_selected(), 7);
        assert_eq!(state.relative_page_start(), 7);
        assert_eq!(
            state.page_move(true, true),
            CandidateMove {
                kind: CandidateMoveKind::Register,
                index: 13
            }
        );
        assert_eq!(
            state.page_move(false, false),
            CandidateMove {
                kind: CandidateMoveKind::Choose,
                index: 4
            }
        );
        let single = DisplayState::split(5, 14, 0, CANDIDATE_PAGE_SIZE);
        assert_eq!(
            single.page_move(false, false),
            CandidateMove {
                kind: CandidateMoveKind::ReturnToReading,
                index: 0
            }
        );
    }

    #[test]
    fn generation_is_carried_by_the_state() {
        let mut state = DisplayState::split(0, 0, 4, CANDIDATE_PAGE_SIZE);
        assert_eq!(state.generation, 0);
        state.generation = state.generation.wrapping_add(1);
        state.mode = 4;
        assert_eq!(state.generation, 1);
        assert_eq!(state.mode, 4);
        assert_eq!(u64::MAX.wrapping_add(1), 0, "wraps like the C++ counter");
    }

    #[test]
    fn extreme_values_do_not_panic() {
        let state = DisplayState::split(usize::MAX, usize::MAX, 4, CANDIDATE_PAGE_SIZE);
        assert_eq!(state.candidate_offset, 4);
        let _ = state.page_start();
        let _ = state.page_move(true, true);
        let _ = state.relative_page_start();
        let empty = DisplayState::split(usize::MAX, 0, 4, 0);
        assert_eq!(empty.candidate_offset, 0);
        assert_eq!(empty.page_start(), 0);
    }
}
