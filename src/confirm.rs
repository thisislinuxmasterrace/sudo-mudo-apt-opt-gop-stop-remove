//! the questions asked before an erase: the card's question, the free-space one and the typed
//! device path, which also takes `?`.

use std::ffi::OsStr;
use std::path::Path;
use std::process::ExitCode;

use crate::EXIT_NOT_CONFIRMED;
use crate::card::{self, Card, Mode, Typed, layout::Line};
use crate::prompt::{self, Reply};
use crate::ui::stream::{Output, Stream};

/// why a question did not confirm the run. nothing has changed yet, so every reason ends with exit
/// code 3 and says that nothing was erased.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotConfirmed {
    /// an answer other than yes.
    Declined,
    /// a typed name, number or device path that is not the one asked for; the word names what was
    /// asked.
    Mismatch(&'static str),
    /// end of input or a read error.
    NoAnswer,
    /// a signal at the question; the prompt has already moved to a new line.
    Interrupted,
}

impl NotConfirmed {
    /// prints the reason and gives the exit code.
    pub(crate) fn stop(self) -> ExitCode {
        match self {
            Self::Declined | Self::Interrupted => {
                crate::ui::message!(plain, "nothing was erased");
            }
            Self::Mismatch(what) => {
                crate::ui::message!(plain, "the {what} did not match; nothing was erased");
            }
            Self::NoAnswer => crate::ui::message!(plain, "nothing was erased (no answer)"),
        }
        ExitCode::from(EXIT_NOT_CONFIRMED)
    }
}

/// a yes/no question; only `y` or `yes` confirms.
fn ask(question: &str) -> Result<(), NotConfirmed> {
    match prompt::read_line(&format!("{question} [y/N] ")) {
        Reply::Line(answer) if prompt::is_yes(&answer) => Ok(()),
        Reply::Line(_) => Err(NotConfirmed::Declined),
        Reply::NoAnswer => Err(NotConfirmed::NoAnswer),
        Reply::Interrupted => Err(NotConfirmed::Interrupted),
    }
}

/// asks for `expected` to be typed exactly, as a device path is; `what` names it in the mismatch
/// line. `?` prints `depth` on stderr and asks again; any other answer is the one answer.
#[cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "the device erase is linux only")
)]
pub(crate) fn typed(
    prompt: &str,
    expected: &OsStr,
    what: &'static str,
    depth: &[Line],
) -> Result<(), NotConfirmed> {
    loop {
        match prompt::read_line(prompt) {
            Reply::Line(answer) if answer == "?" && expected != OsStr::new("?") => {
                let mut lines = depth.to_vec();
                lines.push(Line::Blank);
                let stderr = Output::probe(Stream::Stderr);
                crate::ui::block(Stream::Stderr, &card::render(&lines, &stderr));
            }
            Reply::Line(answer) if OsStr::new(&answer) == expected => return Ok(()),
            Reply::Line(_) => return Err(NotConfirmed::Mismatch(what)),
            Reply::NoAnswer => return Err(NotConfirmed::NoAnswer),
            Reply::Interrupted => return Err(NotConfirmed::Interrupted),
        }
    }
}

/// prints the card on stderr, with the depth view under `-v`, and asks its question. `?` prints
/// the depth view and asks again; any other answer is the one answer. without a typed name or
/// count only `y` or `yes` confirms; a typed one gets one try.
pub(crate) fn confirm_card(card: &Card<'_>, verbose: bool) -> Result<(), NotConfirmed> {
    let stderr = Output::probe(Stream::Stderr);
    let mut lines = card.lines(Mode::Question);
    if verbose {
        lines.push(Line::Blank);
        lines.extend(card.depth());
    }
    lines.push(Line::Blank);
    crate::ui::block(Stream::Stderr, &card::render(&lines, &stderr));
    let question = card.question();
    loop {
        match prompt::read_line(&format!("{} ", question.text)) {
            Reply::Line(answer) if answer == "?" => {
                let mut depth = card.depth();
                depth.push(Line::Blank);
                crate::ui::block(Stream::Stderr, &card::render(&depth, &stderr));
            }
            Reply::Line(answer) => {
                return match &question.typed {
                    None if prompt::is_yes(&answer) => Ok(()),
                    None => Err(NotConfirmed::Declined),
                    Some(typed) if matches(typed, &answer, cfg!(windows)) => Ok(()),
                    Some(typed) => Err(NotConfirmed::Mismatch(if typed.number {
                        "number"
                    } else {
                        "name"
                    })),
                };
            }
            Reply::NoAnswer => return Err(NotConfirmed::NoAnswer),
            Reply::Interrupted => return Err(NotConfirmed::Interrupted),
        }
    }
}

/// whether a typed answer is what was asked for. the answer loses spaces and a `\r` at its end,
/// a count may be typed without its commas, and windows compares a name without case, as its
/// filesystems do.
fn matches(typed: &Typed, answer: &str, ignore_case: bool) -> bool {
    let answer = composed(answer.trim_end_matches([' ', '\t', '\r']));
    if typed.number {
        return answer == typed.expected || answer == typed.expected.replace(',', "");
    }
    if ignore_case {
        answer.eq_ignore_ascii_case(&typed.expected)
    } else {
        answer == typed.expected
    }
}

/// the answer in unicode normalization form c, as far as it can equal the ascii text it is
/// compared with: the only characters whose canonical form is ascii are three singletons. any
/// other character outside ascii stays outside it in every normalization form, so it can never
/// match, and needs no table.
fn composed(answer: &str) -> String {
    answer
        .chars()
        .map(|ch| match ch {
            '\u{212a}' => 'K',
            '\u{037e}' => ';',
            '\u{1fef}' => '`',
            ch => ch,
        })
        .collect()
}

pub fn confirm_wipe(dir: &Path, space: &[String]) -> Result<(), NotConfirmed> {
    crate::ui::section("free space", true);
    crate::ui::message!(plain, "  {}", crate::ui::shown(dir));
    crate::ui::section("summary", true);
    for line in space {
        crate::ui::message!(plain, "  {line}");
    }
    crate::ui::message!(plain, "  1 pass");
    crate::ui::risks(
        &[
            "note: the volume stays full until the wipe ends, which can take a long time on large disks; other programs writing to it may fail meanwhile".to_owned(),
        ],
        true,
    );
    crate::ui::message!();
    ask("continue?")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_that_does_not_confirm_ends_with_three() {
        for reason in [
            NotConfirmed::Declined,
            NotConfirmed::Mismatch("name"),
            NotConfirmed::NoAnswer,
            NotConfirmed::Interrupted,
        ] {
            assert_eq!(reason.stop(), ExitCode::from(3), "{reason:?}");
        }
    }

    fn name(expected: &str) -> Typed {
        Typed {
            expected: expected.to_owned(),
            number: false,
        }
    }

    #[test]
    fn a_typed_name_matches_exactly_after_trailing_spaces_and_cr_go() {
        let typed = name("2023");
        assert!(matches(&typed, "2023", false));
        assert!(matches(&typed, "2023 \r", false));
        assert!(!matches(&typed, "2024", false));
        assert!(!matches(&typed, "y", false));
        assert!(!matches(&typed, "", false));
        let backups = name("Backups");
        assert!(!matches(&backups, "backups", false));
        assert!(matches(&backups, "backups", true));
        assert!(matches(&backups, "BACKUPS", true));
    }

    #[test]
    fn a_count_may_be_typed_with_or_without_commas() {
        let typed = Typed {
            expected: "1,295".to_owned(),
            number: true,
        };
        assert!(matches(&typed, "1,295", false));
        assert!(matches(&typed, "1295", false));
        assert!(!matches(&typed, "1,294", false));
        assert!(!matches(&typed, "12,95", false));
    }

    #[test]
    fn an_answer_is_compared_in_normalization_form_c() {
        // the kelvin sign is canonically the letter k; a k with a combining accent is not.
        assert!(matches(&name("Kit"), "\u{212a}it", false));
        assert!(matches(&name("a;b`"), "a\u{037e}b\u{1fef}", false));
        assert!(!matches(&name("Kit"), "K\u{301}it", false));
        assert!(!matches(&name("cafe"), "caf\u{e9}", false));
    }
}
