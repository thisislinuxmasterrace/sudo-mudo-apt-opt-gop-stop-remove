//! the glyphs of the output and their ascii stand-ins. the words carry the meaning; a glyph only helps
//! the eye, so the ascii form loses nothing.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the progress bar and the spinner use the rest, not there yet"
    )
)]

/// one glyph that stands in front of a line or inside one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Glyph {
    /// the overwrite may not reach the data, or surely does not.
    Warn,
    /// it cannot be told.
    Unknown,
    /// a neutral fact.
    Fact,
    /// an action for the reader.
    Action,
    /// a shortened bar label or list.
    Ellipsis,
    /// a step in a windows settings path.
    Menu,
}

const SPINNER_UNICODE: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
const SPINNER_ASCII: [&str; 4] = ["|", "/", "-", "\\"];

/// the glyph set chosen for one stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Glyphs {
    unicode: bool,
}

impl Glyphs {
    pub(crate) fn new(unicode: bool) -> Self {
        Self { unicode }
    }

    pub(crate) fn get(self, glyph: Glyph) -> &'static str {
        match (glyph, self.unicode) {
            (Glyph::Warn, _) => "!",
            (Glyph::Unknown, _) => "?",
            (Glyph::Fact, true) => "·",
            (Glyph::Fact, false) => "-",
            (Glyph::Action, true) => "→",
            (Glyph::Action, false) => "->",
            (Glyph::Ellipsis, true) => "…",
            (Glyph::Ellipsis, false) => "...",
            (Glyph::Menu, true) => "›",
            (Glyph::Menu, false) => ">",
        }
    }

    /// the spinner frame for the `frame`-th drawing; the frames repeat.
    pub(crate) fn spinner(self, frame: usize) -> &'static str {
        let frames: &[&str] = if self.unicode {
            &SPINNER_UNICODE
        } else {
            &SPINNER_ASCII
        };
        frames[frame % frames.len()]
    }

    /// a bar `cells` columns wide with `done` of `total` filled. the ascii form spends two of the
    /// columns on its brackets. a total of zero counts as finished.
    pub(crate) fn bar(self, done: u64, total: u64, cells: usize) -> String {
        let (inner, fill, rest) = if self.unicode {
            (cells, "━", "─")
        } else {
            (cells.saturating_sub(2), "#", "-")
        };
        let filled = if total == 0 {
            inner
        } else {
            let ratio = u128::from(done.min(total)) * inner as u128 / u128::from(total);
            usize::try_from(ratio).unwrap_or(inner)
        };
        let body = format!("{}{}", fill.repeat(filled), rest.repeat(inner - filled));
        if self.unicode {
            body
        } else if cells < 2 {
            String::new()
        } else {
            format!("[{body}]")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Glyph; 6] = [
        Glyph::Warn,
        Glyph::Unknown,
        Glyph::Fact,
        Glyph::Action,
        Glyph::Ellipsis,
        Glyph::Menu,
    ];

    #[test]
    fn every_glyph_has_its_ascii_stand_in() {
        let unicode = ALL.map(|glyph| Glyphs::new(true).get(glyph));
        let ascii = ALL.map(|glyph| Glyphs::new(false).get(glyph));
        assert_eq!(unicode, ["!", "?", "·", "→", "…", "›"]);
        assert_eq!(ascii, ["!", "?", "-", "->", "...", ">"]);
        assert!(ascii.iter().all(|text| text.is_ascii()));
    }

    #[test]
    fn spinner_frames_repeat_and_ascii_turns_the_bar() {
        let ascii = Glyphs::new(false);
        let frames: Vec<_> = (0..5).map(|frame| ascii.spinner(frame)).collect();
        assert_eq!(frames, ["|", "/", "-", "\\", "|"]);
        let unicode = Glyphs::new(true);
        assert_eq!(unicode.spinner(4), "⠼");
        assert_eq!(unicode.spinner(8), unicode.spinner(0));
        // every frame is one column, so the line does not jump.
        assert!(
            SPINNER_UNICODE
                .iter()
                .all(|frame| frame.chars().count() == 1)
        );
    }

    #[test]
    fn the_bar_fills_in_proportion_in_both_forms() {
        let unicode = Glyphs::new(true);
        let ascii = Glyphs::new(false);
        assert_eq!(unicode.bar(61, 100, 12), "━━━━━━━─────");
        assert_eq!(ascii.bar(61, 100, 12), "[######----]");
        assert_eq!(ascii.bar(70, 100, 12), "[#######---]");
        assert_eq!(unicode.bar(0, 100, 4), "────");
        assert_eq!(unicode.bar(100, 100, 4), "━━━━");
        // more done than the total, a zero total and huge counts stay within the cells.
        assert_eq!(unicode.bar(500, 100, 4), "━━━━");
        assert_eq!(ascii.bar(0, 0, 6), "[####]");
        assert_eq!(unicode.bar(1 << 63, u64::MAX, 10), "━━━━━─────");
        assert_eq!(unicode.bar(u64::MAX, u64::MAX, 3), "━━━");
        // the ascii bar needs room for its brackets.
        assert_eq!(ascii.bar(1, 2, 2), "[]");
        assert_eq!(ascii.bar(1, 2, 1), "");
        assert_eq!(unicode.bar(1, 2, 0), "");
        for cells in 0..20 {
            for form in [unicode, ascii] {
                let bar = form.bar(3, 7, cells);
                assert!(bar.chars().count() <= cells, "{bar:?} in {cells}");
            }
        }
    }
}
