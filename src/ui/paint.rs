//! the few styles of the output. color marks only labels and glyphs, so a reader without color loses
//! nothing: the words carry the meaning.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the result line paints `erased` with the progress bar, not there yet"
    )
)]

/// one style from the legend of the interface. each paints a label, a glyph or a copyable command,
/// never a whole sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Paint {
    /// the question, `not finished:`, `interrupted:`.
    Bold,
    /// `erased` in the summary.
    Ok,
    /// the `!` and `?` glyphs and the labels that ask for attention, such as `warning:`.
    Warn,
    /// only the `error:` label.
    Err,
    /// the spinner and the facts line.
    Dim,
    /// the `help:` label and commands to copy.
    Cmd,
}

impl Paint {
    /// the sgr parameters; only the 16 console colors are used, so a windows console shows them too.
    fn code(self) -> &'static str {
        match self {
            Self::Bold => "1",
            Self::Ok => "32",
            Self::Warn => "33",
            Self::Err => "1;31",
            Self::Dim => "2",
            Self::Cmd => "36",
        }
    }
}

/// `text` in `paint`, or `text` unchanged when the stream gets no color.
pub(crate) fn paint(text: &str, paint: Paint, color: bool) -> String {
    if !color || text.is_empty() {
        return text.to_owned();
    }
    format!("\x1b[{}m{text}\x1b[0m", paint.code())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_paint_matches_the_legend() {
        let all = [
            (Paint::Bold, "\x1b[1mx\x1b[0m"),
            (Paint::Ok, "\x1b[32mx\x1b[0m"),
            (Paint::Warn, "\x1b[33mx\x1b[0m"),
            (Paint::Err, "\x1b[1;31mx\x1b[0m"),
            (Paint::Dim, "\x1b[2mx\x1b[0m"),
            (Paint::Cmd, "\x1b[36mx\x1b[0m"),
        ];
        for (style, expected) in all {
            assert_eq!(paint("x", style, true), expected);
            assert_eq!(paint("x", style, false), "x");
        }
    }

    #[test]
    fn empty_text_gets_no_sequences() {
        assert_eq!(paint("", Paint::Err, true), "");
    }
}
