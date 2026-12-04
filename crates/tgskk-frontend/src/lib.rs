//! Host-independent frontend policy for the IME adapters.
//!
//! C++ adapters keep only IME/OS glue; the decisions in this crate are pure
//! functions over plain values. Nothing here touches FFI, threads or OS APIs,
//! and the results must match the previous C++ implementation exactly,
//! including unsigned wraparound semantics at the extreme values of `usize`.

pub mod candidates;
pub mod mode_colors;

pub use candidates::{
    CANDIDATE_PAGE_SIZE, CandidateMove, CandidateMoveKind, DEFAULT_INLINE_CANDIDATES,
    candidate_page_move, candidate_page_start, candidate_step,
};
pub use mode_colors::{ModeColors, mode_colors};
