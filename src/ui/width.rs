//! how many terminal columns text takes, for a line that is redrawn in place and so must never wrap.
//! east asian wide and fullwidth characters and emoji take two columns, combining marks and
//! zero-width characters none, the rest one. the tables cover the common ranges, not every unicode
//! property: where they are unsure they count wide, since a line that comes out a little short is
//! harmless and one that wraps breaks the redraw.

/// ranges of characters that take no column of their own: combining marks, which join the
/// character before them (the decomposed accents of macos names among them), joiners, direction
/// marks and variation selectors.
const ZERO: &[(u32, u32)] = &[
    (0x0300, 0x036F),
    (0x0483, 0x0489),
    (0x0591, 0x05BD),
    (0x05BF, 0x05BF),
    (0x05C1, 0x05C2),
    (0x05C4, 0x05C5),
    (0x05C7, 0x05C7),
    (0x0610, 0x061A),
    (0x064B, 0x065F),
    (0x0670, 0x0670),
    (0x06D6, 0x06DC),
    (0x06DF, 0x06E4),
    (0x06E7, 0x06E8),
    (0x06EA, 0x06ED),
    (0x1160, 0x11FF),
    (0x1AB0, 0x1AFF),
    (0x1DC0, 0x1DFF),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x2064),
    (0x20D0, 0x20FF),
    (0x302A, 0x302D),
    (0x3099, 0x309A),
    (0xD7B0, 0xD7FF),
    (0xFE00, 0xFE0F),
    (0xFE20, 0xFE2F),
    (0xFEFF, 0xFEFF),
    (0xE0001, 0xE007F),
    (0xE0100, 0xE01EF),
];

/// ranges of characters that take two columns: hangul, cjk ideographs, kana and their symbols,
/// fullwidth forms, and emoji.
const WIDE: &[(u32, u32)] = &[
    (0x1100, 0x115F),
    (0x231A, 0x231B),
    (0x2329, 0x232A),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x2E80, 0x303E),
    (0x3041, 0x33FF),
    (0x3400, 0x4DBF),
    (0x4E00, 0x9FFF),
    (0xA000, 0xA4CF),
    (0xA960, 0xA97F),
    (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF),
    (0xFE10, 0xFE19),
    (0xFE30, 0xFE6F),
    (0xFF00, 0xFF60),
    (0xFFE0, 0xFFE6),
    (0x16FE0, 0x16FE4),
    (0x17000, 0x18CFF),
    (0x1B000, 0x1B2FF),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F200, 0x1F2FF),
    (0x1F300, 0x1F64F),
    (0x1F680, 0x1F6FF),
    (0x1F7E0, 0x1F7EB),
    (0x1F900, 0x1F9FF),
    (0x1FA70, 0x1FAFF),
    (0x20000, 0x2FFFD),
    (0x30000, 0x3FFFD),
];

fn within(table: &[(u32, u32)], code: u32) -> bool {
    table
        .binary_search_by(|&(start, end)| {
            if end < code {
                std::cmp::Ordering::Less
            } else if start > code {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// the columns one character takes.
pub(crate) fn of_char(ch: char) -> usize {
    let code = u32::from(ch);
    if code < 0x300 {
        return 1;
    }
    if within(ZERO, code) {
        0
    } else if within(WIDE, code) {
        2
    } else {
        1
    }
}

/// the columns `text` takes.
pub(crate) fn columns(text: &str) -> usize {
    text.chars().map(of_char).sum()
}

/// the longest start of `text` that fits in `max` columns. a cut falls only before a character that
/// takes a column, so combining marks stay with the character before them.
pub(crate) fn head(text: &str, max: usize) -> &str {
    let mut used = 0;
    for (at, ch) in text.char_indices() {
        let width = of_char(ch);
        if width != 0 && used + width > max {
            return &text[..at];
        }
        used += width;
    }
    text
}

/// the longest end of `text` that fits in `max` columns, cut like `head`.
pub(crate) fn tail(text: &str, max: usize) -> &str {
    let mut used = 0;
    let mut start = text.len();
    for (at, ch) in text.char_indices().rev() {
        let width = of_char(ch);
        // a mark goes with the character before it, unless nothing comes before it.
        if width == 0 && at > 0 {
            continue;
        }
        if used + width > max {
            break;
        }
        used += width;
        start = at;
    }
    &text[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_and_combining_characters_have_their_widths() {
        assert_eq!(columns("taxes.pdf"), 9);
        assert_eq!(columns("資料"), 4);
        assert_eq!(columns("税金2019年度"), 12);
        assert_eq!(columns("ｆｕｌｌ"), 8);
        assert_eq!(columns("📦"), 2);
        // a decomposed é, as macos stores names: one column.
        assert_eq!(columns("e\u{301}"), 1);
        assert_eq!(columns("が"), 2);
        assert_eq!(columns("か\u{3099}"), 2);
        assert_eq!(columns("a\u{200d}b"), 2);
        assert_eq!(columns("━─…⠼"), 4);
        for table in [ZERO, WIDE] {
            assert!(table.windows(2).all(|pair| pair[0].1 < pair[1].0));
            assert!(table.iter().all(|(start, end)| start <= end));
        }
    }

    #[test]
    fn cuts_fit_the_columns_and_keep_marks_with_their_character() {
        assert_eq!(head("abcdef", 3), "abc");
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(head("資料abc", 3), "資");
        assert_eq!(tail("abc資料", 3), "料");
        assert_eq!(head("資料", 1), "");
        assert_eq!(tail("資料", 1), "");
        assert_eq!(head("cafe\u{301}s", 4), "cafe\u{301}");
        assert_eq!(head("cafe\u{301}s", 3), "caf");
        assert_eq!(tail("xe\u{301}", 1), "e\u{301}");
        assert_eq!(head("", 5), "");
        assert_eq!(tail("abc", 10), "abc");
        // a mark with no character before it stays at the start.
        assert_eq!(head("\u{301}ab", 1), "\u{301}a");
    }
}
