//! the errors of a device run in the `error:`/`note:`/`help:` shape that every system shares, and
//! the advice printed after a refusal of a whole disk.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use super::PathsRefused;
use super::advice::{self, Hints, Platform};
use crate::cli::{Cli, N_NOTE};
use crate::document::{self, Code};
use crate::storage::BadLink;
use crate::ui::error::{Error, Help, Message};
use crate::ui::stream::{Output, Stream};
use crate::{EXIT_STOPPED, run};

/// why a firmware command is no way to erase one partition.
pub(super) const PARTITION_NOTE: &str =
    "firmware commands erase the whole drive, including other partitions";

/// prints the advice block on stderr, after the errors of a refusal. like every line that is not an
/// error, it is left out when stderr carries errors only: the document has the codes.
pub(super) fn print_advice(platform: Platform, hints: &[Hints]) {
    let lines = advice::lines(platform, hints, 0);
    crate::ui::block(
        Stream::Stderr,
        &crate::card::render(&lines, &Output::probe(Stream::Stderr)),
    );
}

/// devices named together with files: the whole run is refused. `n_note` adds what `-n` means
/// now, when a number after it became a missing path.
fn mixed(n_note: bool) -> Error {
    let error = Error::new(
        EXIT_STOPPED,
        Message::text("devices cannot be mixed with files"),
    );
    let error = if n_note {
        error.with_note(Message::text(N_NOTE))
    } else {
        error
    };
    error.with_help(Help::fix(Message::text(
        "erase the devices and the files in separate runs",
    )))
}

/// a link that names no device the run may use, as `names_device` found it.
fn bad_link(path: &Path, link: &BadLink) -> Error {
    let what = Message::path(path);
    match link {
        BadLink::Unresolved(err) => Error::new(
            EXIT_STOPPED,
            what.and_text(format!(
                ": could not resolve device link: {}",
                crate::ui::error_reason(err)
            )),
        ),
        BadLink::Dotted => Error::new(
            EXIT_STOPPED,
            what.and_text(" is a link under /dev/disk/ named with '..' or '.'"),
        )
        .with_help(Help::fix(Message::text("name it without '..' or '.'"))),
        BadLink::ToDevice => Error::new(
            EXIT_STOPPED,
            what.and_text(" is a symbolic link to a device, which is not followed"),
        )
        .with_help(Help::fix(Message::text(
            "name the device path itself, for example /dev/sdb",
        ))),
    }
}

/// refuses a run whose paths `is_device_run` could not accept: devices mixed with files, or a
/// device link that is not followed. nothing has been opened. the paths named a device, so the
/// document is a device run's.
pub(crate) fn refuse_paths(refused: &PathsRefused, cli: &Cli, paths: &[PathBuf]) -> ExitCode {
    document::set_mode(document::Mode::Device, cli.dry_run);
    let PathsRefused::Link(path, link) = refused else {
        // `-n 3 /dev/sdb` meant three passes over the device before 0.4; now `3` is a path.
        let n_note = cli.number_after_n.as_deref().is_some_and(|number| {
            paths.iter().any(|path| path == number)
                && std::fs::symlink_metadata(number)
                    .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
        });
        crate::ui::refusal(Code::DevicesMixed, None, &mixed(n_note));
        print_advice(Platform::CURRENT, &[Hints::default()]);
        return run::stopped();
    };
    crate::ui::refusal(Code::Device, Some(path), &bad_link(path, link));
    run::stopped()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::stream::{ColorChoice, Env};

    #[test]
    fn mixed_devices_say_how_to_split_the_run() {
        let output = Output::decide(ColorChoice::Never, &Env::default(), false, None);
        assert_eq!(
            mixed(false).render(&output),
            "error: devices cannot be mixed with files\n  help: erase the devices and the files in separate runs\n"
        );
        assert_eq!(
            mixed(true).render(&output),
            format!(
                "error: devices cannot be mixed with files\n  note: {N_NOTE}\n  help: erase the devices and the files in separate runs\n"
            )
        );
    }

    #[test]
    fn a_link_that_names_no_usable_device_says_what_to_name_instead() {
        let output = Output::decide(ColorChoice::Never, &Env::default(), false, None);
        let link = Path::new("/dev/disk/by-id/../x");
        assert_eq!(
            bad_link(link, &BadLink::ToDevice).render(&output),
            "error: /dev/disk/by-id/../x is a symbolic link to a device, which is not followed\n  help: name the device path itself, for example /dev/sdb\n"
        );
        assert_eq!(
            bad_link(link, &BadLink::Dotted).render(&output),
            "error: /dev/disk/by-id/../x is a link under /dev/disk/ named with '..' or '.'\n  help: name it without '..' or '.'\n"
        );
        // a fixed text: the system's own text for a missing file differs on windows.
        let missing =
            std::io::Error::new(std::io::ErrorKind::NotFound, "no such file or directory");
        assert!(
            bad_link(link, &BadLink::Unresolved(missing))
                .render(&output)
                .starts_with("error: /dev/disk/by-id/../x: could not resolve device link: no such file or directory\n"),
        );
    }
}
