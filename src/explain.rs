//! advice printed by `--explain`: what an overwrite can and cannot do for the paths, taken from the
//! assessment facts. commands are only printed. the text never says that data is unrecoverable.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

mod volume;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod wipe;

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) use wipe::wipe_lines;

use crate::assessment::Verdict;
use crate::copies::{self, git};
use crate::preview::EntryAssessment;
use crate::storage::{self, Compression, Encryption, Kind, Medium, SnapshotKind};

pub(crate) use volume::shell_word;
use volume::{FILE_REACH, FLASH, Op, Platform, Record, Volumes};
#[cfg(target_os = "linux")]
pub(crate) use volume::{Trim, trim_of};

/// the command-line targets of one run, as the erase will walk them.
pub(crate) struct Targets<'a> {
    pub paths: &'a [PathBuf],
    pub recursive: bool,
    pub excludes: &'a [String],
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct StorageObservations {
    /// one observation per explicitly selected path, in argument order.
    pub(crate) entries: Vec<crate::assessment::StorageObservation>,
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[expect(dead_code, reason = "reserved for future user-facing reporting")]
pub(crate) fn observe_storage(targets: &Targets<'_>) -> StorageObservations {
    StorageObservations {
        entries: targets
            .paths
            .iter()
            .map(|path| crate::assessment::observe_storage(path))
            .collect(),
    }
}

const GENERAL: &str = "  - an overwrite is best effort: it replaces what the filesystem keeps for this name, not copies made elsewhere. a disk that held secrets is best protected by full-disk encryption whose key is destroyed. nothing printed here proves that data is unrecoverable.";

const REWRITE_HISTORY: &str = "to remove them, rewrite history in a fresh clone (for example `git filter-repo --path <file> --invert-paths`), then run `git reflog expire --expire=now --all` and `git gc --prune=now`. clones and remotes keep their own copies.";

// a long list of backups would bury the rest of the advice; json lists every one.
const LISTED_BACKUPS: usize = 5;

/// the whole advice block, as lines ready to print: what was found for these paths first, the general
/// limits last.
pub(crate) fn lines(targets: &Targets<'_>, entries: &[EntryAssessment]) -> Vec<String> {
    let volumes = volume::observe(targets.paths, entries);
    let mut lines = storage_advice(entries, &volumes.records, Platform::CURRENT);
    lines.extend(placeholder_advice(entries, storage::placeholder_kind()));
    lines.extend(copy_advice(targets, entries));
    let filesystems: Vec<Option<String>> = targets
        .paths
        .iter()
        .map(|path| target_filesystem(path, entries))
        .collect();
    lines.extend(snapshot_lines(
        targets.paths,
        &filesystems,
        &volumes,
        Platform::CURRENT,
    ));
    lines.push(GENERAL.to_owned());
    lines
}

/// the filesystem the assessment observed for a command-line target. a target without an entry is
/// read once here.
fn target_filesystem(path: &Path, entries: &[EntryAssessment]) -> Option<String> {
    match entries.iter().find(|entry| entry.path == *path) {
        Some(entry) => entry.assessment.filesystem().map(str::to_owned),
        None => storage::filesystem_name(path),
    }
}

/// btrfs and zfs lines per target; macos and windows count snapshots per volume, so their line names
/// the first target on each volume. `filesystems` holds the observed name of each target.
fn snapshot_lines(
    paths: &[PathBuf],
    filesystems: &[Option<String>],
    volumes: &Volumes,
    platform: Platform,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut shown = vec![false; volumes.records.len()];
    for (index, path) in paths.iter().enumerate() {
        let record = volumes
            .of_target
            .get(index)
            .map(|&record| (record, &volumes.records[record]));
        let count = record.and_then(|(_, record)| volume_count(record, platform));
        let filesystem = filesystems.get(index).and_then(Option::as_deref);
        match crate::snapshots::explain(path, filesystem, count) {
            Some(crate::snapshots::Line::Volume(line)) => {
                if let Some((record, _)) = record {
                    if shown[record] {
                        continue;
                    }
                    shown[record] = true;
                }
                lines.push(line);
            }
            Some(crate::snapshots::Line::Path(line)) => lines.push(line),
            None => {}
        }
    }
    lines
}

fn volume_count(record: &Record, platform: Platform) -> Option<crate::snapshots::VolumeCount<'_>> {
    let kind = match platform {
        Platform::Macos => SnapshotKind::Local,
        Platform::Windows if record.known => SnapshotKind::Shadow,
        Platform::Windows | Platform::Linux => return None,
    };
    Some(crate::snapshots::VolumeCount {
        kind,
        count: record.view.snapshots,
        mount: record.mount.as_deref(),
        letter: volume::drive_letter(&record.path.to_string_lossy()),
    })
}

/// advice about the storage of the visited entries. every condition is listed once, however many entries
/// share it.
fn storage_advice(
    entries: &[EntryAssessment],
    records: &[Record],
    platform: Platform,
) -> Vec<String> {
    let mut flash = false;
    let mut unknown_medium = false;
    let mut copy_on_write = false;
    let mut overlay = false;
    let mut memory = false;
    let mut network = false;
    let mut fuse_or_unknown = false;
    let mut link = false;
    let mut dm_crypt = false;
    let mut ecryptfs = false;
    let mut fscrypt = false;
    let mut compressed = false;
    for entry in entries {
        let assessment = &entry.assessment;
        link |= assessment.verdict() == Verdict::Cosmetic;
        compressed |= assessment.compression() == Compression::Enabled;
        match assessment.encryption() {
            Encryption::DmCrypt => dm_crypt = true,
            Encryption::Ecryptfs => ecryptfs = true,
            Encryption::Fscrypt => fscrypt = true,
            Encryption::FscryptDmCrypt => {
                fscrypt = true;
                dm_crypt = true;
            }
            Encryption::NotChecked | Encryption::NoneDetected => {}
        }
        match assessment.medium() {
            Medium::Flash => flash = true,
            // an object with no filesystem fact is special or unreadable: the medium advice would not help.
            // memory and overlay filesystems have their own line; a block medium is irrelevant there.
            Medium::Unknown
                if assessment.filesystem().is_some_and(|name| {
                    !matches!(storage::classify(name), Kind::Memory) && name != "overlay"
                }) =>
            {
                unknown_medium = true;
            }
            Medium::Unknown | Medium::Rotational => {}
        }
        match assessment.filesystem().map(storage::classify) {
            Some(Kind::CopyOnWrite) if assessment.filesystem() == Some("overlay") => overlay = true,
            Some(Kind::CopyOnWrite) => copy_on_write = true,
            Some(Kind::Memory) => memory = true,
            Some(Kind::Network) => network = true,
            Some(Kind::FuseOrUnknown) => fuse_or_unknown = true,
            Some(Kind::Local) | None => {}
        }
    }

    let mut lines = Vec::new();
    if link {
        lines.push("  - symbolic link: erasing it removes only the link. erase the target itself to overwrite its data.".to_owned());
    }
    if flash {
        lines.push(FLASH.to_owned());
        lines.extend(volume::trim_lines(records, platform, Op::Erase));
    }
    if dm_crypt {
        lines.push(volume::dm_crypt(FILE_REACH));
    }
    lines.extend(volume::encryption_lines(records));
    if ecryptfs {
        lines.push("  - ecryptfs mount: the files below it are encrypted. destroying the key is what makes them unreadable. an overwrite only reaches the encrypted lower files.".to_owned());
    }
    if unknown_medium {
        lines.push(volume::unknown_medium_for(records, platform));
    }
    if fscrypt {
        lines.push("  - fscrypt: the filesystem encrypts this object. removing one name does not destroy its encryption key; other files and key backups may still allow access. an overwrite remains best effort.".to_owned());
    }
    if copy_on_write {
        lines.push("  - copy-on-write or log-structured filesystem: a write goes to new blocks and the old ones may stay until they are reused. remove snapshots first (`btrfs subvolume list <mount>`, `zfs list -t snapshot`, `tmutil listlocalsnapshots /`), and consider erasing the whole device or destroying an encryption key.".to_owned());
    }
    if overlay {
        lines.push("  - overlay filesystem (for example a container root): a write to a file from a lower layer copies it up first, and the lower copy is never overwritten.".to_owned());
    }
    if memory {
        lines.push("  - memory filesystem (tmpfs, ramfs): the data is in ram, and old pages may sit in swap. an overwrite does not reach swap.".to_owned());
    }
    if compressed {
        lines.push("  - transparent compression is on for this object or mount: new data may occupy smaller extents than old data, so overwriting need not reach the old blocks. on windows directories, the flag is a default for new files. random data does not prove an in-place rewrite.".to_owned());
    }
    if network {
        lines.push("  - network filesystem: the server stores the data and may keep copies and snapshots. erase on the server, or ask its administrator.".to_owned());
    }
    if fuse_or_unknown {
        lines.push("  - fuse or unrecognized filesystem: writes may go to a remote service. find out what is behind it before relying on an overwrite.".to_owned());
    }
    lines
}

/// one line when any regular file the erase handles reports a cloud or offline placeholder flag,
/// however many do. the same files as the preview warning, so the two never disagree.
fn placeholder_advice(
    entries: &[EntryAssessment],
    kind: storage::PlaceholderKind,
) -> Option<String> {
    entries
        .iter()
        .any(|entry| entry.assessment.placeholder_file())
        .then(|| storage::placeholder_advice(kind).to_owned())
}

/// other copies found near the entries, named by their paths. a backup that this run erases is left out.
fn copy_advice(targets: &Targets<'_>, entries: &[EntryAssessment]) -> Vec<String> {
    let erased: HashSet<&Path> = entries.iter().map(|entry| entry.path.as_path()).collect();
    let mut backups = BTreeSet::new();
    let mut sync = BTreeSet::new();
    let mut trash = BTreeSet::new();
    let mut roots = BTreeSet::new();
    for found in entries.iter().flat_map(|entry| entry.assessment.copies()) {
        match found.kind {
            copies::Kind::EditorBackup => {
                if !erased.contains(found.path.as_path()) {
                    backups.insert(found.path.clone());
                }
            }
            copies::Kind::SyncFolder => {
                sync.insert(found.path.clone());
            }
            copies::Kind::Trash => {
                trash.insert(found.path.clone());
            }
            copies::Kind::GitWorkTree => {
                roots.extend(absolute(&found.path));
            }
        }
    }

    let mut lines = Vec::new();
    for path in backups.iter().take(LISTED_BACKUPS) {
        lines.push(format!(
            "  - editor backup: {} may hold older content. erase it too.",
            crate::ui::shown(path)
        ));
    }
    if backups.len() > LISTED_BACKUPS {
        lines.push(format!(
            "  - editor backups: {} more; `--dry-run --json` lists them under `copies`.",
            backups.len() - LISTED_BACKUPS
        ));
    }
    lines.extend(git_advice(targets, roots));
    for path in sync {
        lines.push(format!(
            "  - sync folder: {}: the sync service and other devices keep copies and old versions. delete the files in the service too, including its trash and version history.",
            crate::ui::shown(&path)
        ));
    }
    for path in trash {
        lines.push(format!(
            "  - trash folder: {}: other trash folders (other drives, other users) may hold more copies.",
            crate::ui::shown(&path)
        ));
    }
    lines
}

/// one line per repository: either this run erases its history too, or the history stays and the line
/// says what git knows about each target in it.
fn git_advice(targets: &Targets<'_>, mut roots: BTreeSet<PathBuf>) -> Vec<String> {
    let details: Vec<(&PathBuf, git::Detail)> = targets
        .paths
        .iter()
        .filter_map(|path| git::inspect(path).map(|detail| (path, detail)))
        .collect();
    roots.extend(details.iter().map(|(_, detail)| detail.root.clone()));
    let trees: Vec<PathBuf> = if targets.recursive {
        targets
            .paths
            .iter()
            .filter_map(|path| absolute(path))
            .collect()
    } else {
        Vec::new()
    };

    let mut lines = Vec::new();
    for root in &roots {
        if history_is_erased(root, &trees, targets.excludes) {
            // a pattern can match inside `.git` (`*.pack`, `objects`) without matching `.git` itself.
            let except = if targets.excludes.is_empty() {
                ""
            } else {
                ", except entries that --exclude keeps"
            };
            lines.push(format!(
                "  - git: the repository at {} is erased with its history (`.git`){except}. clones and remotes keep their own copies.",
                crate::ui::shown(&shown(root))
            ));
            continue;
        }
        let mut described = false;
        for (path, detail) in details.iter().filter(|(_, detail)| &detail.root == root) {
            lines.push(target_in_repository(path, detail));
            described = true;
        }
        if !described {
            lines.push(format!(
                "  - git: the history of {} may keep earlier versions of files erased here; this erase does not touch it. {REWRITE_HISTORY}",
                crate::ui::shown(&shown(root))
            ));
        }
    }
    lines
}

fn target_in_repository(path: &Path, detail: &git::Detail) -> String {
    let root = shown(&detail.root);
    let (path, root) = (crate::ui::shown(path), crate::ui::shown(&root));
    match (detail.tracked, detail.in_history) {
        (_, Some(true)) => format!(
            "  - git: the history of {root} holds earlier versions of {path}; this erase does not touch it. {REWRITE_HISTORY}"
        ),
        (Some(true), Some(false)) => format!(
            "  - git: the index of {root} holds a staged copy of {path}. run `git rm --cached -- <file>` there, then `git gc --prune=now`."
        ),
        (Some(false), Some(false)) => format!(
            "  - git: {path} is not in the index or the reachable history of {root}. renames, reflogs and unreachable objects are not checked."
        ),
        _ => format!(
            "  - git: git could not tell whether the history of {root} holds earlier versions of {path}; this erase does not touch it. {REWRITE_HISTORY}"
        ),
    }
}

/// true when a recursive target walks into `root/.git` and nothing on the way is excluded. a `.git` file
/// points at history stored elsewhere (worktrees, submodules), so that history is never erased here.
/// paths are compared resolved, so a symlinked current directory does not hide the relation.
fn history_is_erased(root: &Path, trees: &[PathBuf], excludes: &[String]) -> bool {
    if !std::fs::symlink_metadata(root.join(".git")).is_ok_and(|meta| meta.is_dir()) {
        return false;
    }
    let resolved = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let root = resolved(root);
    trees.iter().any(|tree| {
        let Ok(inside) = root.strip_prefix(resolved(tree)) else {
            return false;
        };
        let mut rel = PathBuf::new();
        inside.join(".git").components().all(|part| {
            rel.push(part);
            !crate::erase::is_excluded(excludes, &rel)
        })
    })
}

/// a repository root relative to the current directory when it lies inside it, like the targets.
fn shown(root: &Path) -> PathBuf {
    let Ok(current) = std::env::current_dir() else {
        return root.to_path_buf();
    };
    match root.strip_prefix(&current) {
        Ok(rel) if rel.as_os_str().is_empty() => PathBuf::from("."),
        Ok(rel) => rel.to_path_buf(),
        Err(_) => root.to_path_buf(),
    }
}

/// copies are found from paths as given, so a file in the current directory has an empty parent.
fn absolute(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        std::env::current_dir().ok()
    } else {
        std::path::absolute(path).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assessment::Assessment;
    use std::path::PathBuf;

    fn entry(filesystem: &str, medium: Medium) -> EntryAssessment {
        EntryAssessment {
            path: PathBuf::from("x"),
            assessment: Assessment::from_facts(
                Some(filesystem.to_owned()),
                medium,
                Compression::Unknown,
                Encryption::NoneDetected,
                false,
                true,
                Some(Vec::new()),
            ),
        }
    }

    #[test]
    fn enabled_compression_gets_its_own_advice() {
        let entries = [EntryAssessment {
            path: PathBuf::from("x"),
            assessment: Assessment::from_facts(
                Some("btrfs".to_owned()),
                Medium::Flash,
                Compression::Enabled,
                Encryption::NoneDetected,
                false,
                true,
                Some(Vec::new()),
            ),
        }];
        assert!(text(&entries).contains("transparent compression is on"));
        assert!(!text(&[entry("ext4", Medium::Rotational)]).contains("transparent compression"));
    }

    #[test]
    fn layered_encryption_keeps_both_explanations() {
        let entries = [EntryAssessment {
            path: PathBuf::from("x"),
            assessment: Assessment::from_facts(
                Some("ext4".to_owned()),
                Medium::Flash,
                Compression::Unknown,
                Encryption::FscryptDmCrypt,
                false,
                true,
                Some(Vec::new()),
            ),
        }];
        let text = text(&entries);
        assert!(text.contains("fscrypt:"));
        assert!(text.contains("dm-crypt volume:"));
    }

    #[test]
    fn encrypted_volumes_get_key_advice() {
        let entries = [EntryAssessment {
            path: PathBuf::from("x"),
            assessment: Assessment::from_facts(
                Some("ext4".to_owned()),
                Medium::Flash,
                Compression::Unknown,
                Encryption::DmCrypt,
                false,
                true,
                Some(Vec::new()),
            ),
        }];
        let text = text(&entries);
        assert!(text.contains("dm-crypt volume"));
        assert!(text.contains("cryptsetup luksErase"));
        assert!(!text.contains("ecryptfs mount"));
    }

    fn text(entries: &[EntryAssessment]) -> String {
        storage_advice(entries, &[], Platform::Linux).join("\n")
    }

    fn dm_crypt_entry() -> EntryAssessment {
        EntryAssessment {
            path: PathBuf::from("x"),
            assessment: Assessment::from_facts(
                Some("ext4".to_owned()),
                Medium::Flash,
                Compression::Unknown,
                Encryption::DmCrypt,
                false,
                true,
                Some(Vec::new()),
            ),
        }
    }

    #[test]
    fn shared_storage_lines_keep_their_exact_text() {
        let lines = storage_advice(&[dm_crypt_entry()], &[], Platform::Linux);
        assert_eq!(
            lines[0],
            "  - flash storage (ssd, usb stick, sd card): the drive may keep old blocks that an overwrite never reaches. only the drive's own erase of the whole disk, or destroying the key of encryption that was on before the data was written, is designed to reach them. the documentation explains this under \"before selling or giving away a device\"."
        );
        assert!(lines[1].starts_with("  - trim: "), "{lines:?}");
        assert_eq!(
            lines[2],
            "  - dm-crypt volume: what is unreadable without the key is the whole volume, not one file. for a luks volume `cryptsetup luksErase /dev/<device>` removes every key slot, which makes the volume unreadable unless a header or key backup exists, so check `<device>` first. other dm-crypt types have no such command. an overwrite of one file only reaches the encrypted blocks."
        );
        assert_eq!(
            storage_advice(&[entry("ext4", Medium::Unknown)], &[], Platform::Linux),
            [
                "  - storage medium unknown: `lsblk -d -o NAME,ROTA,TRAN,MODEL` shows what the kernel reports. ROTA 1 is only a report: usb bridges, removable media and virtual disks often claim it, and 0 can also be a virtual disk."
            ]
        );
    }

    #[test]
    fn trim_follows_the_flash_line_and_needs_flash() {
        for platform in [Platform::Linux, Platform::Macos, Platform::Windows] {
            let flash = storage_advice(&[entry("ext4", Medium::Flash)], &[], platform);
            assert!(flash[0].starts_with("  - flash storage"), "{flash:?}");
            assert!(flash[1].starts_with("  - trim: "), "{flash:?}");
            for medium in [Medium::Rotational, Medium::Unknown] {
                let text = storage_advice(&[entry("ext4", medium)], &[], platform).join("\n");
                assert!(!text.contains("trim"), "{text}");
            }
        }
    }

    #[test]
    fn only_linux_gets_the_lsblk_line() {
        let unknown = [entry("apfs", Medium::Unknown)];
        for (platform, command) in [
            (Platform::Linux, "lsblk"),
            (Platform::Macos, "diskutil info /"),
            (Platform::Windows, "Get-PhysicalDisk"),
        ] {
            let text = storage_advice(&unknown, &[], platform).join("\n");
            assert!(text.contains(command), "{platform:?}: {text}");
            assert_eq!(
                text.contains("lsblk"),
                platform == Platform::Linux,
                "{text}"
            );
        }
    }

    #[test]
    fn a_volume_count_is_named_once_per_volume() {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = ["a", "b", "c"]
            .iter()
            .map(|name| {
                let path = dir.path().join(name);
                std::fs::write(&path, b"data").unwrap();
                path
            })
            .collect();
        let record = |known, snapshots| Record {
            path: paths[0].clone(),
            known,
            medium: Medium::Unknown,
            view: crate::storage::VolumeView {
                snapshots,
                ..crate::storage::VolumeView::UNKNOWN
            },
            mount: None,
            seek_penalty: None,
            trim: None,
        };
        let volumes = Volumes {
            records: vec![record(true, Some(2)), record(false, None)],
            of_target: vec![0, 0, 1],
        };
        // the observed filesystem decides, never the filesystem of the temporary directory.
        let named = |name: &str| vec![Some(name.to_owned()); paths.len()];
        let lines = snapshot_lines(&paths, &named("ntfs"), &volumes, Platform::Windows);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains(&format!(
            "{}: the volume has 2 shadow copies",
            paths[0].display()
        )));
        // apfs counts per volume too; a target whose volume is unknown has a line of its own.
        let apfs = snapshot_lines(&paths, &named("apfs"), &volumes, Platform::Macos);
        assert_eq!(apfs.len(), 2, "{apfs:?}");
        assert!(
            apfs[0].contains("the volume has 2 local snapshots"),
            "{apfs:?}"
        );
        assert!(apfs[1].contains(&format!(
            "{}: local snapshots could not be counted",
            paths[2].display()
        )));
        assert!(snapshot_lines(&paths, &named("hfs"), &volumes, Platform::Macos).is_empty());
        // linux has no volume counts.
        assert!(snapshot_lines(&paths, &named("ext4"), &volumes, Platform::Linux).is_empty());
        assert!(snapshot_lines(&paths, &[None, None, None], &volumes, Platform::Linux).is_empty());
    }

    #[test]
    fn volume_encryption_follows_dm_crypt_once_per_run() {
        let record = Record {
            path: PathBuf::from("/m/x"),
            known: true,
            medium: Medium::Flash,
            view: crate::storage::VolumeView {
                protection: Some((
                    crate::storage::VolumeEncryption::FileVault,
                    crate::storage::Protection::Enabled,
                )),
                ..crate::storage::VolumeView::UNKNOWN
            },
            mount: None,
            seek_penalty: None,
            trim: None,
        };
        let lines = storage_advice(
            &[dm_crypt_entry(), dm_crypt_entry()],
            &[record.clone(), record],
            Platform::Macos,
        );
        let filevault: Vec<_> = lines
            .iter()
            .filter(|line| line.starts_with("  - filevault:"))
            .collect();
        assert_eq!(filevault.len(), 1, "{lines:?}");
        let position = |prefix: &str| lines.iter().position(|line| line.starts_with(prefix));
        assert!(position("  - dm-crypt volume") < position("  - filevault:"));
    }

    #[test]
    fn flash_and_copy_on_write_get_their_own_advice_once() {
        let entries = [entry("btrfs", Medium::Flash), entry("btrfs", Medium::Flash)];
        let text = text(&entries);
        assert_eq!(text.matches("flash storage").count(), 1);
        assert_eq!(
            text.matches("copy-on-write or log-structured filesystem")
                .count(),
            1
        );
        assert!(text.contains("drive's own erase of the whole disk"));
        assert!(!text.contains("network filesystem"));
    }

    #[test]
    fn plain_local_rotational_target_gets_only_the_general_line() {
        assert!(
            storage_advice(&[entry("ext4", Medium::Rotational)], &[], Platform::Linux).is_empty()
        );
        let targets = Targets {
            paths: &[],
            recursive: false,
            excludes: &[],
        };
        assert_eq!(
            lines(&targets, &[entry("ext4", Medium::Rotational)]),
            [GENERAL.to_owned()]
        );
        assert!(GENERAL.contains("nothing printed here proves"));
    }

    #[test]
    fn flagged_entries_get_one_placeholder_line_before_the_general_note() {
        let flagged = |flags| EntryAssessment {
            path: PathBuf::from("x"),
            assessment: entry("ext4", Medium::Rotational)
                .assessment
                .with_placeholder_file(flags),
        };
        // a flagged directory or refused reparse point is not counted by the preview warning either.
        let flagged_other = |flags| EntryAssessment {
            path: PathBuf::from("x"),
            assessment: entry("ext4", Medium::Rotational)
                .assessment
                .with_placeholder(flags),
        };
        let offline = storage::PlaceholderFlags {
            offline: true,
            ..storage::PlaceholderFlags::default()
        };
        let dataless = storage::PlaceholderFlags {
            dataless: true,
            ..storage::PlaceholderFlags::default()
        };
        let entries = [
            flagged(offline),
            entry("ext4", Medium::Rotational),
            flagged(dataless),
        ];
        for (kind, text) in [
            (
                storage::PlaceholderKind::NoLocalData,
                "  - cloud placeholders (macos dataless files):",
            ),
            (
                storage::PlaceholderKind::MayRecall,
                "  - files marked offline or recall on access:",
            ),
        ] {
            let line = placeholder_advice(&entries, kind).unwrap();
            assert!(line.starts_with(text), "{line}");
            assert_eq!(line, storage::placeholder_advice(kind));
            assert_eq!(
                placeholder_advice(&[entry("ext4", Medium::Rotational)], kind),
                None
            );
            assert_eq!(
                placeholder_advice(&[flagged_other(offline), flagged_other(dataless)], kind),
                None
            );
        }
        let targets = Targets {
            paths: &[],
            recursive: false,
            excludes: &[],
        };
        let lines = lines(&targets, &entries);
        assert_eq!(
            lines,
            [
                storage::placeholder_advice(storage::placeholder_kind()).to_owned(),
                GENERAL.to_owned()
            ]
        );
    }

    #[test]
    fn history_is_erased_only_when_the_tree_walks_into_a_git_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let tree = vec![dir.path().to_path_buf()];
        assert!(history_is_erased(&root, &tree, &[]));
        assert!(history_is_erased(&root, std::slice::from_ref(&root), &[]));
        assert!(!history_is_erased(&root, &tree, &[".git".to_owned()]));
        assert!(!history_is_erased(&root, &tree, &["repo".to_owned()]));
        assert!(!history_is_erased(&root, &[root.join("sub")], &[]));
        assert!(!history_is_erased(&root, &[], &[]));
        let worktree = dir.path().join("worktree");
        std::fs::create_dir(&worktree).unwrap();
        std::fs::write(worktree.join(".git"), b"gitdir: elsewhere").unwrap();
        assert!(!history_is_erased(&worktree, &tree, &[]));
    }

    #[test]
    fn found_backups_are_named_unless_this_run_erases_them() {
        let backup = |path: &str| EntryAssessment {
            path: PathBuf::from("dir/file"),
            assessment: Assessment::from_facts(
                Some("ext4".to_owned()),
                Medium::Rotational,
                Compression::Unknown,
                Encryption::NoneDetected,
                false,
                true,
                Some(vec![copies::Found {
                    kind: copies::Kind::EditorBackup,
                    path: PathBuf::from(path),
                }]),
            ),
        };
        let targets = Targets {
            paths: &[],
            recursive: false,
            excludes: &[],
        };
        let text = copy_advice(&targets, &[backup("dir/file~")]).join("\n");
        assert!(text.contains("editor backup: dir/file~ may hold"), "{text}");
        let erased = EntryAssessment {
            path: PathBuf::from("dir/file~"),
            assessment: Assessment::unknown(),
        };
        assert!(copy_advice(&targets, &[backup("dir/file~"), erased]).is_empty());
    }

    #[test]
    fn network_and_unrecognized_filesystems_are_told_apart() {
        assert!(text(&[entry("nfs", Medium::Unknown)]).contains("network filesystem"));
        assert!(text(&[entry("fuse.sshfs", Medium::Unknown)]).contains("fuse or unrecognized"));
        assert!(text(&[entry("nfs", Medium::Unknown)]).contains("storage medium unknown"));
    }

    #[test]
    fn unknown_medium_advice_does_not_call_a_report_a_spinning_disk() {
        let text = text(&[entry("ext4", Medium::Unknown)]);
        assert!(text.contains("ROTA 1 is only a report"));
        assert!(!text.contains("spinning disk"));
    }

    #[test]
    fn memory_and_overlay_filesystems_get_one_short_line_each() {
        let memory = text(&[
            entry("tmpfs", Medium::Unknown),
            entry("ramfs", Medium::Unknown),
        ]);
        assert_eq!(memory.matches("memory filesystem").count(), 1);
        assert!(memory.contains("old pages may sit in swap"));
        let overlay = text(&[entry("overlay", Medium::Unknown)]);
        assert_eq!(overlay.matches("overlay filesystem").count(), 1);
        assert!(overlay.contains("lower copy is never overwritten"));
        assert!(!overlay.contains("log-structured filesystem:"));
        assert!(!memory.contains("storage medium unknown"));
        assert!(!overlay.contains("storage medium unknown"));
        let log_structured = text(&[entry("f2fs", Medium::Flash), entry("nilfs2", Medium::Flash)]);
        assert_eq!(
            log_structured
                .matches("copy-on-write or log-structured filesystem:")
                .count(),
            1
        );
    }

    #[test]
    fn the_text_never_promises_unrecoverable_data() {
        let text = text(&[entry("ext4", Medium::Flash)]).to_lowercase();
        assert!(!text.contains("securely erased"));
        assert!(!text.contains("guarantee"));
    }

    #[test]
    fn flash_advice_for_a_file_prints_no_whole_disk_commands() {
        let text = text(&[entry("ext4", Medium::Flash)]);
        for command in ["nvme", "hdparm", "luksErase"] {
            assert!(!text.contains(command), "{command}: {text}");
        }
        assert!(!text.contains("permanently unreadable"), "{text}");
    }
}
