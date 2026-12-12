//! C ABI for the host-independent candidate paging and mode colors.
//!
//! These functions take no handle, allocate nothing and keep no state, so any
//! thread may call them. The values and edge cases are defined and tested in
//! `tgskk-frontend`; this module only converts them at the boundary.

use std::ffi::c_char;

use tgskk_frontend::{
    CandidateKey, CandidateMove, CandidateMoveKind, ModeColors, candidate_key, candidate_page_move,
    candidate_page_start, candidate_step, mode_colors,
};

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TgskkCandidateMove {
    kind: u8,
    index: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TgskkModeColors {
    background: u32,
    foreground: u32,
    border: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TgskkDisplayState {
    pub visible: u8,
    pub offset: usize,
    pub cursor: usize,
    pub page_start: usize,
}

fn kind_code(kind: CandidateMoveKind) -> u8 {
    match kind {
        CandidateMoveKind::Stay => 0,
        CandidateMoveKind::Choose => 1,
        CandidateMoveKind::Register => 2,
        CandidateMoveKind::ReturnToReading => 3,
    }
}

/// `TGSKK_CANDIDATE_SELECT` and `TGSKK_CANDIDATE_SESSION`, returned only by
/// `tgskk_candidate_key`.
const SELECT: u8 = 4;
const SESSION: u8 = 5;

impl From<CandidateMove> for TgskkCandidateMove {
    fn from(result: CandidateMove) -> Self {
        Self {
            kind: kind_code(result.kind),
            index: result.index,
        }
    }
}

impl From<ModeColors> for TgskkModeColors {
    fn from(colors: ModeColors) -> Self {
        Self {
            background: colors.background,
            foreground: colors.foreground,
            border: colors.border,
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_candidate_page_start(
    selected: usize,
    inline_count: usize,
    page_size: usize,
) -> usize {
    candidate_page_start(selected, inline_count, page_size)
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_candidate_page_move(
    count: usize,
    selected: usize,
    inline_count: usize,
    forward: u8,
    register_at_end: u8,
    page_size: usize,
) -> TgskkCandidateMove {
    candidate_page_move(
        count,
        selected,
        inline_count,
        forward != 0,
        register_at_end != 0,
        page_size,
    )
    .into()
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_candidate_key(
    count: usize,
    selected: usize,
    inline_count: usize,
    symbol: u32,
    page_size: usize,
) -> TgskkCandidateMove {
    match candidate_key(count, selected, inline_count, symbol, page_size) {
        CandidateKey::Session => TgskkCandidateMove {
            kind: SESSION,
            index: selected,
        },
        CandidateKey::Move(result) => result.into(),
        CandidateKey::Select(index) => TgskkCandidateMove {
            kind: SELECT,
            index,
        },
    }
}

#[unsafe(no_mangle)]
extern "C" fn tgskk_candidate_step(count: usize, selected: usize, forward: u8) -> usize {
    candidate_step(count, selected, forward != 0)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_mode_colors(label: *const c_char, length: usize) -> TgskkModeColors {
    let label = if label.is_null() {
        // A NULL label is the default colors even if length is non-zero.
        None
    } else {
        // SAFETY: the header requires `label` to point to `length` readable
        // bytes for the duration of the call; the slice is only compared and
        // never outlives this call.
        Some(unsafe { std::slice::from_raw_parts(label.cast::<u8>(), length) })
    };
    mode_colors(label.unwrap_or_default()).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use tgskk_frontend::{CANDIDATE_PAGE_SIZE, DEFAULT_INLINE_CANDIDATES};

    /// The C++ adapters use the enumerators of the headers in include/ as
    /// compile-time constants; a value change in either language must fail
    /// in a test that compares them.
    fn header_value_in(file: &str, name: &str) -> i64 {
        let path = format!("{}/include/{file}", env!("CARGO_MANIFEST_DIR"));
        let header = std::fs::read_to_string(path).unwrap();
        let prefix = format!("{name} = ");
        let line = header
            .lines()
            .find(|line| line.trim_start().starts_with(&prefix))
            .unwrap_or_else(|| panic!("{name} is missing from {file}"));
        line[line.find('=').unwrap() + 1..]
            .trim()
            .trim_end_matches(',')
            .parse()
            .unwrap()
    }

    fn header_value(name: &str) -> i64 {
        header_value_in("tgskk.h", name)
    }

    #[test]
    fn header_constants_match_rust() {
        assert_eq!(
            header_value("TGSKK_CANDIDATE_PAGE_SIZE"),
            i64::try_from(CANDIDATE_PAGE_SIZE).unwrap()
        );
        assert_eq!(
            header_value("TGSKK_DEFAULT_INLINE_CANDIDATES"),
            i64::try_from(DEFAULT_INLINE_CANDIDATES).unwrap()
        );
        for (name, kind) in [
            ("TGSKK_CANDIDATE_STAY", CandidateMoveKind::Stay),
            ("TGSKK_CANDIDATE_CHOOSE", CandidateMoveKind::Choose),
            ("TGSKK_CANDIDATE_REGISTER", CandidateMoveKind::Register),
            (
                "TGSKK_CANDIDATE_RETURN_TO_READING",
                CandidateMoveKind::ReturnToReading,
            ),
        ] {
            assert_eq!(header_value(name), i64::from(kind_code(kind)), "{name}");
        }
        assert_eq!(header_value("TGSKK_CANDIDATE_SELECT"), i64::from(SELECT));
        assert_eq!(header_value("TGSKK_CANDIDATE_SESSION"), i64::from(SESSION));
    }

    #[test]
    fn snapshot_flags_match_the_header() {
        use tgskk_frontend::broker_protocol::flag;
        for (name, bit) in [
            ("TGSKK_BROKER_FLAG_CONSUMED", flag::CONSUMED),
            ("TGSKK_BROKER_FLAG_MODE_CHANGED", flag::MODE_CHANGED),
            ("TGSKK_BROKER_FLAG_SELECTING", flag::SELECTING),
            ("TGSKK_BROKER_FLAG_ZENZ_APPLIED", flag::ZENZ_APPLIED),
            ("TGSKK_BROKER_FLAG_LOOKUP_PENDING", flag::LOOKUP_PENDING),
            ("TGSKK_BROKER_FLAG_RELOAD_DEFERRED", flag::RELOAD_DEFERRED),
        ] {
            assert_eq!(
                header_value_in("tgskk-broker-protocol.h", name),
                i64::from(bit),
                "{name}"
            );
        }
    }

    #[test]
    fn candidate_keys_cross_the_boundary() {
        assert_eq!(
            tgskk_candidate_key(14, 11, 4, 0x20, 7),
            TgskkCandidateMove { kind: 2, index: 13 }
        );
        assert_eq!(
            tgskk_candidate_key(14, 11, 4, 0x33, 7),
            TgskkCandidateMove {
                kind: SELECT,
                index: 13
            }
        );
        assert_eq!(
            tgskk_candidate_key(14, 1, 4, 0x20, 7),
            TgskkCandidateMove {
                kind: SESSION,
                index: 1
            }
        );
    }

    #[test]
    fn paging_matches_frontend() {
        assert_eq!(tgskk_candidate_page_start(13, 4, 7), 11);
        assert_eq!(tgskk_candidate_page_start(13, 4, 0), 0);
        assert_eq!(
            tgskk_candidate_page_move(14, 11, 4, 1, 1, 7),
            TgskkCandidateMove { kind: 2, index: 13 }
        );
        assert_eq!(
            tgskk_candidate_page_move(14, 0, 0, 0, 0, 7),
            TgskkCandidateMove { kind: 3, index: 0 }
        );
        assert_eq!(
            tgskk_candidate_page_move(14, 6, 4, 0, 0, 0),
            TgskkCandidateMove { kind: 0, index: 6 },
            "zero page size stays"
        );
        assert_eq!(tgskk_candidate_step(14, 13, 1), 13);
        assert_eq!(tgskk_candidate_step(14, 4, 0), 3);
        assert_eq!(tgskk_candidate_step(0, 0, 1), 0);

        let largest = usize::MAX;
        // usize::MAX is below the wrapped boundary largest - 1, so both
        // selections share the last page on every pointer width.
        assert_eq!(
            tgskk_candidate_page_start(largest, 4, 7),
            tgskk_candidate_page_start(largest - 1, 4, 7)
        );
        assert_eq!(
            tgskk_candidate_page_move(largest, largest - 1, 4, 1, 1, 7),
            TgskkCandidateMove {
                kind: 2,
                index: largest - 1
            }
        );
    }

    #[test]
    fn mode_colors_compare_bytes_and_default_on_null() {
        let default = TgskkModeColors {
            background: 0x4F_5838,
            foreground: 0xF3_F0E4,
            border: 0xB8_A779,
        };
        let colors = |label: &str| {
            let label = CString::new(label).unwrap();
            unsafe { tgskk_mode_colors(label.as_ptr(), label.as_bytes().len()) }
        };
        let bytes = |label: &[u8]| unsafe {
            tgskk_mode_colors(label.as_ptr().cast::<c_char>(), label.len())
        };
        assert_eq!(unsafe { tgskk_mode_colors(std::ptr::null(), 0) }, default);
        assert_eq!(unsafe { tgskk_mode_colors(std::ptr::null(), 4) }, default);
        assert_eq!(
            colors("ア"),
            TgskkModeColors {
                background: 0x33_3C29,
                foreground: 0xF3_F0E4,
                border: 0xB8_A779
            }
        );
        assert_eq!(
            colors("ｱ"),
            TgskkModeColors {
                background: 0x46_5E73,
                foreground: 0xF3_F0E4,
                border: 0xB8_A779
            }
        );
        assert_eq!(
            colors("A"),
            TgskkModeColors {
                background: 0xB8_A779,
                foreground: 0x29_2D23,
                border: 0x4F_5838
            }
        );
        assert_eq!(
            colors("Ａ"),
            TgskkModeColors {
                background: 0x5F_3315,
                foreground: 0xF3_F0E4,
                border: 0x33_3C29
            }
        );
        assert_eq!(colors(""), default);
        assert_eq!(colors("あ"), default);
        assert_eq!(bytes(&[0xff, 0xfe]), default);
        // Only the given length is compared: bytes after it are unread, and an
        // embedded NUL makes the label differ from a NUL-terminated match.
        assert_eq!(
            bytes(b"A"),
            TgskkModeColors {
                background: 0xB8_A779,
                foreground: 0x29_2D23,
                border: 0x4F_5838
            }
        );
        assert_eq!(bytes(b"A\0"), default);
        assert_eq!(bytes(b"\0A"), default);
        assert_eq!(bytes(b"Ax"), default);
    }
}
