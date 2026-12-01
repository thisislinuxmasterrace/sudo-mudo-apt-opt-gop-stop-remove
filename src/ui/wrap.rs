//! word wrapping for terminal lines. a path or a command to copy is never broken or shortened: when it
//! does not fit, it runs past the edge and what follows moves to the next line.
#![cfg_attr(not(test), expect(dead_code, reason = "no message uses it yet"))]

use super::paint::{Paint, paint};

/// a piece of one line: words that may break at their spaces, or a whole that never breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Piece<'a> {
    text: &'a str,
    whole: bool,
    paint: Option<Paint>,
}

impl<'a> Piece<'a> {
    /// prose: it breaks at any space. spaces at either end separate it from its neighbours; without
    /// them it sticks to them, as `:` sticks to the path before it.
    pub(crate) fn words(text: &'a str) -> Self {
        Self {
            text,
            whole: false,
            paint: None,
        }
    }

    /// a path, a command or a label: it stays on one line, even with spaces inside.
    pub(crate) fn whole(text: &'a str) -> Self {
        Self {
            text,
            whole: true,
            paint: None,
        }
    }

    pub(crate) fn painted(self, paint: Paint) -> Self {
        Self {
            paint: Some(paint),
            ..self
        }
    }
}

/// text between two break opportunities, painted part by part.
#[derive(Default)]
struct Unit<'a> {
    parts: Vec<(&'a str, Option<Paint>)>,
    width: usize,
}

impl<'a> Unit<'a> {
    fn push(&mut self, text: &'a str, style: Option<Paint>) {
        self.width += columns(text);
        self.parts.push((text, style));
    }
}

/// columns of plain text. every character counts as one column: the glyphs used here are one column
/// each, and wide characters in a path only make that line run a little past the edge.
fn columns(text: &str) -> usize {
    text.chars().count()
}

fn units<'a>(pieces: &[Piece<'a>]) -> Vec<Unit<'a>> {
    let mut units = Vec::new();
    let mut current = Unit::default();
    for piece in pieces {
        if piece.whole {
            if !piece.text.is_empty() {
                current.push(piece.text, piece.paint);
            }
            continue;
        }
        for (at, word) in piece.text.split(char::is_whitespace).enumerate() {
            if at > 0 && !current.parts.is_empty() {
                units.push(std::mem::take(&mut current));
            }
            if !word.is_empty() {
                current.push(word, piece.paint);
            }
        }
    }
    if !current.parts.is_empty() {
        units.push(current);
    }
    units
}

/// lays out one item of output: the first line starts `indent` columns in, and each continuation two
/// columns further. with `width` (only for a terminal) a line fits in `width - 1` columns, leaving the
/// last one empty so no terminal wraps it on its own; without it the item stays on one line. runs of
/// spaces in prose become one. `color` paints the pieces that carry a paint.
pub(crate) fn wrap(
    indent: usize,
    pieces: &[Piece<'_>],
    width: Option<usize>,
    color: bool,
) -> Vec<String> {
    let limit = width.map_or(usize::MAX, |width| width.saturating_sub(1));
    let mut lines = Vec::new();
    let mut line = " ".repeat(indent);
    let mut used = indent;
    let mut empty = true;
    for unit in units(pieces) {
        if !empty && used + 1 + unit.width > limit {
            lines.push(std::mem::replace(&mut line, " ".repeat(indent + 2)));
            used = indent + 2;
            empty = true;
        }
        if !empty {
            line.push(' ');
            used += 1;
        }
        for (text, style) in unit.parts {
            match style {
                Some(style) => line.push_str(&paint(text, style, color)),
                None => line.push_str(text),
            }
        }
        used += unit.width;
        empty = false;
    }
    if !empty {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    // 89 columns, with a space inside: wider than an 80-column terminal.
    const PATH: &str =
        "/home/ann/projects/old-api/vendor/github.com/some-org/blobs/with spaces/7f3a9c1e5b2d.pack";
    const COMMAND: &str = "sudo mudo apt opt gop stop remove -r ./old-project/vendor";

    fn prose(indent: usize, text: &str, width: Option<usize>) -> Vec<String> {
        wrap(indent, &[Piece::words(text)], width, false)
    }

    fn assert_fits(lines: &[String], width: usize) {
        for line in lines {
            assert!(line.chars().count() < width, "{line:?} at {width}");
        }
    }

    #[test]
    fn prose_wraps_at_50_and_80_columns_with_a_hanging_indent() {
        let text = "erasing the contents empties every name; as root this is done only when \
                    every name is inside the same erased tree";
        let at_80 = prose(2, &format!("note: {text}"), Some(80));
        assert_eq!(
            at_80,
            [
                "  note: erasing the contents empties every name; as root this is done only when",
                "    every name is inside the same erased tree",
            ]
        );
        assert_fits(&at_80, 80);
        let at_50 = prose(2, &format!("note: {text}"), Some(50));
        assert_eq!(
            at_50,
            [
                "  note: erasing the contents empties every name;",
                "    as root this is done only when every name is",
                "    inside the same erased tree",
            ]
        );
        assert_fits(&at_50, 50);
    }

    #[test]
    fn without_a_width_nothing_wraps() {
        let text = "word ".repeat(40);
        let lines = prose(0, &text, None);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0], text.trim_end());
    }

    #[test]
    fn a_path_is_never_broken_and_its_size_moves_down() {
        for width in [50, 80] {
            let lines = wrap(
                2,
                &[Piece::whole(PATH), Piece::words("  4 files, 2.3 gib")],
                Some(width),
                false,
            );
            // the path is wider than the terminal: it runs past the edge and stays whole.
            assert_eq!(lines[0], format!("  {PATH}"), "at {width}");
            assert_eq!(lines[1], "    4 files, 2.3 gib", "at {width}");
        }
    }

    #[test]
    fn a_path_keeps_the_punctuation_that_touches_it() {
        let lines = wrap(
            0,
            &[
                Piece::words("error:"),
                Piece::words(" "),
                Piece::whole(PATH),
                Piece::words(": input/output error"),
            ],
            Some(50),
            false,
        );
        assert_eq!(
            lines,
            [
                "error:",
                &format!("  {PATH}:") as &str,
                "  input/output error"
            ]
        );
        let wide = wrap(
            0,
            &[
                Piece::words("error: "),
                Piece::whole(PATH),
                Piece::words(": input/output error"),
            ],
            Some(120),
            false,
        );
        assert_eq!(wide, [format!("error: {PATH}: input/output error")]);
    }

    #[test]
    fn a_command_stays_on_one_line_at_any_width() {
        for width in [10, 50, 60] {
            let lines = wrap(
                2,
                &[
                    Piece::words("help: run"),
                    Piece::words(" "),
                    Piece::whole(COMMAND),
                ],
                Some(width),
                false,
            );
            // too wide to share the line: it gets a line of its own, whole.
            assert_eq!(
                lines.last().map(|line| line.trim_start()),
                Some(COMMAND),
                "at {width}"
            );
            assert!(
                lines
                    .iter()
                    .all(|line| !line.contains("sudo") || line.contains(COMMAND))
            );
        }
        // when it fits, it shares the line.
        let fits = wrap(
            2,
            &[Piece::words("help: "), Piece::whole(COMMAND)],
            Some(80),
            false,
        );
        assert_eq!(fits, [format!("  help: {COMMAND}")]);
    }

    #[test]
    fn continuation_is_two_columns_past_the_items_start() {
        let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
        for indent in [0, 2, 4] {
            let lines = prose(indent, text, Some(30));
            assert!(lines.len() > 1);
            assert!(lines[0].starts_with(&" ".repeat(indent)));
            assert!(!lines[0][indent..].starts_with(' '));
            for line in &lines[1..] {
                assert!(line.starts_with(&" ".repeat(indent + 2)));
                assert!(!line[indent + 2..].starts_with(' '));
            }
            assert_fits(&lines, 30);
        }
    }

    #[test]
    fn paint_reaches_only_the_painted_pieces() {
        let lines = wrap(
            2,
            &[
                Piece::whole("help:").painted(Paint::Cmd),
                Piece::words(" erase it with "),
                Piece::whole(COMMAND).painted(Paint::Cmd),
            ],
            Some(50),
            true,
        );
        assert_eq!(
            lines,
            [
                "  \x1b[36mhelp:\x1b[0m erase it with".to_owned(),
                format!("    \x1b[36m{COMMAND}\x1b[0m"),
            ]
        );
        // escape sequences take no columns: the same text without color breaks at the same places.
        let plain = wrap(
            2,
            &[
                Piece::whole("help:").painted(Paint::Cmd),
                Piece::words(" erase it with "),
                Piece::whole(COMMAND).painted(Paint::Cmd),
            ],
            Some(50),
            false,
        );
        assert_eq!(
            plain,
            ["  help: erase it with".to_owned(), format!("    {COMMAND}")]
        );
    }

    #[test]
    fn empty_input_gives_no_lines_and_tiny_widths_still_progress() {
        assert!(wrap(2, &[], Some(80), false).is_empty());
        assert!(prose(0, "   ", Some(80)).is_empty());
        assert_eq!(prose(0, "a b", Some(0)), ["a", "  b"]);
        assert_eq!(prose(0, "  a   b  ", None), ["a b"]);
    }
}
