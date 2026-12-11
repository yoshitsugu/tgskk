//! Candidate paging for the inline/list split and page navigation.
//!
//! The first `inline_count` candidates are shown inline; the rest are shown in
//! pages of `page_size`. All arithmetic reproduces the previous C++ unsigned
//! arithmetic, so wrapping is intended and must not panic in debug builds.

use crate::display::display_state;

pub const CANDIDATE_PAGE_SIZE: usize = 7;
pub const DEFAULT_INLINE_CANDIDATES: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CandidateMoveKind {
    Stay,
    Choose,
    Register,
    ReturnToReading,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CandidateMove {
    pub kind: CandidateMoveKind,
    pub index: usize,
}

const STAY: CandidateMoveKind = CandidateMoveKind::Stay;

/// First candidate of the page containing `selected`.
///
/// Zero for inline candidates and when `page_size` is 0 (no page can be
/// formed). The subtraction wraps when `selected < inline_count`, which is
/// handled by the first branch.
#[must_use]
pub fn candidate_page_start(selected: usize, inline_count: usize, page_size: usize) -> usize {
    if selected < inline_count || page_size == 0 {
        return 0;
    }
    let page = (selected.wrapping_sub(inline_count) / page_size).wrapping_mul(page_size);
    inline_count.wrapping_add(page)
}

/// Move through the candidate list for Page Up/Down, Space and x.
///
/// Forward from an inline candidate chooses the last inline candidate, and
/// forward past the last page either stays or, with `register_at_end`,
/// registers the last candidate. Backward from the first list page returns to
/// the last inline candidate, or to the reading when no candidate is inline.
#[must_use]
pub fn candidate_page_move(
    count: usize,
    selected: usize,
    inline_count: usize,
    forward: bool,
    register_at_end: bool,
    page_size: usize,
) -> CandidateMove {
    if count == 0 || selected >= count || page_size == 0 {
        return CandidateMove {
            kind: STAY,
            index: selected,
        };
    }
    if selected < inline_count {
        return if forward {
            CandidateMove {
                kind: CandidateMoveKind::Choose,
                index: inline_count.min(count - 1),
            }
        } else {
            CandidateMove {
                kind: STAY,
                index: selected,
            }
        };
    }
    let start = candidate_page_start(selected, inline_count, page_size);
    if forward {
        if count.wrapping_sub(start) <= page_size {
            return if register_at_end {
                CandidateMove {
                    kind: CandidateMoveKind::Register,
                    index: count - 1,
                }
            } else {
                CandidateMove {
                    kind: STAY,
                    index: selected,
                }
            };
        }
        return CandidateMove {
            kind: CandidateMoveKind::Choose,
            index: start.wrapping_add(page_size),
        };
    }
    if start > inline_count {
        return CandidateMove {
            kind: CandidateMoveKind::Choose,
            index: start.wrapping_sub(page_size),
        };
    }
    if inline_count != 0 {
        return CandidateMove {
            kind: CandidateMoveKind::Choose,
            index: inline_count - 1,
        };
    }
    CandidateMove {
        kind: CandidateMoveKind::ReturnToReading,
        index: 0,
    }
}

/// Adjacent candidate for the arrow keys; stays at the list edges.
#[must_use]
pub fn candidate_step(count: usize, selected: usize, forward: bool) -> usize {
    if count == 0 || selected >= count {
        return 0;
    }
    if forward {
        selected.wrapping_add(1).min(count - 1)
    } else if selected == 0 {
        0
    } else {
        selected.wrapping_sub(1)
    }
}

/// What a key does while a candidate is selected, for hosts that show the
/// first `inline_count` candidates inline and the rest in a list (`IBus` and
/// Windows). `fcitx5` pages its own candidate list and does not use this.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CandidateKey {
    /// Not a candidate key here; the session handles it.
    Session,
    /// Page Up/Down, Space, x, the arrows, or a number past the last candidate.
    Move(CandidateMove),
    /// A number key on the visible list selects this candidate.
    Select(usize),
}

const KEY_SPACE: u32 = 0x20;
const KEY_X: u32 = 0x78;
const KEY_1: u32 = 0x31;
const KEY_UP: u32 = 0xff52;
const KEY_DOWN: u32 = 0xff54;
const KEY_PAGE_UP: u32 = 0xff55;
const KEY_PAGE_DOWN: u32 = 0xff56;

/// Decides an unmodified key (X11 keysym) while candidate `selected` of
/// `count` is chosen. Page Up/Down page from anywhere; Space and x page and
/// the numbers 1 to `page_size` select only while the list is visible, as
/// [`display_state`] decides it; the arrows step.
#[must_use]
pub fn candidate_key(
    count: usize,
    selected: usize,
    inline_count: usize,
    symbol: u32,
    page_size: usize,
) -> CandidateKey {
    if count == 0 {
        return CandidateKey::Session;
    }
    let display = display_state(true, count, selected, inline_count, page_size);
    let list = display.visible;
    let page = |forward, register_at_end| {
        CandidateKey::Move(candidate_page_move(
            count,
            selected,
            inline_count,
            forward,
            register_at_end,
            page_size,
        ))
    };
    match symbol {
        KEY_PAGE_DOWN => page(true, false),
        KEY_PAGE_UP => page(false, false),
        KEY_SPACE if list => page(true, true),
        KEY_X if list => page(false, false),
        KEY_UP | KEY_DOWN => CandidateKey::Move(CandidateMove {
            kind: CandidateMoveKind::Choose,
            index: candidate_step(count, selected, symbol == KEY_DOWN),
        }),
        _ if list && symbol >= KEY_1 && ((symbol - KEY_1) as usize) < page_size => {
            let index = candidate_page_start(selected, inline_count, page_size)
                .wrapping_add((symbol - KEY_1) as usize);
            if index < count {
                CandidateKey::Select(index)
            } else {
                CandidateKey::Move(CandidateMove {
                    kind: STAY,
                    index: selected,
                })
            }
        }
        _ => CandidateKey::Session,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CandidateMoveKind::{Choose, Register, ReturnToReading};

    const PAGE: usize = CANDIDATE_PAGE_SIZE;

    fn page(selected: usize, inline_count: usize) -> usize {
        candidate_page_start(selected, inline_count, PAGE)
    }

    fn check_move(
        count: usize,
        selected: usize,
        inline_count: usize,
        forward: bool,
        register_at_end: bool,
        kind: CandidateMoveKind,
        index: usize,
    ) {
        let result = candidate_page_move(
            count,
            selected,
            inline_count,
            forward,
            register_at_end,
            PAGE,
        );
        assert_eq!(
            (result.kind, result.index),
            (kind, index),
            "count={count} selected={selected} inline={inline_count} \
             forward={forward} register={register_at_end}"
        );
    }

    /// The registration flag only matters past the final page.
    fn check_move_ignoring_register(
        count: usize,
        selected: usize,
        inline_count: usize,
        forward: bool,
        kind: CandidateMoveKind,
        index: usize,
    ) {
        check_move(count, selected, inline_count, forward, false, kind, index);
        check_move(count, selected, inline_count, forward, true, kind, index);
    }

    /// Cases ported verbatim from the removed `addons/common/tests/candidates.cpp`.
    #[test]
    fn cpp_navigation_cases() {
        check_move(14, 0, 4, true, false, Choose, 4);
        check_move(14, 3, 4, false, false, STAY, 3);
        check_move(3, 0, 4, true, false, Choose, 2);
        check_move(14, 4, 4, true, false, Choose, 11);
        check_move(14, 10, 4, true, true, Choose, 11);
        check_move(14, 11, 4, true, false, STAY, 11);
        check_move(14, 11, 4, true, true, Register, 13);
        check_move(14, 13, 4, false, false, Choose, 4);
        check_move(14, 6, 4, false, false, Choose, 3);
        check_move(14, 0, 0, false, false, ReturnToReading, 0);
        check_move(14, 0, 0, true, false, Choose, 7);
        check_move(14, 7, 0, true, false, STAY, 7);
        check_move(14, 7, 0, true, true, Register, 13);
        check_move(0, 0, 4, true, true, STAY, 0);
        let largest = usize::MAX;
        // count - start == 7 == page_size is the final page, so registration
        // applies (the previous test only checked it without registration).
        check_move(largest, largest - 1, 4, true, false, STAY, largest - 1);
        check_move(largest, largest - 1, 4, true, true, Register, largest - 1);
        // The page start near usize::MAX cannot be aligned to page_size from
        // inline_count, so a backward move lands on the wrapped page start.
        // Derived from the page formula so the case also holds on 32-bit.
        let start = ((largest - 1 - 4) / PAGE) * PAGE + 4;
        assert_eq!(candidate_page_start(largest - 1, 4, PAGE), start);
        check_move_ignoring_register(largest, largest - 1, 4, false, Choose, start - PAGE);

        assert_eq!(page(13, 4), 11);
        assert_eq!(page(10, 4), 4);
        assert_eq!(candidate_step(14, 13, true), 13);
        assert_eq!(candidate_step(14, 0, false), 0);
        assert_eq!(candidate_step(14, 4, false), 3);
    }

    #[test]
    fn page_start_hits_page_boundaries() {
        // Candidates before the end of a page keep that page's start.
        assert_eq!(page(4, 4), 4);
        assert_eq!(page(10, 4), 4);
        assert_eq!(page(11, 4), 11);
        assert_eq!(page(17, 4), 11);
        assert_eq!(page(18, 4), 18);
        assert_eq!(page(3, 4), 0);
        assert_eq!(page(0, 0), 0);
        assert_eq!(page(6, 0), 0);
        assert_eq!(page(7, 0), 7);
        assert_eq!(candidate_page_start(13, 4, 5), 9);
        assert_eq!(candidate_page_start(10, 4, 3), 10);
        assert_eq!(candidate_page_start(usize::MAX, 0, PAGE), usize::MAX - 1);
    }

    #[test]
    fn page_size_zero_never_moves() {
        for count in [0, 1, 14] {
            for selected in [0, 3, 13] {
                for inline_count in [0, 4] {
                    for forward in [false, true] {
                        for register_at_end in [false, true] {
                            let result = candidate_page_move(
                                count,
                                selected,
                                inline_count,
                                forward,
                                register_at_end,
                                0,
                            );
                            assert_eq!(
                                result,
                                CandidateMove {
                                    kind: STAY,
                                    index: selected
                                }
                            );
                        }
                    }
                }
            }
        }
        assert_eq!(candidate_page_start(13, 4, 0), 0);
    }

    #[test]
    fn empty_list_and_out_of_range_selection_stay() {
        for (count, selected) in [(0, 0), (3, 3), (3, 4), (3, usize::MAX)] {
            for forward in [false, true] {
                for register_at_end in [false, true] {
                    assert_eq!(
                        candidate_page_move(count, selected, 4, forward, register_at_end, PAGE),
                        CandidateMove {
                            kind: STAY,
                            index: selected
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn inline_candidates_move_forward_and_stay_back() {
        // Single inline candidate: forward from inline picks the same index.
        check_move_ignoring_register(1, 0, 4, true, Choose, 0);
        check_move(1, 0, 0, true, false, STAY, 0);
        check_move(1, 0, 0, true, true, Register, 0);
        check_move_ignoring_register(14, 8, 8, false, Choose, 7);
        check_move(14, 8, 8, true, false, STAY, 8);
        check_move(14, 8, 8, true, true, Register, 13);
        // inline_count beyond count: forward clamps to the last candidate.
        check_move_ignoring_register(3, 2, 10, true, Choose, 2);
        check_move_ignoring_register(14, 5, 100, false, STAY, 5);
        check_move_ignoring_register(14, 5, usize::MAX, false, STAY, 5);
        check_move_ignoring_register(14, 5, usize::MAX, true, Choose, 13);
    }

    #[test]
    fn list_edges_and_last_page() {
        // First list page backwards returns to the last inline candidate.
        check_move_ignoring_register(14, 4, 4, false, Choose, 3);
        check_move_ignoring_register(14, 7, 4, false, Choose, 3);
        check_move_ignoring_register(14, 11, 4, false, Choose, 4);
        check_move_ignoring_register(14, 7, 0, false, Choose, 0);
        // With no inline candidates every page returns to reading.
        check_move_ignoring_register(14, 3, 0, false, ReturnToReading, 0);
        // Last page: forward stays, or registers from its last candidate.
        check_move(14, 11, 4, true, false, STAY, 11);
        check_move(14, 12, 4, true, false, STAY, 12);
        check_move(14, 13, 4, true, false, STAY, 13);
        check_move(14, 12, 4, true, true, Register, 13);
        check_move(14, 13, 4, true, true, Register, 13);
        check_move(14, 7, 0, true, true, Register, 13);
        // Non-default inline count keeps its own first page.
        check_move_ignoring_register(14, 8, 1, false, Choose, 1);
        check_move(14, 8, 1, true, false, STAY, 8);
        // The single page is also the final page.
        check_move(14, 8, 1, true, true, Register, 13);
        check_move_ignoring_register(14, 8, 7, false, Choose, 6);
        // count - start == page_size: the second page is also the final page.
        check_move(14, 8, 7, true, false, STAY, 8);
        check_move(14, 8, 7, true, true, Register, 13);
    }

    #[test]
    fn extreme_selection_does_not_overflow() {
        let largest = usize::MAX;
        check_move_ignoring_register(largest, largest, 4, true, STAY, largest);
        check_move_ignoring_register(largest, largest, 4, false, STAY, largest);
        check_move_ignoring_register(14, largest, 4, true, STAY, largest);
        check_move_ignoring_register(largest, largest, 0, false, STAY, largest);
        let start = (largest - 1 - 4) / PAGE * PAGE + 4;
        assert_eq!(candidate_page_start(largest - 1, 4, PAGE), start);
        // usize::MAX is below the (wrapped) boundary largest - 1, so on every
        // pointer width it belongs to the same last page as largest - 1.
        assert_eq!(candidate_page_start(largest, 4, PAGE), start);
        assert_eq!(candidate_page_start(usize::MAX, 0, 1), usize::MAX);
        assert_eq!(candidate_page_start(usize::MAX, 0, usize::MAX), usize::MAX);
        assert_eq!(
            candidate_step(largest, largest, true),
            0,
            "unused, but no panic"
        );
        assert_eq!(candidate_step(largest, largest - 1, true), largest - 1);
    }

    #[test]
    fn step_covers_list_edges() {
        assert_eq!(candidate_step(14, 0, true), 1);
        assert_eq!(candidate_step(14, 3, true), 4);
        assert_eq!(candidate_step(14, 4, true), 5);
        assert_eq!(candidate_step(14, 12, true), 13);
        assert_eq!(candidate_step(14, 13, true), 13);
        assert_eq!(candidate_step(14, 13, false), 12);
        assert_eq!(candidate_step(14, 1, false), 0);
        assert_eq!(candidate_step(14, 0, false), 0);
        assert_eq!(candidate_step(1, 0, true), 0);
        assert_eq!(candidate_step(0, 0, true), 0);
        assert_eq!(candidate_step(0, 0, false), 0);
        assert_eq!(candidate_step(14, 14, true), 0);
        assert_eq!(candidate_step(14, 14, false), 0);
        let largest = usize::MAX;
        assert_eq!(candidate_step(largest, largest - 2, true), largest - 1);
    }

    #[test]
    fn constants_match_the_previous_cpp_headers() {
        assert_eq!(CANDIDATE_PAGE_SIZE, 7);
        assert_eq!(DEFAULT_INLINE_CANDIDATES, 4);
    }

    /// The key dispatch of the Windows `keyView` before this change. It calls
    /// the same paging functions, so it checks only which key leads where;
    /// the paging itself is checked by `check_move`. `None` is a key passed to
    /// the session.
    fn windows_key(
        count: usize,
        selected: usize,
        inline: usize,
        symbol: u32,
    ) -> Option<CandidateKey> {
        let list = selected >= inline;
        if symbol == KEY_PAGE_UP
            || symbol == KEY_PAGE_DOWN
            || (list && (symbol == KEY_SPACE || symbol == KEY_X))
        {
            return Some(CandidateKey::Move(candidate_page_move(
                count,
                selected,
                inline,
                symbol == KEY_SPACE || symbol == KEY_PAGE_DOWN,
                symbol == KEY_SPACE,
                PAGE,
            )));
        }
        if symbol == KEY_UP || symbol == KEY_DOWN {
            return Some(CandidateKey::Move(CandidateMove {
                kind: Choose,
                index: candidate_step(count, selected, symbol == KEY_DOWN),
            }));
        }
        if list && symbol >= KEY_1 && symbol < KEY_1 + u32::try_from(PAGE).unwrap() {
            let index = page(selected, inline) + (symbol - KEY_1) as usize;
            return Some(if index < count {
                CandidateKey::Select(index)
            } else {
                CandidateKey::Move(CandidateMove {
                    kind: STAY,
                    index: selected,
                })
            });
        }
        None
    }

    #[test]
    fn candidate_keys_match_the_previous_windows_decision() {
        let symbols = [
            KEY_SPACE,
            KEY_X,
            KEY_UP,
            KEY_DOWN,
            KEY_PAGE_UP,
            KEY_PAGE_DOWN,
            0x30,
            0x31,
            0x37,
            0x38,
            0x39,
            0x61,
            0xff0d,
        ];
        for count in 1..=16 {
            for inline in 0..=5 {
                for selected in 0..count {
                    for symbol in symbols {
                        let expected = windows_key(count, selected, inline, symbol)
                            .unwrap_or(CandidateKey::Session);
                        assert_eq!(
                            candidate_key(count, selected, inline, symbol, PAGE),
                            expected,
                            "count={count} selected={selected} inline={inline} symbol={symbol:#x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn candidate_keys_page_select_and_pass_through() {
        // Inline: Space and numbers belong to the session; Page Up stays.
        assert_eq!(
            candidate_key(14, 1, 4, KEY_SPACE, PAGE),
            CandidateKey::Session
        );
        assert_eq!(candidate_key(14, 1, 4, KEY_1, PAGE), CandidateKey::Session);
        assert_eq!(
            candidate_key(14, 1, 4, KEY_PAGE_UP, PAGE),
            CandidateKey::Move(CandidateMove {
                kind: STAY,
                index: 1
            })
        );
        // List: Space past the last page registers, numbers select on the page.
        assert_eq!(
            candidate_key(14, 11, 4, KEY_SPACE, PAGE),
            CandidateKey::Move(CandidateMove {
                kind: Register,
                index: 13
            })
        );
        assert_eq!(
            candidate_key(14, 11, 4, KEY_1 + 2, PAGE),
            CandidateKey::Select(13)
        );
        assert_eq!(
            candidate_key(14, 11, 4, KEY_1 + 3, PAGE),
            CandidateKey::Move(CandidateMove {
                kind: STAY,
                index: 11
            })
        );
        assert_eq!(
            candidate_key(14, 4, 4, KEY_X, PAGE),
            CandidateKey::Move(CandidateMove {
                kind: Choose,
                index: 3
            })
        );
        assert_eq!(
            candidate_key(14, 0, 0, KEY_X, PAGE),
            CandidateKey::Move(CandidateMove {
                kind: ReturnToReading,
                index: 0
            })
        );
        assert_eq!(
            candidate_key(0, 0, 4, KEY_PAGE_DOWN, PAGE),
            CandidateKey::Session
        );
        assert_eq!(candidate_key(14, 11, 4, KEY_1, 0), CandidateKey::Session);
    }
}
