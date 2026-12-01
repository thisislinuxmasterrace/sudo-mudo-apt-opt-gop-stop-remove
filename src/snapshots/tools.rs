//! the btrfs and zfs snapshot counts, from bounded read-only `btrfs` and `zfs` queries. paths are
//! passed as arguments, never through a shell. a count is a hint about one subvolume or dataset;
//! older ancestry and other backups stay unknown.

use std::path::Path;
use std::process::Command;

use crate::advisory::Failure;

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

    /// the advice text after `snapshots: <path>: `.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Btrfs(0) => {
                "no direct snapshots of its btrfs subvolume found; older snapshot ancestry is unknown"
                    .to_owned()
            }
            Self::Btrfs(count) => format!(
                "{} of its btrfs subvolume may keep older versions; remove them first",
                crate::ui::count(*count as u64, "direct snapshot", "direct snapshots")
            ),
            Self::Zfs { dataset, count: 0 } => format!("no snapshots of zfs dataset {dataset} found"),
            Self::Zfs { dataset, count } => format!(
                "{} of zfs dataset {dataset} may keep older versions; remove them first",
                crate::ui::count(*count as u64, "snapshot", "snapshots")
            ),
        }
    }
}

/// a count, or why there is none.
pub(crate) type Probe = Result<Count, Failure>;

/// counts the snapshots of the subvolume or dataset that holds `path`.
pub(crate) fn probe(tool: Tool, path: &Path) -> Probe {
    match tool {
        Tool::Btrfs => btrfs_using(path, std::ffi::OsStr::new("btrfs")),
        Tool::Zfs => zfs(path),
    }
}

/// the advice text for a probe without a count.
pub(crate) fn describe_failure(failure: Failure) -> &'static str {
    match failure {
        Failure::TooLarge => "could not check: output too large",
        Failure::Timeout => "could not check: the tool timed out",
        Failure::Unavailable => {
            "could not check: the tool is unavailable or did not identify the storage"
        }
    }
}

fn read(command: &mut Command) -> Result<String, Failure> {
    let (status, bytes) = crate::advisory::checked_output(command)?;
    if !status.success() {
        return Err(Failure::Unavailable);
    }
    String::from_utf8(bytes).map_err(|_| Failure::Unavailable)
}

fn btrfs_using(path: &Path, tool: &std::ffi::OsStr) -> Probe {
    let path = std::path::absolute(path).map_err(|_| Failure::Unavailable)?;
    let meta = std::fs::symlink_metadata(&path).map_err(|_| Failure::Unavailable)?;
    let directory = if meta.is_dir() {
        path.as_path()
    } else if meta.is_file() {
        path.parent().ok_or(Failure::Unavailable)?
    } else {
        return Err(Failure::Unavailable);
    };
    let id: u64 = read(
        Command::new(tool)
            .args(["inspect-internal", "rootid"])
            .arg(&path),
    )?
    .trim()
    .parse()
    .map_err(|_| Failure::Unavailable)?;
    let output = read(
        Command::new(tool)
            .args(["subvolume", "list", "-a", "-u", "-q"])
            .arg(directory),
    )?;
    btrfs_count(id, &output)
        .map(Count::Btrfs)
        .ok_or(Failure::Unavailable)
}

fn btrfs_count(id: u64, output: &str) -> Option<usize> {
    let fields: Vec<Vec<&str>> = output
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    let value = |fields: &[&str], key: &str| {
        fields
            .windows(2)
            .find(|pair| pair[0] == key)
            .map(|pair| pair[1].to_owned())
    };
    let source = fields
        .iter()
        .find(|row| value(row, "ID").as_deref().and_then(|s| s.parse().ok()) == Some(id))?;
    let uuid = value(source, "uuid")?;
    if uuid.len() != 36 || uuid == "-" {
        return None;
    }
    Some(
        fields
            .iter()
            .filter(|row| value(row, "parent_uuid").as_deref() == Some(&uuid))
            .count(),
    )
}

fn zfs(path: &Path) -> Probe {
    let path = std::fs::canonicalize(path).map_err(|_| Failure::Unavailable)?;
    let mounts = read(Command::new("zfs").args([
        "list",
        "-H",
        "-o",
        "name,mountpoint",
        "-t",
        "filesystem",
    ]))?;
    let dataset = zfs_dataset(&path, &mounts).ok_or(Failure::Unavailable)?;
    let snapshots = read(
        Command::new("zfs").args(["list", "-H", "-t", "snapshot", "-o", "name", "-r", dataset]),
    )?;
    Ok(Count::Zfs {
        count: zfs_count(dataset, &snapshots),
        dataset: dataset.to_owned(),
    })
}

fn zfs_dataset<'a>(path: &Path, mounts: &'a str) -> Option<&'a str> {
    mounts
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, mount)| Path::new(mount).is_absolute() && path.starts_with(mount))
        .max_by_key(|(_, mount)| mount.len())
        .map(|(dataset, _)| dataset)
}

fn zfs_count(dataset: &str, snapshots: &str) -> usize {
    snapshots
        .lines()
        .filter(|line| {
            line.split_once('@')
                .is_some_and(|(name, _)| name == dataset)
        })
        .count()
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
            let expected = match direct {
                0 => "no direct snapshots of its btrfs subvolume found; older snapshot ancestry is unknown".to_owned(),
                1 => "1 direct snapshot of its btrfs subvolume may keep older versions; remove them first".to_owned(),
                _ => format!("{direct} direct snapshots of its btrfs subvolume may keep older versions; remove them first"),
            };
            prop_assert_eq!(Count::Btrfs(direct).describe(), expected);
        }

        #[test]
        fn btrfs_rejects_unusable_source_rows(id in any::<u64>(), uuid in "[a-f0-9-]{1,35}") {
            let output = format!("ID {id} gen 1 top level 5 uuid {uuid} path live");
            prop_assert_eq!(btrfs_count(id, &output), None);
            let output = format!("ID {id} gen 1 top level 5 uuid");
            prop_assert_eq!(btrfs_count(id, &output), None);
        }

        #[test]
        fn zfs_uses_the_deepest_mount_and_counts_only_its_snapshots(
            pool in "[a-z]{1,12}",
            component in "[a-z0-9]{1,12}",
            count in 0_usize..10,
            reversed in any::<bool>(),
        ) {
            let root = if cfg!(windows) { "C:/volumes" } else { "/volumes" };
            let mount = format!("{root}/{pool}/{component}");
            let dataset = format!("{pool}/{component}");
            let mut rows = [
                format!("{pool}\t{root}/{pool}\n"),
                format!("{dataset}\t{mount}\n"),
                format!("{dataset}-other\t{mount}/fi\n"),
                format!("{pool}/unmounted\tlegacy\n"),
                format!("{pool}/truncated\n"),
            ];
            if reversed {
                rows.reverse();
            }
            let path = Path::new(&mount).join("file");
            let mounts = rows.concat();
            prop_assert_eq!(zfs_dataset(&path, &mounts), Some(dataset.as_str()));

            let mut snapshots = format!("{dataset}/child@backup\n{dataset}-other@backup\n{dataset}\n");
            for index in 0..count {
                writeln!(snapshots, "{dataset}@backup-{index}").unwrap();
            }
            prop_assert_eq!(zfs_count(&dataset, &snapshots), count);
            let expected = match count {
                0 => format!("no snapshots of zfs dataset {dataset} found"),
                1 => format!("1 snapshot of zfs dataset {dataset} may keep older versions; remove them first"),
                _ => format!("{count} snapshots of zfs dataset {dataset} may keep older versions; remove them first"),
            };
            let found = Count::Zfs { dataset: dataset.clone(), count };
            prop_assert_eq!(found.describe(), expected);
        }

        #[test]
        fn zfs_rejects_mount_rows_without_an_absolute_mount(
            dataset in "[a-z]{1,12}",
            mount in "[a-z0-9 /]{0,32}",
        ) {
            let output = format!("{dataset}\tinvalid{mount}\n{dataset} /mnt");
            let target = if cfg!(windows) { "C:/mnt/file" } else { "/mnt/file" };
            prop_assert_eq!(zfs_dataset(Path::new(target), &output), None);
        }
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
                "if [ \"$1\" = inspect-internal ]; then printf '256\\n'; exit 0; fi\n",
                "[ -d \"$6\" ] || exit 1\n",
                "printf 'ID 256 gen 7 top level 5 parent_uuid - uuid aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa path live\\n'\n",
                "printf 'ID 258 gen 7 top level 5 parent_uuid aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa uuid bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb path snapshot\\n'\n",
            ),
        );
        let path = dir.path().join("file");
        std::fs::write(&path, b"contents").unwrap();
        for target in [&path, &dir.path().to_path_buf()] {
            assert_eq!(
                retried(|| btrfs_using(target, tool.as_os_str())),
                Ok(Count::Btrfs(1))
            );
        }
        assert_eq!(std::fs::read(path).unwrap(), b"contents");
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_that_hangs_is_a_timeout_and_a_flood_is_too_large() {
        let dir = tempfile::tempdir().unwrap();
        let hang = fake_btrfs(dir.path(), "exec sleep 5\n");
        assert_eq!(
            retried(|| btrfs_using(dir.path(), hang.as_os_str())),
            Err(Failure::Timeout)
        );
        // no script file: running a freshly written executable races with forks in parallel tests.
        assert_eq!(
            read(Command::new("sh").args(["-c", "head -c 70000 /dev/zero"])),
            Err(Failure::TooLarge)
        );
        assert_eq!(
            btrfs_using(dir.path(), std::ffi::OsStr::new("mudo-missing-tool")),
            Err(Failure::Unavailable)
        );
        assert_eq!(
            describe_failure(Failure::Timeout),
            "could not check: the tool timed out"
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
