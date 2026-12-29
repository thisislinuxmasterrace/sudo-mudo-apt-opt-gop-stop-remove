//! the errors of a file or tree erase in the `error:`/`note:`/`help:` shape; the device run builds
//! on `plain`, `during` and the bypass hint. the refusals of a target name it by its absolute path
//! and give the one fix there is; a full command to copy has all five words. the bypass hint is
//! always the same line.

use std::path::{Path, PathBuf};

use crate::cli::NAME;
use crate::document::{Code, Refusal};
use crate::explain::shell_word;
use crate::ui::error::{Error, Help, Message};
use crate::{EXIT_INCOMPLETE, EXIT_STOPPED};

/// the one hint for a refusal that `--i-know-what-i-am-doing` lifts.
pub(crate) const BYPASS: &str = "add --i-know-what-i-am-doing to erase it anyway";

fn absolute(path: &Path) -> PathBuf {
    crate::paths::absolute_as_given(path)
}

/// the refusal of a target that `safety::validate_target` found.
pub(super) fn of_target(path: &Path, refusal: &Refusal) -> Error {
    let error = |what: Message| Error::new(EXIT_STOPPED, what);
    match refusal.code {
        Code::ProtectedPath => {
            error(Message::path(&absolute(path)).and_text(" is a protected system path"))
                .with_help(Help::fix(Message::text(BYPASS)))
        }
        Code::IsDirectory => {
            let help = match shell_word(path) {
                Some(path) => Help::command(format!("{NAME} -r -- {path}")),
                None => Help::fix(Message::text("use -r to erase a directory")),
            };
            error(Message::path(&absolute(path)).and_text(" is a directory")).with_help(help)
        }
        Code::FilesystemRoot => {
            let what = if path.parent().is_none() && path.has_root() {
                " is a filesystem root"
            } else {
                " names '.' or '..'"
            };
            error(Message::path(path).and_text(what)).with_note(Message::text(
                "no option allows erasing a root, '.' or '..'",
            ))
        }
        _ => error(Message::text(crate::ui::error_reason(&refusal.text))),
    }
}

/// a file with other names, which an erase of its contents empties too. as root it is refused
/// unless every name is inside the same erased tree; `text` is the reason when the names could
/// not be counted.
pub(super) fn hard_link(path: &Path, text: String) -> Error {
    let others = std::fs::symlink_metadata(path)
        .map(|meta| crate::erase::link_count(path, &meta).saturating_sub(1))
        .unwrap_or(0);
    if others == 0 {
        return plain(text);
    }
    let names = if others == 1 {
        "1 other name".to_owned()
    } else {
        format!("{others} other names")
    };
    Error::new(
        EXIT_STOPPED,
        Message::path(&absolute(path)).and_text(format!(" has {names} (hard links)")),
    )
    .with_note(Message::text(
        "erasing the contents empties every name; as root this is done only when every name is inside the same erased tree",
    ))
    .with_help(Help::fix(Message::text(BYPASS)))
}

/// a target that is a mount point: what is inside it, or the free space of its filesystem, is what
/// can be erased.
pub(super) fn mount_point(path: &Path) -> Error {
    Error::new(
        EXIT_STOPPED,
        Message::path(&absolute(path))
            .and_text(" is a mount point (another filesystem starts here)"),
    )
    .with_help(
        Help::fix(Message::text(
            "if this is a supported local volume, change to a folder on it in your terminal to preview unused space only:",
        ))
        .then_command(crate::card::free_space_preview()),
    )
}

/// an error with its text, exit code 1. the text of the system loses its ` (os error N)`.
pub(crate) fn plain(text: impl Into<String>) -> Error {
    Error::new(
        EXIT_STOPPED,
        Message::text(crate::ui::error_reason(&text.into())),
    )
}

/// an error once the erase has started, exit code 4.
pub(crate) fn during(text: impl Into<String>) -> Error {
    Error::new(
        EXIT_INCOMPLETE,
        Message::text(crate::ui::error_reason(&text.into())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(error: &Error) -> String {
        let output = crate::ui::stream::Output::decide(
            crate::ui::stream::ColorChoice::Never,
            &crate::ui::stream::Env::default(),
            false,
            None,
        );
        error.render(&output)
    }

    #[test]
    fn a_protected_path_gets_the_one_bypass_hint() {
        let refusal = Refusal::new(Code::ProtectedPath, "/etc: refusing");
        assert_eq!(
            lines(&of_target(Path::new("/etc"), &refusal)),
            "error: /etc is a protected system path\n  help: add --i-know-what-i-am-doing to erase it anyway\n"
        );
    }

    #[test]
    fn a_directory_without_r_gets_the_command_with_r() {
        let refusal = Refusal::new(Code::IsDirectory, "x");
        let error = of_target(Path::new("old project"), &refusal);
        let text = lines(&error);
        assert!(text.contains(" is a directory\n"), "{text}");
        assert!(
            text.ends_with(&format!("  help: {NAME} -r -- 'old project'\n")),
            "{text}"
        );
        assert_eq!(error.code, EXIT_STOPPED);
        let unsafe_name = of_target(Path::new("old\nproject"), &refusal);
        assert_eq!(
            unsafe_name.help.unwrap().plain(),
            "use -r to erase a directory"
        );
    }

    #[test]
    fn a_root_says_that_no_option_allows_it() {
        let refusal = Refusal::new(Code::FilesystemRoot, "x");
        assert_eq!(
            lines(&of_target(Path::new("/"), &refusal)),
            "error: / is a filesystem root\n  note: no option allows erasing a root, '.' or '..'\n"
        );
        assert!(
            lines(&of_target(Path::new(".."), &refusal))
                .starts_with("error: .. names '.' or '..'\n")
        );
    }

    #[test]
    fn other_refusals_keep_their_text() {
        let refusal = Refusal::new(Code::NotFound, "/x: no such file or directory");
        assert_eq!(
            lines(&of_target(Path::new("/x"), &refusal)),
            "error: /x: no such file or directory\n"
        );
    }

    #[test]
    fn a_mount_point_gets_the_free_space_command() {
        let text = lines(&mount_point(Path::new("/mnt/usb")));
        assert_eq!(
            text,
            format!(
                "error: /mnt/usb is a mount point (another filesystem starts here)\n  help: if this is a supported local volume, change to a folder on it in your terminal to preview unused space only:\n    {NAME} free-space -n .\n"
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_hard_link_counts_the_other_names() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("key.pem");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(
            lines(&hard_link(&file, "reason".to_owned())),
            "error: reason\n"
        );
        std::fs::hard_link(&file, dir.path().join("a")).unwrap();
        std::fs::hard_link(&file, dir.path().join("b")).unwrap();
        let text = lines(&hard_link(&file, "reason".to_owned()));
        assert!(
            text.starts_with(&format!(
                "error: {} has 2 other names (hard links)\n  note: erasing the contents",
                file.display()
            )),
            "{text}"
        );
        assert!(text.ends_with(&format!("  help: {BYPASS}\n")), "{text}");
    }
}
