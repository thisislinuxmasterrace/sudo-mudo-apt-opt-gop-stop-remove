//! optional snapshot evidence for top-level explanations. no match never proves absence of copies.

pub(crate) mod tools;

use std::path::Path;

use crate::storage::SnapshotKind;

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
/// caller already observed for the target; the filesystem is not read again here. btrfs and zfs
/// counts come from the run's probe of the target's subvolume or dataset.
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
    let filesystem = filesystem?;
    if filesystem == "apfs" {
        let (count, mount) = volume.map_or((None, None), |volume| (volume.count, volume.mount));
        let result = volume_result(SnapshotKind::Local, count, mount, None);
        return Some(Line::Volume(line(path, &result)));
    }
    let result = match crate::storage::facts::tool_snapshots(path, tools::Tool::of(filesystem)?) {
        Ok(count) => count.describe(),
        Err(failure) => tools::describe_failure(failure).to_owned(),
    };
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
