//! the questions asked before an erase: the confirmation, the strict one for large trees, and the wipe one.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::prompt::{self, Reply};
use crate::{EXIT_NOT_CONFIRMED, preview};

/// why a question did not confirm the run. nothing has changed yet, so every reason ends with exit
/// code 3 and says that nothing was erased.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotConfirmed {
    /// an answer other than yes.
    Declined,
    /// a typed name (or device path) that is not the one asked for; the word names what was asked.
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
                crate::ui::message!(warning, "nothing was erased");
            }
            Self::Mismatch(what) => {
                crate::ui::message!(warning, "the {what} did not match; nothing was erased");
            }
            Self::NoAnswer => crate::ui::message!(warning, "nothing was erased (no answer)"),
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

/// asks for `expected` to be typed exactly; `what` names it in the mismatch line.
pub(crate) fn typed(
    prompt: &str,
    expected: &OsStr,
    what: &'static str,
) -> Result<(), NotConfirmed> {
    match prompt::read_line(prompt) {
        Reply::Line(answer) if OsStr::new(&answer) == expected => Ok(()),
        Reply::Line(_) => Err(NotConfirmed::Mismatch(what)),
        Reply::NoAnswer => Err(NotConfirmed::NoAnswer),
        Reply::Interrupted => Err(NotConfirmed::Interrupted),
    }
}

// a recursive erase of one path above either limit needs the directory name typed instead of "y".
const STRICT_OBJECTS: u64 = 1000;
const STRICT_BYTES: u64 = 10 * 1024 * 1024 * 1024;

// the confirmation lists this many paths in full; the rest are counted, so a long list stays readable.
const LISTED_PATHS: usize = 20;

/// true when a recursive erase of one path is large enough to need its name typed instead of "y".
fn needs_strict_confirmation(objects: u64, bytes: u64) -> bool {
    objects > STRICT_OBJECTS || bytes > STRICT_BYTES
}

/// the paths whose names are typed before a recursive erase. a path above the limits by itself asks
/// for its own name. when only the total is above them, the path with the most objects asks instead.
pub fn strict_paths<'a>(
    paths: &'a [PathBuf],
    parts: &'a [preview::Summary],
) -> Vec<(&'a PathBuf, &'a preview::Summary)> {
    let own: Vec<_> = paths
        .iter()
        .zip(parts)
        .filter(|(_, part)| needs_strict_confirmation(part.objects(), part.bytes))
        .collect();
    if !own.is_empty() {
        return own;
    }
    let total = preview::total(parts);
    if needs_strict_confirmation(total.objects(), total.bytes) {
        paths
            .iter()
            .zip(parts)
            .max_by_key(|(_, part)| part.objects())
            .into_iter()
            .collect()
    } else {
        Vec::new()
    }
}

/// with no strict path the run asks "continue?". with strict paths the names come first, and
/// "continue?" follows when some path was not named, so the whole run is confirmed.
/// a cut list ends with the number of paths left out, so the total is still known.
pub fn confirm(
    paths: &[PathBuf],
    summary: &[String],
    strict: &[(&PathBuf, &preview::Summary)],
    notes: &[String],
) -> Result<(), NotConfirmed> {
    crate::ui::section("targets, erased permanently", true);
    for path in paths.iter().take(LISTED_PATHS) {
        crate::ui::message!(plain, "  {}", crate::ui::shown(path));
    }
    if paths.len() > LISTED_PATHS {
        crate::ui::message!(plain, "  ... and {} more", paths.len() - LISTED_PATHS);
    }
    crate::ui::section("summary", true);
    for line in summary {
        crate::ui::message!(plain, "  {line}");
    }
    crate::ui::risks(notes, true);
    crate::ui::message!();
    for (path, part) in strict {
        confirm_name(path, part)?;
    }
    if strict.len() == paths.len() {
        return Ok(());
    }
    ask("continue?")
}

/// a large path is confirmed by typing its last path component, exactly as it is named.
fn confirm_name(path: &Path, part: &preview::Summary) -> Result<(), NotConfirmed> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let kind = if part.dirs > 0 { "directory" } else { "file" };
    let question = format!(
        "this is a large erase ({} objects, {}): type the name of the {kind} ({}) to continue:",
        part.objects(),
        preview::human_bytes(part.bytes),
        crate::ui::shown_str(&name.to_string_lossy())
    );
    typed(&format!("{question} "), name, "name")
}

pub fn confirm_wipe(dir: &Path, passes: u32, space: &[String]) -> Result<(), NotConfirmed> {
    crate::ui::section("free space", true);
    crate::ui::message!(plain, "  {}", crate::ui::shown(dir));
    crate::ui::section("summary", true);
    for line in space {
        crate::ui::message!(plain, "  {line}");
    }
    crate::ui::message!(
        plain,
        "  {}",
        crate::ui::count(passes.into(), "pass", "passes")
    );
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

    #[test]
    fn strict_confirmation_starts_above_a_thousand_objects() {
        assert!(!needs_strict_confirmation(1000, 0));
        assert!(needs_strict_confirmation(1001, 0));
    }

    #[test]
    fn strict_confirmation_starts_above_ten_gib() {
        const GIB: u64 = 1024 * 1024 * 1024;

        assert!(!needs_strict_confirmation(0, 10 * GIB));
        assert!(needs_strict_confirmation(0, 10 * GIB + 1));
    }
}
