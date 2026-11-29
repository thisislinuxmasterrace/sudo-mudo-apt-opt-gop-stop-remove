//! read-only observations of the volume a selected directory would fill.

use super::Directory;
use crate::storage::facts::{Evidence, VolumeFacts, volume_of_open_directory};
use crate::storage::{self, Encryption, Kind, Medium};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum JournalMode {
    FullData,
    Ordered,
    Writeback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WriteLayout {
    CopyOnWrite,
    LogStructured,
    Journaled(JournalMode),
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct WipeVolumeFacts {
    pub(crate) filesystem: Option<String>,
    pub(crate) class: Option<Kind>,
    pub(crate) layout: Option<WriteLayout>,
    pub(crate) medium: Medium,
    pub(crate) encryption: Encryption,
    pub(crate) volume: VolumeFacts,
    pub(crate) free_bytes: Option<u64>,
    pub(crate) reserved_bytes: Option<u64>,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "reserved for future user-facing reporting")
)]
pub(crate) fn inspect(directory: &Directory) -> WipeVolumeFacts {
    let file = &directory.file;
    let filesystem = storage::opened_filesystem_name(file);
    let volume = volume_of_open_directory(file);
    let class = filesystem.as_deref().map(storage::classify);
    #[cfg(target_os = "linux")]
    let (linux_medium, encryption, options) = linux_facts(file, filesystem.as_deref());
    #[cfg(not(target_os = "linux"))]
    let (linux_medium, encryption, options) =
        (Medium::Unknown, Encryption::NotChecked, None::<String>);
    let medium = if matches!(volume.solid_state, Evidence::Reported { .. }) {
        Medium::Flash
    } else {
        linux_medium
    };
    let layout = filesystem
        .as_deref()
        .and_then(|name| write_layout(name, options.as_deref()));
    #[cfg(unix)]
    let (free_bytes, reserved_bytes) = storage::free_and_reserved_bytes_of_open(file);
    #[cfg(windows)]
    let (free_bytes, reserved_bytes) = (directory.free_bytes(), None);
    WipeVolumeFacts {
        filesystem,
        class,
        layout,
        medium,
        encryption,
        volume,
        free_bytes,
        reserved_bytes,
    }
}

#[cfg(target_os = "linux")]
fn linux_facts(
    file: &std::fs::File,
    filesystem: Option<&str>,
) -> (Medium, Encryption, Option<String>) {
    use std::os::fd::AsRawFd;
    use std::path::PathBuf;

    let retained = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    let medium = storage::assessment_medium(&retained);
    let encryption = storage::assessment_encryption(&retained, filesystem);
    let options = retained.canonicalize().ok().and_then(|path| {
        let table = storage::mountinfo::read_table().ok()?;
        let entry = storage::mountinfo::entry_for(&table, &path)?;
        (Some(entry.fs_type.as_str()) == filesystem).then_some(entry.options)
    });
    (medium, encryption, options)
}

fn write_layout(filesystem: &str, options: Option<&str>) -> Option<WriteLayout> {
    match filesystem {
        "f2fs" | "nilfs2" | "ubifs" => Some(WriteLayout::LogStructured),
        "ext3" | "ext4" => journal_mode(options?).map(WriteLayout::Journaled),
        _ if storage::classify(filesystem) == Kind::CopyOnWrite => Some(WriteLayout::CopyOnWrite),
        _ => None,
    }
}

fn journal_mode(options: &str) -> Option<JournalMode> {
    let mut mode = None;
    for value in options
        .split(',')
        .filter_map(|option| option.strip_prefix("data="))
    {
        let observed = match value {
            "journal" => JournalMode::FullData,
            "ordered" => JournalMode::Ordered,
            "writeback" => JournalMode::Writeback,
            _ => return None,
        };
        if mode.is_some_and(|mode| mode != observed) {
            return None;
        }
        mode = Some(observed);
    }
    mode
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_distinguishes_cow_log_structure_and_reported_journal_modes() {
        assert_eq!(write_layout("btrfs", None), Some(WriteLayout::CopyOnWrite));
        assert_eq!(write_layout("f2fs", None), Some(WriteLayout::LogStructured));
        for (options, mode) in [
            ("rw,data=journal", JournalMode::FullData),
            ("data=ordered,discard", JournalMode::Ordered),
            ("data=writeback", JournalMode::Writeback),
        ] {
            assert_eq!(
                write_layout("ext4", Some(options)),
                Some(WriteLayout::Journaled(mode))
            );
        }
        for options in [
            None,
            Some("rw"),
            Some("data=other"),
            Some("data=journal,data=ordered"),
        ] {
            assert_eq!(write_layout("ext4", options), None);
        }
        assert_eq!(write_layout("xfs", Some("data=journal")), None);
    }

    #[test]
    fn observations_follow_an_open_directory_after_rename() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("original");
        let moved = scratch.path().join("moved");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("sentinel"), b"preserved").unwrap();
        let directory = Directory::open(&path, false).unwrap();
        let before = inspect(&directory);
        assert!(before.filesystem.is_some());
        assert!(before.free_bytes.is_some());
        assert!(before.volume.volume.is_some());
        std::fs::rename(&path, &moved).unwrap();
        assert!(!path.exists());
        let after = inspect(&directory);
        assert_eq!(after.filesystem, before.filesystem);
        assert_eq!(after.volume.volume, before.volume.volume);
        assert_eq!(after.class, before.class);
        assert!(after.free_bytes.is_some());
        assert_eq!(std::fs::read(moved.join("sentinel")).unwrap(), b"preserved");
    }
}
