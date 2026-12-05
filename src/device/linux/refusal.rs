//! the refusals of a linux device in the `error:`/`note:`/`help:` shape: what is in use, what the
//! kernel reports about the medium, and the names that are not a disk or partition. each refusal
//! that `--i-know-what-i-am-doing` lifts ends with the one bypass hint, except a mounted target,
//! whose files or free space are what can be erased instead.

use std::path::Path;

use crate::EXIT_STOPPED;
use crate::card::free_space_command;
use crate::device::refusal::PARTITION_NOTE;
use crate::run::refusal::BYPASS;
use crate::ui::error::{Error, Help, Message};
use crate::ui::shown;

use super::facts::Problem;
use super::target::Target;

/// what is wrong, named from the target: `<target> is ...` for the device itself, `<target>:
/// /dev/<name> is ...` for one of its partitions or a partition's disk.
fn what(target: &Target, problem: &Problem) -> Message {
    let start = Message::path(&target.shown);
    let member = |name: &str, text: String| {
        if name == target.name {
            start.clone().and_text(format!(" {text}"))
        } else {
            start
                .clone()
                .and_text(": ")
                .and_path(&Path::new("/dev").join(name))
                .and_text(format!(" {text}"))
        }
    };
    match problem {
        Problem::Mounted(name, point) if *name == target.name && target.partition => start
            .clone()
            .and_text(format!(
                " is a partition of /dev/{}, mounted at ",
                target.disk_name()
            ))
            .and_path(point),
        Problem::Mounted(name, point) => member(name, "is mounted at".to_owned())
            .and_text(" ")
            .and_path(point),
        Problem::Swap(name) => member(name, "is in use as swap".to_owned()),
        Problem::Holder(name, holder) => member(name, format!("is in use by {holder}")),
        Problem::MultiDeviceFs(fstype, point) => start
            .and_text(format!(": {fstype} is mounted at "))
            .and_path(point)
            .and_text(format!(", and {fstype} can span several devices")),
        Problem::Untrusted(reason) => start.and_text(format!(
            " is not known to be a hard disk ({reason}; the reported type cannot be trusted)"
        )),
        Problem::RemovableFlash(text) => start.and_text(format!(
            " is a usb stick, memory card or other removable flash drive (queue/rotational is {})",
            crate::ui::shown_str(text)
        )),
        Problem::NotRotational(text) => start.and_text(format!(
            " is not known to be a hard disk (queue/rotational is {})",
            crate::ui::shown_str(text)
        )),
    }
}

/// the refusal of `target` for `problem`.
pub(super) fn problem(target: &Target, problem: &Problem) -> Error {
    let error = Error::new(EXIT_STOPPED, what(target, problem));
    match problem {
        // the device itself is mounted: its files or its free space can be erased instead.
        Problem::Mounted(name, point) if *name == target.name => {
            let error = if target.partition {
                error.with_note(Message::text(PARTITION_NOTE))
            } else {
                error
            };
            error.with_help(
                Help::fix(Message::text("erase its files, or its free space:"))
                    .then_command(free_space_command(&shown(point))),
            )
        }
        Problem::MultiDeviceFs(fstype, point) => {
            // the filesystem's own tool lists its devices; it is named, never run.
            let lists = match fstype.as_str() {
                "btrfs" => format!(
                    "; sudo btrfs filesystem show {} lists its devices",
                    crate::explain::shell_word(&shown(point))
                ),
                "zfs" => "; zpool status lists the devices of every pool".to_owned(),
                _ => String::new(),
            };
            error
                .with_note(Message::text(format!(
                    "a filesystem of several devices may use this one, and the mount table does not show all of them{lists}"
                )))
                .with_help(Help::fix(Message::text(BYPASS)))
        }
        // no drive-level erase to point to, and an overwrite misses the spare blocks: what is left
        // is the medium itself, so there is no bypass hint either.
        Problem::RemovableFlash(_) => error
            .with_note(Message::text(
                "an overwrite does not reach its spare blocks, and such drives rarely have an erase of their own",
            ))
            .with_help(Help::fix(Message::text(
                "if the data is sensitive, destroy the drive, and encrypt the next one before use",
            ))),
        // the drive's own erase is no way to erase a partition, so a partition is told what it takes.
        Problem::Untrusted(_) | Problem::NotRotational(_) => error
            .with_note(Message::text(if target.partition {
                "an overwrite does not reach the spare blocks of a flash drive; the drive's own erase can, but it erases the whole drive, including other partitions"
            } else {
                "an overwrite does not reach the spare blocks of a flash drive; the drive's own erase can"
            }))
            .with_help(Help::fix(Message::text(BYPASS))),
        Problem::Mounted(..) | Problem::Swap(_) | Problem::Holder(..) => {
            error.with_help(Help::fix(Message::text(BYPASS)))
        }
    }
}

/// the warning that `--i-know-what-i-am-doing` let `problem` through.
pub(super) fn lifted(target: &Target, problem: &Problem) -> String {
    format!(
        "{}, erasing it because --i-know-what-i-am-doing was given",
        what(target, problem)
    )
}

/// a name that is not a block device, such as `/dev/null`.
pub(super) fn not_block(path: &Path) -> Error {
    Error::new(
        EXIT_STOPPED,
        Message::path(path).and_text(" is not a block device"),
    )
    .with_note(Message::text(
        "only whole disks and partitions are erased as devices",
    ))
}

/// device-mapper, md and loop devices, which no option lets through.
pub(super) fn virtual_device(path: &Path) -> Error {
    Error::new(
        EXIT_STOPPED,
        Message::path(path).and_text(" is a virtual device (device-mapper, md or loop)"),
    )
    .with_help(Help::fix(Message::text(
        "erase the disk or partition under it",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::NAME;
    use crate::ui::stream::{ColorChoice, Env, Output};
    use std::path::PathBuf;

    fn lines(error: &Error) -> String {
        let output = Output::decide(ColorChoice::Never, &Env::default(), false, None);
        error.render(&output)
    }

    fn target(shown: &str, name: &str, partition: bool) -> Target {
        let disk = "/sys/devices/pci/block/sdb";
        Target {
            shown: PathBuf::from(shown),
            typed: shown.to_owned(),
            path: PathBuf::from(format!("/dev/{name}")),
            name: name.to_owned(),
            sys: if partition {
                PathBuf::from(format!("{disk}/{name}"))
            } else {
                PathBuf::from(disk)
            },
            partition,
            rdev: 0,
        }
    }

    #[test]
    fn a_mounted_partition_points_to_its_files_and_free_space() {
        let part = target("/dev/sdb1", "sdb1", true);
        let mounted = Problem::Mounted("sdb1".to_owned(), PathBuf::from("/mnt/usb"));
        assert_eq!(
            lines(&problem(&part, &mounted)),
            format!(
                "error: /dev/sdb1 is a partition of /dev/sdb, mounted at /mnt/usb\n  note: {PARTITION_NOTE}\n  help: erase its files, or its free space:\n    {NAME} free-space /mnt/usb\n"
            )
        );
        let disk = target("/dev/sdb", "sdb", false);
        let raw = Problem::Mounted("sdb".to_owned(), PathBuf::from("/mnt/raw"));
        assert!(lines(&problem(&disk, &raw)).starts_with(
            "error: /dev/sdb is mounted at /mnt/raw\n  help: erase its files, or its free space:\n"
        ));
    }

    #[test]
    fn what_another_name_uses_is_named_after_the_target_with_the_bypass() {
        let disk = target("/dev/disk/by-id/ata-x", "sdb", false);
        let cases = [
            (
                Problem::Mounted("sdb1".to_owned(), PathBuf::from("/mnt/x")),
                "error: /dev/disk/by-id/ata-x: /dev/sdb1 is mounted at /mnt/x\n",
            ),
            (
                Problem::Swap("sdb2".to_owned()),
                "error: /dev/disk/by-id/ata-x: /dev/sdb2 is in use as swap\n",
            ),
            (
                Problem::Holder("sdb".to_owned(), "dm-0".to_owned()),
                "error: /dev/disk/by-id/ata-x is in use by dm-0\n",
            ),
        ];
        for (problem_, first) in cases {
            assert_eq!(
                lines(&problem(&disk, &problem_)),
                format!("{first}  help: {BYPASS}\n")
            );
        }
    }

    #[test]
    fn the_medium_and_shared_filesystems_say_why_with_the_bypass() {
        let disk = target("/dev/sdb", "sdb", false);
        let flash = lines(&problem(&disk, &Problem::NotRotational("0".to_owned())));
        assert_eq!(
            flash,
            format!(
                "error: /dev/sdb is not known to be a hard disk (queue/rotational is 0)\n  note: an overwrite does not reach the spare blocks of a flash drive; the drive's own erase can\n  help: {BYPASS}\n"
            )
        );
        let usb = lines(&problem(&disk, &Problem::Untrusted("usb transport")));
        assert!(usb.starts_with(
            "error: /dev/sdb is not known to be a hard disk (usb transport; the reported type cannot be trusted)\n"
        ));
        let shared = lines(&problem(
            &disk,
            &Problem::MultiDeviceFs("btrfs".to_owned(), PathBuf::from("/home")),
        ));
        assert!(shared.starts_with(
            "error: /dev/sdb: btrfs is mounted at /home, and btrfs can span several devices\n  note: "
        ));
        assert!(
            shared.contains("; sudo btrfs filesystem show /home lists its devices\n"),
            "{shared}"
        );
        assert!(shared.ends_with(&format!("  help: {BYPASS}\n")));
        let pool = lines(&problem(
            &disk,
            &Problem::MultiDeviceFs("zfs".to_owned(), PathBuf::from("/tank")),
        ));
        assert!(
            pool.contains("; zpool status lists the devices of every pool\n"),
            "{pool}"
        );
    }

    #[test]
    fn a_usb_stick_is_told_what_works_and_gets_no_bypass_hint() {
        let disk = target("/dev/sdc", "sdc", false);
        assert_eq!(
            lines(&problem(&disk, &Problem::RemovableFlash("0".to_owned()))),
            "error: /dev/sdc is a usb stick, memory card or other removable flash drive (queue/rotational is 0)\n  note: an overwrite does not reach its spare blocks, and such drives rarely have an erase of their own\n  help: if the data is sensitive, destroy the drive, and encrypt the next one before use\n"
        );
    }

    #[test]
    fn a_flash_partition_is_told_that_the_drives_own_erase_takes_the_whole_drive() {
        let part = target("/dev/sdb1", "sdb1", true);
        assert_eq!(
            lines(&problem(&part, &Problem::NotRotational("0".to_owned()))),
            format!(
                "error: /dev/sdb1 is not known to be a hard disk (queue/rotational is 0)\n  note: an overwrite does not reach the spare blocks of a flash drive; the drive's own erase can, but it erases the whole drive, including other partitions\n  help: {BYPASS}\n"
            )
        );
    }

    #[test]
    fn a_lifted_refusal_is_one_warning_line() {
        let disk = target("/dev/sdb", "sdb", false);
        let mounted = Problem::Mounted("sdb1".to_owned(), PathBuf::from("/mnt/x"));
        assert_eq!(
            lifted(&disk, &mounted),
            "/dev/sdb: /dev/sdb1 is mounted at /mnt/x, erasing it because --i-know-what-i-am-doing was given"
        );
    }

    #[test]
    fn names_that_are_no_disk_say_what_is_erased() {
        assert_eq!(
            lines(&not_block(Path::new("/dev/null"))),
            "error: /dev/null is not a block device\n  note: only whole disks and partitions are erased as devices\n"
        );
        assert_eq!(
            lines(&virtual_device(Path::new("/dev/dm-0"))),
            "error: /dev/dm-0 is a virtual device (device-mapper, md or loop)\n  help: erase the disk or partition under it\n"
        );
    }
}
