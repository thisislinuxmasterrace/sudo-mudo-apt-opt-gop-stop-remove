//! the data journal modes of ext3 and ext4, and the ext name of a linux mount, which the verdict
//! of a target reads.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum JournalMode {
    FullData,
    Ordered,
    Writeback,
}

/// the name of a linux filesystem from its statfs name and its mount line. ext2, ext3 and ext4
/// share a statfs magic number; a windows drive under wsl is `drvfs` (wsl 1) or a 9p mount whose
/// options name `aname=drvfs` (wsl 2).
#[cfg(target_os = "linux")]
pub(crate) fn linux_filesystem_name(
    filesystem: Option<String>,
    mounted_as: Option<&str>,
    options: Option<&str>,
) -> Option<String> {
    let drvfs = || {
        options.is_some_and(|options| {
            options
                .split([',', ';'])
                .any(|option| option == "aname=drvfs")
        })
    };
    match (filesystem.as_deref(), mounted_as) {
        (Some("ext4"), Some(name @ ("ext2" | "ext3"))) => Some(name.to_owned()),
        (_, Some("drvfs")) => Some("drvfs".to_owned()),
        (Some("9p") | None, Some("9p")) if drvfs() => Some("drvfs".to_owned()),
        _ => filesystem,
    }
}

/// the `data=` mode in comma separated mount options, `None` when it is absent, unknown or given
/// twice with different values.
#[cfg_attr(
    not(any(target_os = "linux", test)),
    allow(dead_code, reason = "read from linux mounts only")
)]
pub(crate) fn journal_mode(options: &str) -> Option<JournalMode> {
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

    #[cfg(target_os = "linux")]
    #[test]
    fn ext3_mount_identity_refines_the_shared_filesystem_magic() {
        assert_eq!(
            linux_filesystem_name(Some("ext4".to_owned()), Some("ext3"), None).as_deref(),
            Some("ext3")
        );
        assert_eq!(
            linux_filesystem_name(Some("ext4".to_owned()), Some("ext4"), None).as_deref(),
            Some("ext4")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_windows_drive_under_wsl_is_drvfs() {
        let wsl2 = "rw,dirsync,aname=drvfs;path=C:\\;uid=1000;gid=1000;symlinkroot=/mnt/,mmap,access=client,msize=65536,trans=fd,rfd=5,wfd=5";
        assert_eq!(
            linux_filesystem_name(Some("9p".to_owned()), Some("9p"), Some(wsl2)).as_deref(),
            Some("drvfs")
        );
        assert_eq!(
            linux_filesystem_name(Some("9p".to_owned()), Some("drvfs"), Some("rw")).as_deref(),
            Some("drvfs")
        );
        // another 9p share stays 9p.
        assert_eq!(
            linux_filesystem_name(Some("9p".to_owned()), Some("9p"), Some("rw,trans=virtio"))
                .as_deref(),
            Some("9p")
        );
        assert_eq!(
            linux_filesystem_name(Some("9p".to_owned()), Some("9p"), Some("aname=drvfsx"))
                .as_deref(),
            Some("9p")
        );
    }

    #[test]
    fn journal_modes_are_read_only_when_they_agree() {
        for (options, mode) in [
            ("rw,data=journal", JournalMode::FullData),
            ("data=ordered,discard", JournalMode::Ordered),
            ("data=writeback", JournalMode::Writeback),
            ("data=journal,data=journal", JournalMode::FullData),
        ] {
            assert_eq!(journal_mode(options), Some(mode), "{options}");
        }
        for options in ["", "rw", "data=other", "data=journal,data=ordered"] {
            assert_eq!(journal_mode(options), None, "{options}");
        }
    }
}
