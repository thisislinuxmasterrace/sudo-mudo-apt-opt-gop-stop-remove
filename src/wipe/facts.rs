//! the data journal modes of ext3 and ext4, and the ext name of a linux mount, which the verdict
//! of a target reads.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum JournalMode {
    FullData,
    Ordered,
    Writeback,
}

#[cfg(target_os = "linux")]
pub(crate) fn linux_filesystem_name(
    filesystem: Option<String>,
    mounted_as: Option<&str>,
) -> Option<String> {
    // ext2, ext3 and ext4 share a statfs magic number.
    match (filesystem.as_deref(), mounted_as) {
        (Some("ext4"), Some(name @ ("ext2" | "ext3"))) => Some(name.to_owned()),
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
            linux_filesystem_name(Some("ext4".to_owned()), Some("ext3")).as_deref(),
            Some("ext3")
        );
        assert_eq!(
            linux_filesystem_name(Some("ext4".to_owned()), Some("ext4")).as_deref(),
            Some("ext4")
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
