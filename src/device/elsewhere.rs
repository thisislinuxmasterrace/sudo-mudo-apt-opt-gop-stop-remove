//! a device named where devices are not erased: macos and windows. it is told apart by its name
//! alone, so nothing is opened to refuse it, and a whole disk gets the system's own way to erase it.
#![cfg_attr(
    target_os = "linux",
    allow(
        dead_code,
        reason = "linux erases devices; the tests check the other systems"
    )
)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use super::advice::{Hints, Platform};
use super::refusal::{PARTITION_NOTE, print_advice};
use crate::card::free_space_preview;
use crate::document::Code;
use crate::ui::error::{Error, Help, Message};
use crate::{EXIT_STOPPED, run};

/// what this system erases instead of a disk.
const ONLY_FILES: &str = "only files, trees and free space are erased here";

/// what a device path names, read from the name alone.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Named {
    WholeDisk,
    /// a partition of the disk named here.
    Partition(String),
    /// a windows volume, with the root of its drive.
    Volume(String),
    /// anything else under the device names, such as `/dev/null`.
    Other,
}

/// `/dev/disk4` and `/dev/rdisk4` are whole disks on macos, `/dev/disk4s1` one of their
/// partitions; `\\.\PhysicalDrive1` is a whole disk on windows, `\\.\Harddisk1Partition2` one of
/// its partitions and `\\.\D:` a volume.
fn named(platform: Platform, path: &str) -> Named {
    match platform {
        Platform::Mac => mac_name(path),
        Platform::Windows => windows_name(path),
        Platform::Linux | Platform::Other => Named::Other,
    }
}

/// the leading digits of `text` and the rest, when there is at least one digit.
fn digits(text: &str) -> Option<(&str, &str)> {
    let end = text
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(text.len());
    (end > 0).then(|| text.split_at(end))
}

fn mac_name(path: &str) -> Named {
    let Some(name) = path.strip_prefix("/dev/") else {
        return Named::Other;
    };
    let name = name.strip_prefix('r').unwrap_or(name);
    let Some((number, mut rest)) = name.strip_prefix("disk").and_then(digits) else {
        return Named::Other;
    };
    if rest.is_empty() {
        return Named::WholeDisk;
    }
    // apfs volumes add a level: `disk3s1s1`.
    while let Some((_, after)) = rest.strip_prefix('s').and_then(digits) {
        rest = after;
    }
    if rest.is_empty() {
        Named::Partition(format!("/dev/disk{number}"))
    } else {
        Named::Other
    }
}

fn windows_name(path: &str) -> Named {
    let Some(name) = path.strip_prefix(r"\\.\") else {
        return Named::Other;
    };
    // `\\.\D:\` is written for the volume as often as `\\.\D:`.
    let name = name.strip_suffix('\\').unwrap_or(name);
    let lower = name.to_ascii_lowercase();
    if let Some((_, "")) = lower.strip_prefix("physicaldrive").and_then(digits) {
        return Named::WholeDisk;
    }
    if let Some((disk, rest)) = lower.strip_prefix("harddisk").and_then(digits)
        && let Some((_, "")) = rest.strip_prefix("partition").and_then(digits)
    {
        return Named::Partition(format!(r"\\.\PhysicalDrive{disk}"));
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(letter), Some(':'), None) if letter.is_ascii_alphabetic() => {
            Named::Volume(format!("{}:\\", letter.to_ascii_uppercase()))
        }
        _ => Named::Other,
    }
}

/// the refusal of one device, and whether the advice follows it: only a whole disk gets it, since
/// a whole drive is what the advice erases.
fn refusal(platform: Platform, path: &Path) -> (Error, bool) {
    let error = |text: &str| Error::new(EXIT_STOPPED, Message::path(path).and_text(text));
    match named(platform, &crate::ui::shown(path)) {
        Named::WholeDisk => (
            error(" is a whole disk").with_note(Message::text(ONLY_FILES)),
            true,
        ),
        Named::Partition(disk) => (
            error(&format!(" is a partition of {disk}"))
                .with_note(Message::text(PARTITION_NOTE))
                .with_help(
                    Help::fix(Message::text(
                        "find the mount or drive letter in docs/devices.md. in your terminal, change to a folder on that volume to preview unused space only:",
                    ))
                    .then_command(free_space_preview()),
                ),
            false,
        ),
        Named::Volume(root) => (
            error(" is a volume")
                .with_note(Message::text(ONLY_FILES))
                .with_help(
                    Help::fix(Message::text(format!(
                        "to preview unused space only, change to a folder on {root} in your terminal, then run:"
                    )))
                    .then_command(free_space_preview()),
                ),
            false,
        ),
        Named::Other => (
            error(" is a device, not a file").with_note(Message::text(ONLY_FILES)),
            false,
        ),
    }
}

/// refuses every device of the run, then gives the advice once.
pub(super) fn refuse(paths: &[PathBuf]) -> ExitCode {
    let mut advice = false;
    for path in paths {
        let (error, whole) = refusal(Platform::CURRENT, path);
        crate::ui::refusal(Code::Device, Some(path), &error);
        advice |= whole;
    }
    if advice {
        print_advice(Platform::CURRENT, &[Hints::default()]);
    }
    run::stopped()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::NAME;
    use crate::ui::stream::{ColorChoice, Env, Output};

    fn lines(error: &Error) -> String {
        let output = Output::decide(ColorChoice::Never, &Env::default(), false, None);
        error.render(&output)
    }

    #[test]
    fn mac_names_tell_disks_from_their_partitions() {
        let mac = |path| named(Platform::Mac, path);
        assert_eq!(mac("/dev/disk4"), Named::WholeDisk);
        assert_eq!(mac("/dev/rdisk12"), Named::WholeDisk);
        assert_eq!(
            mac("/dev/disk4s1"),
            Named::Partition("/dev/disk4".to_owned())
        );
        assert_eq!(
            mac("/dev/rdisk3s1s1"),
            Named::Partition("/dev/disk3".to_owned())
        );
        for other in [
            "/dev/null",
            "/dev/disk",
            "/dev/disks1",
            "/dev/disk4x",
            "/tmp/disk4",
        ] {
            assert_eq!(mac(other), Named::Other, "{other}");
        }
        assert_eq!(named(Platform::Linux, "/dev/sdb"), Named::Other);
    }

    #[test]
    fn windows_names_tell_drives_partitions_and_volumes() {
        let windows = |path| named(Platform::Windows, path);
        assert_eq!(windows(r"\\.\PhysicalDrive1"), Named::WholeDisk);
        assert_eq!(windows(r"\\.\physicaldrive10"), Named::WholeDisk);
        assert_eq!(
            windows(r"\\.\Harddisk1Partition2"),
            Named::Partition(r"\\.\PhysicalDrive1".to_owned())
        );
        assert_eq!(windows(r"\\.\d:"), Named::Volume(r"D:\".to_owned()));
        assert_eq!(windows(r"\\.\D:\"), Named::Volume(r"D:\".to_owned()));
        for other in [
            r"\\.\COM1",
            r"\\.\PhysicalDrive",
            r"\\.\PhysicalDrive1x",
            r"\\.\D:x",
        ] {
            assert_eq!(windows(other), Named::Other, "{other}");
        }
    }

    #[test]
    fn a_whole_disk_is_refused_with_the_advice() {
        let (error, advice) = refusal(Platform::Mac, Path::new("/dev/disk4"));
        assert!(advice);
        assert_eq!(
            lines(&error),
            format!("error: /dev/disk4 is a whole disk\n  note: {ONLY_FILES}\n")
        );
        let (error, advice) = refusal(Platform::Windows, Path::new(r"\\.\PhysicalDrive1"));
        assert!(advice);
        assert!(lines(&error).starts_with("error: \\\\.\\PhysicalDrive1 is a whole disk\n"));
    }

    #[test]
    fn a_partition_or_a_volume_points_to_its_files_and_free_space() {
        let (error, advice) = refusal(Platform::Mac, Path::new("/dev/disk4s1"));
        assert!(!advice);
        assert_eq!(
            lines(&error),
            format!(
                "error: /dev/disk4s1 is a partition of /dev/disk4\n  note: {PARTITION_NOTE}\n  help: find the mount or drive letter in docs/devices.md. in your terminal, change to a folder on that volume to preview unused space only:\n    {NAME} free-space -n .\n"
            )
        );
        let (error, advice) = refusal(Platform::Windows, Path::new(r"\\.\D:"));
        assert!(!advice);
        assert_eq!(
            lines(&error),
            format!(
                "error: \\\\.\\D: is a volume\n  note: {ONLY_FILES}\n  help: to preview unused space only, change to a folder on D:\\ in your terminal, then run:\n    {NAME} free-space -n .\n"
            )
        );
        let (error, advice) = refusal(Platform::Mac, Path::new("/dev/null"));
        assert!(!advice);
        assert_eq!(
            lines(&error),
            format!("error: /dev/null is a device, not a file\n  note: {ONLY_FILES}\n")
        );
    }
}
