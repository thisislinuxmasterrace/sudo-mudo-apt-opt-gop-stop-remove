//! the btrfs and zfs snapshot counts, from bounded read-only `btrfs` and `zfs` queries. paths are
//! passed as arguments, never through a shell. a count is a hint about one subvolume or dataset;
//! older ancestry and other backups stay unknown.

use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::Command;

use super::target::Target;
use crate::advisory::Failure;

mod listing;
use listing::{btrfs_count, zfs_count};

/// the snapshot tool of a filesystem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Btrfs,
    Zfs,
}

impl Tool {
    /// the tool that counts the snapshots of a filesystem with this name, if any.
    pub(crate) fn of(filesystem: &str) -> Option<Self> {
        match filesystem {
            "btrfs" => Some(Self::Btrfs),
            "zfs" => Some(Self::Zfs),
            _ => None,
        }
    }
}

/// what a probe counted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Count {
    /// the direct snapshots of the target's btrfs subvolume.
    Btrfs(usize),
    /// the snapshots of the zfs dataset that holds the target.
    Zfs { dataset: String, count: usize },
}

impl Count {
    #[cfg_attr(
        not(target_os = "linux"),
        allow(dead_code, reason = "listed as a copy on linux only")
    )]
    pub(crate) fn count(&self) -> usize {
        match self {
            Self::Btrfs(count) | Self::Zfs { count, .. } => *count,
        }
    }

    /// the json `copies[].tool`.
    #[cfg_attr(
        not(target_os = "linux"),
        allow(dead_code, reason = "listed as a copy on linux only")
    )]
    pub(crate) fn tool(&self) -> &'static str {
        match self {
            Self::Btrfs(_) => "btrfs",
            Self::Zfs { .. } => "zfs",
        }
    }
}

/// a count, or why there is none.
pub(crate) type Probe = Result<Count, Failure>;

/// counts the snapshots of the subvolume or dataset that holds `path`.
pub(crate) fn probe(tool: Tool, path: &Path, target: &Target) -> Probe {
    match tool {
        Tool::Btrfs => btrfs_using(path, target, system_tool("btrfs")?.as_os_str()),
        Tool::Zfs => zfs(target, &system_tool("zfs")?),
    }
}

/// the tool from the system directories only (`advisory::system_tool`); a missing or untrusted one
/// is unavailable.
fn system_tool(name: &str) -> Result<std::path::PathBuf, Failure> {
    crate::advisory::system_tool(name).ok_or(Failure::Unavailable)
}

fn read(command: &mut Command) -> Result<String, Failure> {
    let (status, bytes) = crate::advisory::checked_output(command)?;
    if !status.success() {
        return Err(Failure::Unavailable);
    }
    String::from_utf8(bytes).map_err(|_| Failure::Unavailable)
}

fn btrfs_using(path: &Path, target: &Target, tool: &std::ffi::OsStr) -> Probe {
    let dir = target.directory(path).ok_or(Failure::Unavailable)?;
    // the child changes directory before exec closes the descriptor. both commands see
    // the same subvolume even if a parent directory moves between them.
    let directory = format!("/proc/self/fd/{}", dir.as_raw_fd());
    let query = |args: &[&str]| read(Command::new(tool).current_dir(&directory).args(args));
    let id = query(&["inspect-internal", "rootid", "."])?
        .trim()
        .parse()
        .map_err(|_| Failure::Unavailable)?;
    let output = query(&["subvolume", "list", "-a", "-u", "-q", "."])?;
    btrfs_count(id, &output)
        .map(Count::Btrfs)
        .ok_or(Failure::Unavailable)
}

/// counts the snapshots of the selected mount. `-d 1` lists only that dataset's
/// own snapshots, so those of its children never fill the output cap.
fn zfs(target: &Target, tool: &Path) -> Probe {
    let dataset = mounted_dataset(target).ok_or(Failure::Unavailable)?;
    let snapshots = read(
        Command::new(tool)
            .args(["list", "-H", "-t", "snapshot", "-o", "name", "-d", "1"])
            .arg(&dataset),
    )?;
    if mounted_dataset(target).as_ref() != Some(&dataset) {
        return Err(Failure::Unavailable);
    }
    Ok(Count::Zfs {
        count: zfs_count(&dataset, &snapshots).ok_or(Failure::Unavailable)?,
        dataset,
    })
}

/// the dataset of the open file's mount, named by the source of its mountinfo line. `zfs
/// list` would also offer datasets that are not mounted, such as other boot environments with the
/// same mountpoint.
fn mounted_dataset(target: &Target) -> Option<String> {
    let table = crate::storage::mountinfo::read_table().ok()?;
    let mount = crate::storage::mountinfo::entry_for_file(&table, &target.file)?;
    zfs_dataset(&mount, target.id.dev)
}

/// the dataset a mountinfo line names, when it is the zfs mount with the path's own device: the
/// line found by the path could be another mount, such as one stacked over it. a snapshot mounted
/// under `.zfs` has no snapshots of its own.
fn zfs_dataset(entry: &crate::storage::mountinfo::Entry, dev: u64) -> Option<String> {
    if entry.fs_type != "zfs" || entry.dev != format!("{}:{}", libc::major(dev), libc::minor(dev)) {
        return None;
    }
    let name = entry.source.to_str()?;
    (!name.is_empty() && !name.starts_with('-') && !name.contains('@')).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn btrfs_counts_only_rows_with_the_source_parent_uuid(
            id in 256_u64..4096,
            suffix in 0_u64..(1 << 48),
            direct in 0_usize..10,
            unrelated in 0_usize..10,
            source_first in any::<bool>(),
        ) {
            let source = format!("00000000-0000-0000-0000-{suffix:012x}");
            let other = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
            let source_row = format!("ID {id} gen 1 top level 5 parent_uuid - uuid {source} path live\n");
            let mut output = String::new();
            if source_first {
                output.push_str(&source_row);
            }
            for index in 0..direct + unrelated {
                let child_id = id + 1 + index as u64;
                let parent = if index < direct { source.as_str() } else { other };
                writeln!(
                    output,
                    "ID {child_id} gen 2 top level 5 uuid bbbbbbbb-bbbb-bbbb-bbbb-{index:012x} parent_uuid {parent} path snap {index}"
                ).unwrap();
            }
            if !source_first {
                output.push_str(&source_row);
            }
            prop_assert_eq!(btrfs_count(id, &output), Some(direct));
        }

        #[test]
        fn btrfs_rejects_unusable_source_rows(id in any::<u64>(), uuid in "[a-f0-9-]{1,35}") {
            let output = format!("ID {id} gen 1 top level 5 uuid {uuid} path live");
            prop_assert_eq!(btrfs_count(id, &output), None);
            let output = format!("ID {id} gen 1 top level 5 uuid");
            prop_assert_eq!(btrfs_count(id, &output), None);
        }

        #[test]
        fn zfs_takes_the_mounted_dataset_and_counts_only_its_snapshots(
            pool in "[a-z]{1,12}",
            component in "[a-z0-9]{1,12}",
            minor in 1_u32..4096,
            count in 0_usize..10,
            other_environment_first in any::<bool>(),
        ) {
            let dataset = format!("{pool}/{component}");
            // two boot environments share the mountpoint `/`; only the mounted one is in the table.
            let mut table = format!("30 1 0:{minor} / / rw - zfs {dataset} rw\n");
            if other_environment_first {
                table = format!("29 1 0:{} / / rw - ext4 /dev/sda1 rw\n{table}", minor + 1);
            }
            let entry = crate::storage::mountinfo::entry_for(table.as_bytes(), Path::new("/home/file")).unwrap();
            let dev = libc::makedev(0, minor);
            prop_assert_eq!(zfs_dataset(&entry, dev), Some(dataset.clone()));
            // another device is another mount, so the line does not name the path's dataset.
            prop_assert_eq!(zfs_dataset(&entry, libc::makedev(0, minor + 1)), None);

            let mut snapshots = format!("{dataset}/child@backup\n{dataset}-other@backup\n");
            for index in 0..count {
                writeln!(snapshots, "{dataset}@backup-{index}").unwrap();
            }
            prop_assert_eq!(zfs_count(&dataset, &snapshots), Some(count));
        }
    }

    #[test]
    fn zfs_names_no_dataset_for_another_filesystem_or_a_mounted_snapshot() {
        let entry = |line: &str| crate::storage::mountinfo::parse_line(line.as_bytes()).unwrap();
        let dev = libc::makedev(0, 50);
        for line in [
            "40 1 0:50 / /tank rw - ext4 tank rw",
            "40 1 0:50 / /tank/.zfs/snapshot/daily rw - zfs tank@daily rw",
            "40 1 0:50 / /tank rw - zfs -tank rw",
        ] {
            assert_eq!(zfs_dataset(&entry(line), dev), None, "{line}");
        }
        // a space in a dataset name is escaped in the table.
        assert_eq!(
            zfs_dataset(
                &entry("40 1 0:50 / /tank rw - zfs tank/my\\040data rw"),
                dev
            ),
            Some("tank/my data".to_owned())
        );
    }

    /// a fake `btrfs` in a private directory, written before any test of this process forks.
    #[cfg(unix)]
    fn fake_btrfs(dir: &Path, body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let tool = dir.join("btrfs");
        std::fs::write(&tool, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
        tool
    }

    /// a fork in a parallel test can briefly hold a fresh script open for writing (ETXTBSY), which
    /// looks like an unavailable tool; a persistent failure still fails the assertion.
    #[cfg(unix)]
    fn retried(run: impl Fn() -> Probe) -> Probe {
        for _ in 0..50 {
            match run() {
                Err(Failure::Unavailable) => {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                found => return found,
            }
        }
        run()
    }

    #[cfg(unix)]
    #[test]
    fn file_target_uses_containing_directory_for_listing() {
        let dir = tempfile::tempdir().unwrap();
        let tool = fake_btrfs(
            dir.path(),
            concat!(
                "[ -f ./file ] || exit 1\n",
                "if [ \"$1\" = inspect-internal ]; then printf '256\\n'; exit 0; fi\n",
                "[ -d \"$6\" ] || exit 1\n",
                "printf 'ID 256 gen 7 top level 5 parent_uuid - uuid aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa path live\\n'\n",
                "printf 'ID 258 gen 7 top level 5 parent_uuid aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa uuid bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb path snapshot\\n'\n",
            ),
        );
        let path = dir.path().join("file");
        std::fs::write(&path, b"contents").unwrap();
        for target in [&path, &dir.path().to_path_buf()] {
            let selected = Target::open(target).unwrap();
            assert_eq!(
                retried(|| btrfs_using(target, &selected, tool.as_os_str())),
                Ok(Count::Btrfs(1))
            );
        }
        assert_eq!(std::fs::read(path).unwrap(), b"contents");
    }

    #[test]
    fn both_btrfs_queries_use_the_open_directory_after_a_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        std::fs::create_dir(&live).unwrap();
        std::fs::write(live.join("marker"), "original").unwrap();
        let selected = Target::open(&live).unwrap();
        std::fs::rename(&live, dir.path().join("moved")).unwrap();
        std::fs::create_dir(&live).unwrap();
        let tool = fake_btrfs(
            dir.path(),
            concat!(
                "[ -f ./marker ] || exit 1\n",
                "if [ \"$1\" = inspect-internal ]; then printf '256\\n'; exit 0; fi\n",
                "printf 'ID 256 gen 7 top level 5 parent_uuid - uuid aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa path moved\\n'\n",
            ),
        );
        assert_eq!(
            retried(|| btrfs_using(&live, &selected, tool.as_os_str())),
            Ok(Count::Btrfs(0))
        );
        assert!(!selected.still_at(&live));
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_that_hangs_is_a_timeout_and_a_flood_is_too_large() {
        let dir = tempfile::tempdir().unwrap();
        let hang = fake_btrfs(dir.path(), "exec sleep 5\n");
        let selected = Target::open(dir.path()).unwrap();
        assert_eq!(
            retried(|| btrfs_using(dir.path(), &selected, hang.as_os_str())),
            Err(Failure::Timeout)
        );
        // no script file: running a freshly written executable races with forks in parallel tests.
        assert_eq!(
            read(Command::new("sh").args(["-c", "head -c 70000 /dev/zero"])),
            Err(Failure::TooLarge)
        );
        assert_eq!(
            btrfs_using(
                dir.path(),
                &selected,
                std::ffi::OsStr::new("mudo-missing-tool")
            ),
            Err(Failure::Unavailable)
        );
    }

    #[test]
    fn snapshots_are_bound_to_source_uuid_not_nearby_subvolumes() {
        let source = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let output = format!(
            "ID 256 gen 1 parent 5 top level 5 uuid {source} parent_uuid - path live\nID 257 gen 2 parent 5 top level 5 uuid bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb parent_uuid {source} path snap one\nID 258 gen 2 parent 5 top level 5 uuid cccccccc-cccc-cccc-cccc-cccccccccccc parent_uuid dddddddd-dddd-dddd-dddd-dddddddddddd path unrelated\n"
        );
        assert_eq!(btrfs_count(256, &output), Some(1));
        assert!(btrfs_count(5, &output).is_none());
        assert!(btrfs_count(256, "unrecognized output").is_none());
        assert_eq!(Tool::of("btrfs"), Some(Tool::Btrfs));
        assert_eq!(Tool::of("zfs"), Some(Tool::Zfs));
        assert_eq!(Tool::of("ext4"), None);
    }
}
