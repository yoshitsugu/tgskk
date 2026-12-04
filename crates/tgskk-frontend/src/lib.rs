//! Host-independent frontend policy for the IME adapters.
//!
//! C++ adapters keep only IME/OS glue; the decisions in this crate are pure
//! functions over plain values. Nothing here touches FFI, threads or OS APIs,
//! and the results must match the previous C++ implementation exactly,
//! including unsigned wraparound semantics at the extreme values of `usize`.

pub mod candidates;
pub mod display;
pub mod mode_colors;
pub mod surrounding;

pub use candidates::{
    CANDIDATE_PAGE_SIZE, CandidateMove, CandidateMoveKind, DEFAULT_INLINE_CANDIDATES,
    candidate_page_move, candidate_page_start, candidate_step,
};
pub use display::{DisplayState, list_offset};
pub use mode_colors::{ModeColors, mode_colors};
pub use surrounding::{
    Adopted, MAX_LEFT_CHARS, MAX_RIGHT_CHARS, Surrounding, adopt_surrounding, network_allowed,
    rollback_to_snapshot, truncate_left, truncate_right_line,
};
