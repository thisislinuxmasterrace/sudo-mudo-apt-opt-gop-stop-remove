//! the lines of the card and the depth view, laid out for one stream: wrapped only on a terminal and
//! by that terminal's width, colored only where that stream takes color, with unicode or ascii
//! glyphs. a path or a command to copy is never broken or shortened.

use crate::ui::glyph::Glyph;
use crate::ui::paint::Paint;
use crate::ui::stream::Output;
use crate::ui::wrap::{Piece, wrap};

/// one part of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Span {
    /// prose that may break at its spaces. spaces at either end separate it from its neighbours;
    /// without them it sticks to them, as `:` sticks to the path before it.
    Words(String, Option<Paint>),
    /// a path, a label or a command: it stays on one line.
    Whole(String, Option<Paint>),
    Glyph(Glyph, Option<Paint>),
}

/// prose.
pub(crate) fn words(text: impl Into<String>) -> Span {
    Span::Words(text.into(), None)
}

/// a path or any text that must stay whole, without color.
pub(crate) fn whole(text: impl Into<String>) -> Span {
    Span::Whole(text.into(), None)
}

/// a command to copy.
pub(crate) fn command(text: impl Into<String>) -> Span {
    Span::Whole(text.into(), Some(Paint::Cmd))
}

/// a label such as `copies of known kinds:`, kept whole and painted.
pub(crate) fn label(text: impl Into<String>, paint: Paint) -> Span {
    Span::Whole(text.into(), Some(paint))
}

pub(crate) fn glyph(glyph: Glyph) -> Span {
    Span::Glyph(glyph, None)
}

/// the glyph of a verdict: `!` and `?` ask for attention, the neutral `·` does not.
pub(crate) fn verdict_glyph(glyph: Glyph) -> Span {
    let paint = matches!(glyph, Glyph::Warn | Glyph::Unknown).then_some(Paint::Warn);
    Span::Glyph(glyph, paint)
}

/// one item of output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Blank,
    /// the first line starts `indent` columns in; continuations two columns further.
    Item {
        indent: usize,
        spans: Vec<Span>,
    },
    /// a target: its path and, two spaces after it, its counts. when both do not fit, the counts go
    /// to the next line, two columns further in.
    Target {
        indent: usize,
        path: String,
        counts: String,
    },
}

impl Line {
    pub(crate) fn item(indent: usize, spans: Vec<Span>) -> Self {
        Self::Item { indent, spans }
    }

    /// prose alone.
    pub(crate) fn text(indent: usize, text: impl Into<String>) -> Self {
        Self::item(indent, vec![words(text)])
    }
}

/// columns of plain text, counted like the wrapping counts them.
fn columns(text: &str) -> usize {
    text.chars().count()
}

/// the text of `lines` for `output`, each line ending in a newline.
pub(crate) fn render(lines: &[Line], output: &Output) -> String {
    let width = output.wrap_width();
    let color = output.color();
    let glyphs = output.glyphs();
    let mut out = String::new();
    for line in lines {
        let rendered = match line {
            Line::Blank => vec![String::new()],
            Line::Item { indent, spans } => {
                let pieces: Vec<Piece<'_>> = spans
                    .iter()
                    .map(|span| match span {
                        Span::Words(text, paint) => painted(Piece::words(text), *paint),
                        Span::Whole(text, paint) => painted(Piece::whole(text), *paint),
                        Span::Glyph(glyph, paint) => {
                            painted(Piece::whole(glyphs.get(*glyph)), *paint)
                        }
                    })
                    .collect();
                wrap(*indent, &pieces, width, color)
            }
            Line::Target {
                indent,
                path,
                counts,
            } => {
                let fits = width.is_none_or(|width| {
                    indent + columns(path) + 2 + columns(counts) < width.max(1)
                });
                if fits || counts.is_empty() {
                    let gap = if counts.is_empty() { "" } else { "  " };
                    vec![format!("{}{path}{gap}{counts}", " ".repeat(*indent))]
                } else {
                    let mut lines = vec![format!("{}{path}", " ".repeat(*indent))];
                    lines.extend(wrap(indent + 2, &[Piece::words(counts)], width, color));
                    lines
                }
            }
        };
        for text in rendered {
            out.push_str(&text);
            out.push('\n');
        }
    }
    out
}

/// the width the line budget of the card is counted at.
const BUDGET_WIDTH: usize = 80;

/// the rows `lines` take on an 80-column terminal, which the line budget of the card counts. the
/// glyphs are ascii, the wider ones. a path or a command longer than a row counts as one: it is
/// never broken, and goes past the edge.
pub(crate) fn rows(lines: &[Line]) -> usize {
    let output = Output::decide(
        crate::ui::stream::ColorChoice::Never,
        &crate::ui::stream::Env::default(),
        true,
        Some(BUDGET_WIDTH),
    );
    render(lines, &output).lines().count()
}

fn painted(piece: Piece<'_>, paint: Option<Paint>) -> Piece<'_> {
    match paint {
        Some(paint) => piece.painted(paint),
        None => piece,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::stream::{ColorChoice, Env};

    fn output(width: Option<usize>, color: bool, unicode: bool) -> Output {
        let env = Env {
            utf8_locale: unicode,
            windows_terminal: unicode,
            ..Env::default()
        };
        let choice = if color {
            ColorChoice::Always
        } else {
            ColorChoice::Never
        };
        Output::decide(choice, &env, width.is_some(), width)
    }

    const PATH: &str = "/Users/ann/Library/Mobile Documents/com~apple~CloudDocs/old contracts";

    #[test]
    fn a_target_keeps_its_counts_on_the_line_when_they_fit() {
        let line = Line::Target {
            indent: 2,
            path: "/home/ann/old/taxes-2019.pdf".to_owned(),
            counts: "2.1 mib".to_owned(),
        };
        assert_eq!(
            render(&[line], &output(Some(80), false, true)),
            "  /home/ann/old/taxes-2019.pdf  2.1 mib\n"
        );
    }

    #[test]
    fn counts_move_down_when_the_path_is_long_and_a_pipe_keeps_one_line() {
        let line = Line::Target {
            indent: 2,
            path: PATH.to_owned(),
            counts: "14 files, 1 directory, 38.2 mib".to_owned(),
        };
        assert_eq!(
            render(std::slice::from_ref(&line), &output(Some(80), false, true)),
            format!("  {PATH}\n    14 files, 1 directory, 38.2 mib\n")
        );
        assert_eq!(
            render(&[line], &output(None, false, false)),
            format!("  {PATH}  14 files, 1 directory, 38.2 mib\n")
        );
    }

    #[test]
    fn glyphs_follow_the_stream_and_only_the_glyph_is_painted() {
        let line = Line::item(
            2,
            vec![
                verdict_glyph(Glyph::Warn),
                words(" overwrite will not reach old blocks: btrfs is copy-on-write"),
            ],
        );
        assert_eq!(
            render(std::slice::from_ref(&line), &output(Some(50), false, true)),
            "  ! overwrite will not reach old blocks: btrfs is\n    copy-on-write\n"
        );
        assert_eq!(
            render(std::slice::from_ref(&line), &output(None, true, false)),
            "  \x1b[33m!\x1b[0m overwrite will not reach old blocks: btrfs is copy-on-write\n"
        );
        let fact = Line::item(4, vec![glyph(Glyph::Fact), words(" 2 hard-linked files")]);
        assert_eq!(
            render(std::slice::from_ref(&fact), &output(Some(80), false, true)),
            "    · 2 hard-linked files\n"
        );
        assert_eq!(
            render(&[fact], &output(None, false, false)),
            "    - 2 hard-linked files\n"
        );
    }

    #[test]
    fn a_command_is_never_broken_and_blank_lines_stay() {
        let command_text = "sudo mudo apt opt gop stop remove proj/.env proj/.env~";
        let lines = [Line::Blank, Line::item(8, vec![command(command_text)])];
        assert_eq!(
            render(&lines, &output(Some(30), true, true)),
            format!("\n        \x1b[36m{command_text}\x1b[0m\n")
        );
    }
}
