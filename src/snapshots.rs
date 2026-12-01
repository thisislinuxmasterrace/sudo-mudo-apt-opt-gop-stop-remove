//! optional snapshot evidence for top-level explanations. no match never proves absence of copies.

use std::path::Path;
use std::process::Command;

use crate::advisory::Failure;
use crate::storage::SnapshotKind;

/// what a check found, or why it found nothing.
type Found = Result<String, Failure>;

fn read(command: &mut Command) -> Found {
    let (status, bytes) = crate::advisory::checked_output(command)?;
    if !status.success() {
        return Err(Failure::Unavailable);
    }
    String::from_utf8(bytes).map_err(|_| Failure::Unavailable)
}

/// a volume-wide snapshot count, as macos (local snapshots) and windows (shadow copies) report it.
pub(crate) struct VolumeCount<'a> {
    pub(crate) kind: SnapshotKind,
    pub(crate) count: Option<usize>,
    /// the macos mount point for the printed command.
    pub(crate) mount: Option<&'a Path>,
    /// the windows drive letter for the printed command.
    pub(crate) letter: Option<char>,
}

/// a line about one path, or about the whole volume of the path, which is printed once per volume.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Path(String),
    Volume(String),
}

/// the snapshot line for a target. windows uses the shadow-copy count of a known volume; apfs uses
/// the local snapshot count, or says that it could not be counted. `filesystem` is the name the
/// caller already observed for the target; the filesystem is not read again here.
pub(crate) fn explain(
    path: &Path,
    filesystem: Option<&str>,
    volume: Option<VolumeCount<'_>>,
) -> Option<Line> {
    // a symbolic link is neither a file nor a directory here, so it is left out too.
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() && !meta.is_dir() {
        return None;
    }
    if let Some(volume) = volume
        .as_ref()
        .filter(|volume| volume.kind == SnapshotKind::Shadow)
    {
        let result = volume_result(volume.kind, volume.count, None, volume.letter);
        return Some(Line::Volume(line(path, &result)));
    }
    let result = match filesystem? {
        "btrfs" => btrfs(path),
        "zfs" => zfs(path),
        "apfs" => {
            let (count, mount) = volume.map_or((None, None), |volume| (volume.count, volume.mount));
            let result = volume_result(SnapshotKind::Local, count, mount, None);
            return Some(Line::Volume(line(path, &result)));
        }
        _ => return None,
    }
    .unwrap_or_else(|failure| match failure {
        Failure::TooLarge => "could not check: output too large".to_owned(),
        Failure::Unavailable => {
            "could not check: the tool is unavailable, timed out or did not identify the storage"
                .to_owned()
        }
    });
    Some(Line::Path(line(path, &result)))
}

fn line(path: &Path, result: &str) -> String {
    format!(
        "  - snapshots: {}: {result}. other backups are not checked.",
        crate::ui::shown(path)
    )
}

/// the printed command that lists the snapshots of a volume. an unknown macos mount is printed as
/// `<mount>`; without a drive letter the windows command lists the shadow copies of every volume.
pub(crate) fn listing(kind: SnapshotKind, mount: Option<&Path>, letter: Option<char>) -> String {
    match kind {
        SnapshotKind::Local => format!(
            "`diskutil apfs listSnapshots {}`",
            mount.map_or_else(
                || "<mount>".to_owned(),
                |mount| crate::explain::shell_word(&crate::ui::shown(mount))
            )
        ),
        SnapshotKind::Shadow => match letter {
            Some(letter) => format!("`vssadmin list shadows /for={letter}:`"),
            None => "`vssadmin list shadows`".to_owned(),
        },
    }
}

/// what a volume count says. a count of 0 is only what was reported; other backups stay unchecked.
pub(crate) fn volume_result(
    kind: SnapshotKind,
    count: Option<usize>,
    mount: Option<&Path>,
    letter: Option<char>,
) -> String {
    let listing = listing(kind, mount, letter);
    let (one, many) = match kind {
        SnapshotKind::Local => ("local snapshot", "local snapshots"),
        SnapshotKind::Shadow => ("shadow copy", "shadow copies"),
    };
    match count {
        Some(0) => format!("no {many} were reported for its volume"),
        Some(1) => {
            format!("the volume has 1 {one} that may keep old versions; {listing} lists it")
        }
        Some(count) => format!(
            "the volume has {count} {many} that may keep old versions; {listing} lists them"
        ),
        None => format!("{many} could not be counted; {listing} lists them"),
    }
}

fn btrfs(path: &Path) -> Found {
    btrfs_using(path, std::ffi::OsStr::new("btrfs"))
}

fn btrfs_using(path: &Path, tool: &std::ffi::OsStr) -> Found {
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
    btrfs_result(id, &output).ok_or(Failure::Unavailable)
}

fn btrfs_result(id: u64, output: &str) -> Option<String> {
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
    let count = fields
        .iter()
        .filter(|row| value(row, "parent_uuid").as_deref() == Some(&uuid))
        .count();
    Some(if count > 0 {
        format!(
            "{} of its btrfs subvolume may keep older versions; remove them first",
            crate::ui::count(count as u64, "direct snapshot", "direct snapshots")
        )
    } else {
        "no direct snapshots of its btrfs subvolume found; older snapshot ancestry is unknown"
            .to_owned()
    })
}

fn zfs(path: &Path) -> Found {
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
    Ok(zfs_result(dataset, &snapshots))
}

fn zfs_dataset<'a>(path: &Path, mounts: &'a str) -> Option<&'a str> {
    mounts
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, mount)| Path::new(mount).is_absolute() && path.starts_with(mount))
        .max_by_key(|(_, mount)| mount.len())
        .map(|(dataset, _)| dataset)
}

fn zfs_result(dataset: &str, snapshots: &str) -> String {
    let count = snapshots
        .lines()
        .filter(|line| {
            line.split_once('@')
                .is_some_and(|(name, _)| name == dataset)
        })
        .count();
    if count > 0 {
        format!(
            "{} of zfs dataset {dataset} may keep older versions; remove them first",
            crate::ui::count(count as u64, "snapshot", "snapshots")
        )
    } else {
        format!("no snapshots of zfs dataset {dataset} found")
    }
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
            let expected = match direct {
                0 => "no direct snapshots of its btrfs subvolume found; older snapshot ancestry is unknown".to_owned(),
                1 => "1 direct snapshot of its btrfs subvolume may keep older versions; remove them first".to_owned(),
                _ => format!("{direct} direct snapshots of its btrfs subvolume may keep older versions; remove them first"),
            };
            prop_assert_eq!(btrfs_result(id, &output), Some(expected));
        }

        #[test]
        fn btrfs_rejects_unusable_source_rows(id in any::<u64>(), uuid in "[a-f0-9-]{1,35}") {
            let output = format!("ID {id} gen 1 top level 5 uuid {uuid} path live");
            prop_assert_eq!(btrfs_result(id, &output), None);
            let output = format!("ID {id} gen 1 top level 5 uuid");
            prop_assert_eq!(btrfs_result(id, &output), None);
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
            let expected = match count {
                0 => format!("no snapshots of zfs dataset {dataset} found"),
                1 => format!("1 snapshot of zfs dataset {dataset} may keep older versions; remove them first"),
                _ => format!("{count} snapshots of zfs dataset {dataset} may keep older versions; remove them first"),
            };
            prop_assert_eq!(zfs_result(&dataset, &snapshots), expected);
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

    #[cfg(unix)]
    #[test]
    fn file_target_uses_containing_directory_for_listing() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("btrfs");
        std::fs::write(&tool, concat!(
            "#!/bin/sh\n",
            "if [ \"$1\" = inspect-internal ]; then printf '256\\n'; exit 0; fi\n",
            "[ -d \"$6\" ] || exit 1\n",
            "printf 'ID 256 gen 7 top level 5 parent_uuid - uuid aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa path live\\n'\n",
            "printf 'ID 258 gen 7 top level 5 parent_uuid aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa uuid bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb path snapshot\\n'\n",
        )).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, b"contents").unwrap();
        // a fork in a parallel test can briefly hold the script open for writing (ETXTBSY), which
        // looks like an unavailable tool; a persistent failure still fails the assertion.
        let using = |target: &Path| {
            for _ in 0..50 {
                match btrfs_using(target, tool.as_os_str()) {
                    Err(Failure::Unavailable) => {
                        std::thread::sleep(std::time::Duration::from_millis(20))
                    }
                    found => return found,
                }
            }
            btrfs_using(target, tool.as_os_str())
        };
        for target in [&path, &dir.path().to_path_buf()] {
            assert_eq!(
                using(target).as_deref(),
                Ok(
                    "1 direct snapshot of its btrfs subvolume may keep older versions; remove them first"
                )
            );
        }
        assert_eq!(std::fs::read(path).unwrap(), b"contents");
    }

    #[cfg(unix)]
    #[test]
    fn oversized_tool_output_is_reported_as_too_large() {
        // no script file: running a freshly written executable races with forks in parallel tests (ETXTBSY).
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read(Command::new("sh").args(["-c", "head -c 70000 /dev/zero"])),
            Err(Failure::TooLarge)
        );
        assert_eq!(
            btrfs_using(dir.path(), std::ffi::OsStr::new("mudo-missing-tool")),
            Err(Failure::Unavailable)
        );
    }

    #[test]
    fn volume_counts_name_the_volume_and_never_prove_absence() {
        let data = Some(Path::new("/System/Volumes/Data"));
        let local = |count| volume_result(SnapshotKind::Local, count, data, Some('C'));
        assert_eq!(
            local(Some(3)),
            "the volume has 3 local snapshots that may keep old versions; `diskutil apfs listSnapshots /System/Volumes/Data` lists them"
        );
        assert_eq!(
            local(Some(1)),
            "the volume has 1 local snapshot that may keep old versions; `diskutil apfs listSnapshots /System/Volumes/Data` lists it"
        );
        assert_eq!(
            local(Some(0)),
            "no local snapshots were reported for its volume"
        );
        assert_eq!(
            local(None),
            "local snapshots could not be counted; `diskutil apfs listSnapshots /System/Volumes/Data` lists them"
        );
        assert!(
            volume_result(SnapshotKind::Local, None, None, None)
                .contains("`diskutil apfs listSnapshots <mount>`")
        );
        assert!(
            volume_result(
                SnapshotKind::Local,
                None,
                Some(Path::new("/Volumes/My Disk")),
                None
            )
            .contains("`diskutil apfs listSnapshots '/Volumes/My Disk'`")
        );
        let shadow = |count| volume_result(SnapshotKind::Shadow, count, data, Some('C'));
        assert_eq!(
            shadow(Some(2)),
            "the volume has 2 shadow copies that may keep old versions; `vssadmin list shadows /for=C:` lists them"
        );
        assert_eq!(
            shadow(Some(1)),
            "the volume has 1 shadow copy that may keep old versions; `vssadmin list shadows /for=C:` lists it"
        );
        assert_eq!(
            shadow(Some(0)),
            "no shadow copies were reported for its volume"
        );
        assert_eq!(
            shadow(None),
            "shadow copies could not be counted; `vssadmin list shadows /for=C:` lists them"
        );
        assert_eq!(
            volume_result(SnapshotKind::Shadow, None, None, None),
            "shadow copies could not be counted; `vssadmin list shadows` lists them"
        );
    }

    #[test]
    fn a_shadow_count_names_the_target_and_skips_links() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, b"data").unwrap();
        let count = || VolumeCount {
            kind: SnapshotKind::Shadow,
            count: Some(2),
            mount: None,
            letter: Some('D'),
        };
        assert_eq!(
            explain(&file, Some("ntfs"), Some(count())),
            Some(Line::Volume(format!(
                "  - snapshots: {}: the volume has 2 shadow copies that may keep old versions; `vssadmin list shadows /for=D:` lists them. other backups are not checked.",
                file.display()
            )))
        );
        assert_eq!(
            explain(&dir.path().join("missing"), Some("ntfs"), Some(count())),
            None
        );
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert_eq!(explain(&link, Some("ntfs"), Some(count())), None);
        }
    }

    #[test]
    fn the_observed_filesystem_decides_the_line_whatever_the_host_filesystem() {
        let dir = tempfile::tempdir().unwrap();
        let local = |count| VolumeCount {
            kind: SnapshotKind::Local,
            count,
            mount: Some(Path::new("/m")),
            letter: None,
        };
        for filesystem in [None, Some("ext4"), Some("ntfs"), Some("hfs")] {
            assert_eq!(explain(dir.path(), filesystem, Some(local(None))), None);
        }
        assert!(matches!(
            explain(dir.path(), Some("apfs"), Some(local(Some(2)))),
            Some(Line::Volume(line)) if line.contains("the volume has 2 local snapshots")
        ));
        assert!(matches!(
            explain(dir.path(), Some("apfs"), None),
            Some(Line::Volume(line)) if line.contains("local snapshots could not be counted")
        ));
    }

    #[test]
    fn snapshots_are_bound_to_source_uuid_not_nearby_subvolumes() {
        let source = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let output = format!(
            "ID 256 gen 1 parent 5 top level 5 uuid {source} parent_uuid - path live\nID 257 gen 2 parent 5 top level 5 uuid bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb parent_uuid {source} path snap one\nID 258 gen 2 parent 5 top level 5 uuid cccccccc-cccc-cccc-cccc-cccccccccccc parent_uuid dddddddd-dddd-dddd-dddd-dddddddddddd path unrelated\n"
        );
        assert_eq!(
            btrfs_result(256, &output).unwrap(),
            "1 direct snapshot of its btrfs subvolume may keep older versions; remove them first"
        );
        assert!(btrfs_result(5, &output).is_none());
        assert!(btrfs_result(256, "unrecognized output").is_none());
    }
}
