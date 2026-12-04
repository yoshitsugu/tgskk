//! Mode indicator colors, keyed by the mode label's bytes.
//!
//! The label is compared as raw bytes, as the C++ `std::string_view` did, so a
//! non-UTF-8 label falls back to the default colors instead of failing.

const KATAKANA: &[u8] = "ア".as_bytes();
const HANKAKU_KATAKANA: &[u8] = "ｱ".as_bytes();
const ZENKAKU_ASCII: &[u8] = "Ａ".as_bytes();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModeColors {
    pub background: u32,
    pub foreground: u32,
    pub border: u32,
}

#[must_use]
pub fn mode_colors(label: &[u8]) -> ModeColors {
    match label {
        KATAKANA => ModeColors {
            background: 0x33_3C29,
            foreground: 0xF3_F0E4,
            border: 0xB8_A779,
        },
        HANKAKU_KATAKANA => ModeColors {
            background: 0x46_5E73,
            foreground: 0xF3_F0E4,
            border: 0xB8_A779,
        },
        b"A" => ModeColors {
            background: 0xB8_A779,
            foreground: 0x29_2D23,
            border: 0x4F_5838,
        },
        ZENKAKU_ASCII => ModeColors {
            background: 0x5F_3315,
            foreground: 0xF3_F0E4,
            border: 0x33_3C29,
        },
        _ => ModeColors {
            background: 0x4F_5838,
            foreground: 0xF3_F0E4,
            border: 0xB8_A779,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(label: &[u8], background: u32, foreground: u32, border: u32) {
        assert_eq!(
            mode_colors(label),
            ModeColors {
                background,
                foreground,
                border
            },
            "label={label:?}"
        );
    }

    /// Cases ported verbatim from the removed `addons/common/tests/mode_colors.cpp`.
    #[test]
    fn cpp_color_cases() {
        check("あ".as_bytes(), 0x4F_5838, 0xF3_F0E4, 0xB8_A779);
        check("ア".as_bytes(), 0x33_3C29, 0xF3_F0E4, 0xB8_A779);
        check("ｱ".as_bytes(), 0x46_5E73, 0xF3_F0E4, 0xB8_A779);
        check(b"A", 0xB8_A779, 0x29_2D23, 0x4F_5838);
        check("Ａ".as_bytes(), 0x5F_3315, 0xF3_F0E4, 0x33_3C29);
        check(b"", 0x4F_5838, 0xF3_F0E4, 0xB8_A779);
        check(b"unknown", 0x4F_5838, 0xF3_F0E4, 0xB8_A779);
    }

    #[test]
    fn lookalikes_and_invalid_bytes_use_default_colors() {
        // Half-width katakana vs hiragana and ASCII vs full-width A.
        check("ｶ".as_bytes(), 0x4F_5838, 0xF3_F0E4, 0xB8_A779);
        check("a".as_bytes(), 0x4F_5838, 0xF3_F0E4, 0xB8_A779);
        check("ア ".as_bytes(), 0x4F_5838, 0xF3_F0E4, 0xB8_A779);
        check(b" A", 0x4F_5838, 0xF3_F0E4, 0xB8_A779);
        check(&[0xff, 0xfe], 0x4F_5838, 0xF3_F0E4, 0xB8_A779);
        check(b"\xe3\x82", 0x4F_5838, 0xF3_F0E4, 0xB8_A779);
    }
}
