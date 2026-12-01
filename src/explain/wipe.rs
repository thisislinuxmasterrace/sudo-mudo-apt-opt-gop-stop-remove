//! advice printed by `--explain --wipe-free`: the volume a fill would use, and what a fill can and
//! cannot reach there. unknown facts make no claim; they show up only as "unknown" in the volume line.

use std::path::{Path, PathBuf};

use super::volume::{self, Op, Platform, Record, Trim};
use crate::storage::{Encryption, Medium, Protection, SnapshotKind, VolumeEncryption, VolumeView};
use crate::wipe::facts::{JournalMode, WipeVolumeFacts, WriteLayout};

const WIPE_GENERAL: &str = "  - a fill is best effort: it reaches only the free blocks the filesystem hands to its temporary files. names and metadata of deleted files, snapshots, backups and spare blocks inside the drive stay out of reach. nothing printed here proves that data is unrecoverable.";

const FILL_REACH: &str = "the fill only reaches the encrypted blocks.";

/// the facts of the volume as the advice uses them, without platform types.
#[derive(Clone, Debug)]
struct Volume {
    filesystem: Option<String>,
    layout: Option<WriteLayout>,
    medium: Medium,
    encryption: Encryption,
    view: VolumeView,
    /// the volume identity was read.
    known: bool,
    mount: Option<PathBuf>,
    /// the windows drive letter of the filled directory, for printed commands.
    letter: Option<char>,
    trim: Option<Trim>,
    reserved_bytes: Option<u64>,
}

impl Volume {
    fn of(dir: &Path, facts: &WipeVolumeFacts) -> Self {
        #[cfg(target_os = "linux")]
        let trim = facts
            .volume
            .volume
            .is_some()
            .then(|| volume::trim_of(&facts.volume.discard));
        #[cfg(not(target_os = "linux"))]
        let trim = None;
        Self {
            filesystem: facts.filesystem.clone(),
            layout: facts.layout,
            medium: facts.medium,
            encryption: facts.encryption,
            view: facts.volume.view(),
            known: facts.volume.volume.is_some(),
            mount: facts.volume.mount().map(Path::to_path_buf),
            letter: volume::drive_letter(&dir.to_string_lossy()),
            trim,
            reserved_bytes: facts.reserved_bytes,
        }
    }

    fn filesystem(&self) -> Option<&str> {
        self.filesystem.as_deref()
    }
}

/// the advice block for a fill of the volume behind `dir`, the resolved directory: the volume line
/// first, then medium, trim, encryption, layout and snapshots, and the general limits last.
pub(crate) fn wipe_lines(dir: &Path, facts: &WipeVolumeFacts) -> Vec<String> {
    lines_for(dir, &Volume::of(dir, facts), Platform::CURRENT)
}

fn lines_for(dir: &Path, volume: &Volume, platform: Platform) -> Vec<String> {
    let overlay = volume.filesystem() == Some("overlay");
    let mut lines = vec![volume_line(volume, platform)];
    match volume.medium {
        Medium::Flash => {
            lines.push(volume::FLASH.to_owned());
            let record = Record {
                path: dir.to_path_buf(),
                known: volume.known,
                medium: Medium::Flash,
                view: volume.view,
                mount: volume.mount.clone(),
                seek_penalty: None,
                trim: volume.trim,
            };
            lines.extend(volume::trim_lines(&[record], platform, Op::Fill));
        }
        Medium::Unknown if !overlay => {
            lines.push(volume::unknown_medium(
                platform,
                volume.mount.as_deref(),
                None,
            ));
        }
        Medium::Unknown | Medium::Rotational => {}
    }
    lines.extend(encryption_lines(volume));
    lines.extend(layout_line(volume));
    lines.extend(snapshot_lines(dir, volume, platform));
    lines.push(WIPE_GENERAL.to_owned());
    lines
}

fn volume_line(volume: &Volume, platform: Platform) -> String {
    let mut line = format!(
        "  - volume: {}",
        volume
            .filesystem()
            .map_or_else(|| "unknown filesystem".to_owned(), crate::ui::shown_str)
    );
    line.push_str(match volume.layout {
        Some(WriteLayout::Journaled(JournalMode::FullData)) => " (data=journal)",
        Some(WriteLayout::Journaled(JournalMode::Ordered)) => " (data=ordered)",
        Some(WriteLayout::Journaled(JournalMode::Writeback)) => " (data=writeback)",
        Some(WriteLayout::CopyOnWrite) => " (copy-on-write)",
        Some(WriteLayout::LogStructured) => " (log-structured)",
        None => "",
    });
    if let Some(mount) = &volume.mount {
        line.push_str(&format!(" mounted at {}", crate::ui::shown(mount)));
    }
    let mut parts = vec![
        match volume.medium {
            Medium::Flash => "flash",
            Medium::Rotational => "reported rotational",
            Medium::Unknown => "medium unknown",
        }
        .to_owned(),
    ];
    match platform {
        Platform::Linux => parts.push(
            match volume.encryption {
                Encryption::DmCrypt | Encryption::FscryptDmCrypt => "dm-crypt",
                Encryption::Ecryptfs => "ecryptfs",
                Encryption::Fscrypt => "fscrypt",
                Encryption::NoneDetected => "no dm-crypt found",
                Encryption::NotChecked => "encryption unknown",
            }
            .to_owned(),
        ),
        // off and unknown are left out: off does not mean plaintext.
        Platform::Macos | Platform::Windows => match volume.view.protection {
            Some((VolumeEncryption::FileVault, Protection::Enabled)) => {
                parts.push("filevault on".to_owned());
            }
            Some((VolumeEncryption::BitLocker, Protection::Enabled)) => {
                parts.push("bitlocker on".to_owned());
            }
            Some((_, Protection::Disabled)) | None => {}
        },
    }
    if let Some(count) = volume.view.snapshots {
        let count = count as u64;
        parts.push(match volume.view.snapshot_kind {
            SnapshotKind::Local => crate::ui::count(count, "local snapshot", "local snapshots"),
            SnapshotKind::Shadow => crate::ui::count(count, "shadow copy", "shadow copies"),
        });
    }
    if let Some(reserved) = volume.reserved_bytes.filter(|&bytes| bytes > 0) {
        parts.push(format!(
            "{} reserved for root",
            crate::preview::human_bytes(reserved)
        ));
    }
    format!("{line}, {}.", parts.join(", "))
}

fn encryption_lines(volume: &Volume) -> Vec<String> {
    let mut lines = Vec::new();
    match volume.encryption {
        Encryption::DmCrypt | Encryption::FscryptDmCrypt => {
            lines.push(volume::dm_crypt(FILL_REACH));
        }
        Encryption::Ecryptfs => lines.push("  - ecryptfs mount: the fill is written encrypted to the lower filesystem and fills its free space. destroying the key is what makes the files below the mount unreadable.".to_owned()),
        Encryption::Fscrypt | Encryption::NoneDetected | Encryption::NotChecked => {}
    }
    if let Some((encryption, Protection::Enabled)) = volume.view.protection {
        let reach = match encryption {
            VolumeEncryption::FileVault => "on the internal disk of a mac with apple silicon or a t2 chip, data was encrypted even before filevault was turned on; on other disks and older macs, free blocks written before then may hold plain data, and the fill reaches those.".to_owned(),
            VolumeEncryption::BitLocker => format!(
                "with used-space-only encryption, free space written before bitlocker was turned on may hold plain data, and the fill reaches it. `manage-bde -status {}:` shows the mode.",
                volume::letter_word(volume.letter)
            ),
        };
        lines.push(format!(
            "{} {reach}",
            volume::volume_encryption_lead(encryption)
        ));
    }
    lines
}

fn layout_line(volume: &Volume) -> Option<String> {
    let mount = volume.mount.as_deref().map_or_else(
        || "<mount>".to_owned(),
        |mount| volume::shell_word(&crate::ui::shown(mount)),
    );
    if volume.filesystem() == Some("overlay") {
        return Some("  - overlay filesystem: the fill goes to the filesystem of the upper layer. lower layers and the free space of their filesystems are not filled; wipe those separately.".to_owned());
    }
    match volume.layout? {
        WriteLayout::CopyOnWrite => {
            let mut line = "  - copy-on-write filesystem: old versions of files are in free space once nothing refers to them, and the fill reaches them there. blocks held by snapshots or clones are not free; remove snapshots first, including those of other subvolumes, datasets or apfs volumes that share the same space.".to_owned();
            match volume.filesystem() {
                Some("btrfs") => line.push_str(&format!(
                    " `btrfs subvolume list -s {mount}` lists every snapshot on the filesystem."
                )),
                Some("zfs") => line.push_str(" `zfs list -t snapshot` lists them. a dataset quota limits the fill to that dataset's share of the pool."),
                _ => {}
            }
            Some(line)
        }
        WriteLayout::LogStructured => {
            let mut line = "  - log-structured filesystem: old data becomes free space only after the cleaner reclaims its segments. the fill reaches only what is free while it runs.".to_owned();
            if volume.filesystem() == Some("nilfs2") {
                line.push_str(" nilfs2 also keeps old data in checkpoints and snapshots until they are removed (`lscp` lists them).");
            }
            Some(line)
        }
        WriteLayout::Journaled(JournalMode::FullData) => Some(format!(
            "  - {} with data=journal: file contents also pass through the journal, which is not free space. the fill passes through it as well, but nothing checks what older contents stay there.",
            volume.filesystem().unwrap_or("ext4")
        )),
        // names in journals are covered by the general line.
        WriteLayout::Journaled(JournalMode::Ordered | JournalMode::Writeback) => None,
    }
}

/// a reported count above 0 gets its own line, a count of 0 only the volume line. an unknown apfs or
/// windows count says so in the same format; btrfs and zfs reuse the snapshot lines of the file
/// advice.
fn snapshot_lines(dir: &Path, volume: &Volume, platform: Platform) -> Option<String> {
    match volume.view.snapshots {
        Some(0) => None,
        Some(count) => {
            let kind = volume.view.snapshot_kind;
            let what = match kind {
                SnapshotKind::Local => {
                    crate::ui::count(count as u64, "local snapshot", "local snapshots")
                }
                SnapshotKind::Shadow => {
                    crate::ui::count(count as u64, "shadow copy", "shadow copies")
                }
            };
            let (keep, them) = if count == 1 {
                ("it keeps", "it")
            } else {
                ("they keep", "them")
            };
            Some(format!(
                "  - snapshots: the volume has {what}. blocks {keep} are not free space, so the fill cannot reach them. {} lists {them}.",
                crate::snapshots::listing(kind, volume.mount.as_deref(), volume.letter)
            ))
        }
        None => {
            let kind = match platform {
                Platform::Macos if volume.filesystem() == Some("apfs") => Some(SnapshotKind::Local),
                Platform::Windows if volume.known => Some(SnapshotKind::Shadow),
                Platform::Macos | Platform::Windows | Platform::Linux => None,
            };
            if let Some(kind) = kind {
                let result = crate::snapshots::volume_result(
                    kind,
                    None,
                    volume.mount.as_deref(),
                    volume.letter,
                );
                return Some(format!("  - snapshots: {result}."));
            }
            match crate::snapshots::explain(dir, volume.filesystem(), None)? {
                crate::snapshots::Line::Path(line) | crate::snapshots::Line::Volume(line) => {
                    Some(line)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Volume {
        Volume {
            filesystem: Some("ext4".to_owned()),
            layout: None,
            medium: Medium::Rotational,
            encryption: Encryption::NoneDetected,
            view: VolumeView::UNKNOWN,
            known: true,
            mount: Some(PathBuf::from("/m")),
            letter: None,
            trim: None,
            reserved_bytes: Some(0),
        }
    }

    // a directory that no snapshot tool knows, so only constructed facts decide the lines.
    fn lines(volume: &Volume, platform: Platform) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        lines_for(dir.path(), volume, platform)
    }

    fn text(volume: &Volume, platform: Platform) -> String {
        lines(volume, platform).join("\n")
    }

    #[test]
    fn a_plain_local_volume_gets_the_volume_and_general_lines() {
        assert_eq!(
            lines(&plain(), Platform::Linux),
            [
                "  - volume: ext4 mounted at /m, reported rotational, no dm-crypt found.",
                WIPE_GENERAL
            ]
        );
        let text = text(&plain(), Platform::Linux);
        assert!(
            !text.contains("hard disk") && !text.contains("spinning"),
            "{text}"
        );
    }

    #[test]
    fn journal_modes_are_named_and_only_full_data_gets_a_line() {
        let journaled = |filesystem: &str, mode| Volume {
            filesystem: Some(filesystem.to_owned()),
            layout: Some(WriteLayout::Journaled(mode)),
            ..plain()
        };
        let full = lines(&journaled("ext4", JournalMode::FullData), Platform::Linux);
        assert!(full[0].starts_with("  - volume: ext4 (data=journal) mounted at /m"));
        assert!(full[1].starts_with(
            "  - ext4 with data=journal: file contents also pass through the journal"
        ));
        assert!(
            text(&journaled("ext3", JournalMode::FullData), Platform::Linux)
                .contains("  - ext3 with data=journal:")
        );
        for (mode, word) in [
            (JournalMode::Ordered, "(data=ordered)"),
            (JournalMode::Writeback, "(data=writeback)"),
        ] {
            let lines = lines(&journaled("ext4", mode), Platform::Linux);
            assert!(lines[0].contains(word), "{lines:?}");
            assert_eq!(lines.len(), 2, "{lines:?}");
        }
    }

    #[test]
    fn copy_on_write_and_log_structured_layouts_get_their_own_lines() {
        let laid = |filesystem: &str, layout| Volume {
            filesystem: Some(filesystem.to_owned()),
            layout: Some(layout),
            ..plain()
        };
        let btrfs = text(&laid("btrfs", WriteLayout::CopyOnWrite), Platform::Linux);
        assert!(btrfs.contains("  - copy-on-write filesystem:"), "{btrfs}");
        assert!(
            btrfs.contains("other subvolumes, datasets or apfs volumes that share the same space."),
            "{btrfs}"
        );
        assert!(
            btrfs.contains("`btrfs subvolume list -s /m` lists every snapshot"),
            "{btrfs}"
        );
        assert!(btrfs.contains("(copy-on-write) mounted at /m"), "{btrfs}");
        let zfs = text(&laid("zfs", WriteLayout::CopyOnWrite), Platform::Linux);
        assert!(zfs.contains("a dataset quota limits the fill"), "{zfs}");
        let overlay = Volume {
            medium: Medium::Unknown,
            ..laid("overlay", WriteLayout::CopyOnWrite)
        };
        let overlay = text(&overlay, Platform::Linux);
        assert!(
            overlay.contains("fill goes to the filesystem of the upper layer"),
            "{overlay}"
        );
        assert!(!overlay.contains("copy-on-write filesystem:"), "{overlay}");
        assert!(!overlay.contains("storage medium unknown"), "{overlay}");
        let f2fs = text(&laid("f2fs", WriteLayout::LogStructured), Platform::Linux);
        assert!(f2fs.contains("  - log-structured filesystem:"), "{f2fs}");
        assert!(!f2fs.contains("nilfs2"), "{f2fs}");
        let nilfs2 = text(&laid("nilfs2", WriteLayout::LogStructured), Platform::Linux);
        assert!(nilfs2.contains("checkpoints and snapshots"), "{nilfs2}");
    }

    #[test]
    fn the_medium_reuses_the_file_advice_text() {
        let flash = lines(
            &Volume {
                medium: Medium::Flash,
                trim: Some(Trim::Plain),
                ..plain()
            },
            Platform::Linux,
        );
        assert_eq!(flash[1], volume::FLASH);
        assert_eq!(
            flash[2],
            "  - trim: after the fill, `fstrim -v /m` asks the drive to discard the unused blocks of /m. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
        );
        let unknown = Volume {
            medium: Medium::Unknown,
            ..plain()
        };
        assert_eq!(lines(&unknown, Platform::Linux)[1], volume::UNKNOWN_MEDIUM);
        assert!(lines(&unknown, Platform::Macos)[1].contains("`diskutil info /m`"));
        // the seek hint is never shown here.
        assert!(!text(&unknown, Platform::Windows).contains("seek penalty"));
        // trim needs flash.
        for platform in [Platform::Linux, Platform::Macos, Platform::Windows] {
            assert!(!text(&unknown, platform).contains("trim:"));
            assert!(
                text(
                    &Volume {
                        medium: Medium::Flash,
                        ..plain()
                    },
                    platform
                )
                .contains("  - trim: ")
            );
        }
    }

    #[test]
    fn encryption_unknown_never_reads_as_none() {
        let checked = |encryption| Volume {
            encryption,
            ..plain()
        };
        let unknown = text(&checked(Encryption::NotChecked), Platform::Linux);
        assert!(unknown.contains(", encryption unknown."), "{unknown}");
        assert!(!unknown.contains("no dm-crypt found"), "{unknown}");
        let dm_crypt = lines(&checked(Encryption::DmCrypt), Platform::Linux);
        assert!(dm_crypt[0].contains(", dm-crypt."), "{dm_crypt:?}");
        assert!(dm_crypt[1].contains("cryptsetup luksErase"), "{dm_crypt:?}");
        assert!(
            dm_crypt[1].ends_with(" the fill only reaches the encrypted blocks."),
            "{dm_crypt:?}"
        );
        let ecryptfs = text(&checked(Encryption::Ecryptfs), Platform::Linux);
        assert!(
            ecryptfs.contains("  - ecryptfs mount: the fill is written encrypted"),
            "{ecryptfs}"
        );
    }

    #[test]
    fn reserved_bytes_appear_only_when_reported_above_zero() {
        let reserved = |reserved_bytes| {
            lines(
                &Volume {
                    reserved_bytes,
                    ..plain()
                },
                Platform::Linux,
            )[0]
            .clone()
        };
        assert!(
            reserved(Some(6_549_825_126))
                .ends_with(", no dm-crypt found, 6.1 gib reserved for root.")
        );
        for nothing in [Some(0), None] {
            assert!(!reserved(nothing).contains("reserved"));
        }
    }

    fn apple(view: VolumeView) -> Volume {
        Volume {
            filesystem: Some("apfs".to_owned()),
            layout: Some(WriteLayout::CopyOnWrite),
            medium: Medium::Flash,
            encryption: Encryption::NotChecked,
            view,
            known: true,
            mount: Some(PathBuf::from("/System/Volumes/Data")),
            letter: None,
            trim: None,
            reserved_bytes: Some(0),
        }
    }

    fn view(
        snapshots: Option<usize>,
        kind: SnapshotKind,
        protection: Option<(VolumeEncryption, Protection)>,
    ) -> VolumeView {
        VolumeView {
            snapshots,
            snapshot_kind: kind,
            protection,
        }
    }

    #[test]
    fn the_volume_line_shows_volume_encryption_only_when_on() {
        let filevault = |state| {
            apple(view(
                Some(2),
                SnapshotKind::Local,
                Some((VolumeEncryption::FileVault, state)),
            ))
        };
        let on = lines(&filevault(Protection::Enabled), Platform::Macos);
        assert_eq!(
            on[0],
            "  - volume: apfs (copy-on-write) mounted at /System/Volumes/Data, flash, filevault on, 2 local snapshots."
        );
        assert!(on.iter().any(|line| line
            == "  - filevault: the volume is encrypted. on the internal disk of a mac with apple silicon or a t2 chip, data was encrypted even before filevault was turned on; on other disks and older macs, free blocks written before then may hold plain data, and the fill reaches those."));
        // the file advice about one file and recovery keys is left out of a fill.
        assert!(
            !on.iter()
                .any(|line| line.contains("not one file") || line.contains("recovery key")),
            "{on:?}"
        );
        for hidden in [
            filevault(Protection::Disabled),
            apple(view(Some(2), SnapshotKind::Local, None)),
        ] {
            let lines = lines(&hidden, Platform::Macos);
            assert_eq!(
                lines[0],
                "  - volume: apfs (copy-on-write) mounted at /System/Volumes/Data, flash, 2 local snapshots."
            );
            assert!(
                !lines.iter().any(|line| line.contains("filevault")),
                "{lines:?}"
            );
        }
        let ntfs = |protection, snapshots| Volume {
            filesystem: Some("ntfs".to_owned()),
            layout: None,
            mount: None,
            letter: Some('C'),
            reserved_bytes: None,
            ..apple(view(snapshots, SnapshotKind::Shadow, protection))
        };
        assert_eq!(
            lines(
                &ntfs(
                    Some((VolumeEncryption::BitLocker, Protection::Disabled)),
                    Some(0)
                ),
                Platform::Windows
            )[0],
            "  - volume: ntfs, flash, 0 shadow copies."
        );
        let bitlocker = lines(
            &ntfs(
                Some((VolumeEncryption::BitLocker, Protection::Enabled)),
                None,
            ),
            Platform::Windows,
        );
        assert_eq!(bitlocker[0], "  - volume: ntfs, flash, bitlocker on.");
        assert!(bitlocker.iter().any(|line| line
            == "  - bitlocker: the volume is encrypted. with used-space-only encryption, free space written before bitlocker was turned on may hold plain data, and the fill reaches it. `manage-bde -status C:` shows the mode."));
        let unlettered = lines(
            &Volume {
                letter: None,
                ..ntfs(
                    Some((VolumeEncryption::BitLocker, Protection::Enabled)),
                    None,
                )
            },
            Platform::Windows,
        );
        assert!(
            unlettered
                .iter()
                .any(|line| line.ends_with("`manage-bde -status <letter>:` shows the mode.")),
            "{unlettered:?}"
        );
        // the linux words never appear on macos and windows.
        for line in [&on[0], &bitlocker[0]] {
            assert!(
                !line.contains("encryption unknown") && !line.contains("dm-crypt"),
                "{line}"
            );
        }
    }

    #[test]
    fn snapshot_counts_above_zero_get_their_own_line() {
        let local = |count| {
            text(
                &apple(view(count, SnapshotKind::Local, None)),
                Platform::Macos,
            )
        };
        assert!(local(Some(3)).contains("  - snapshots: the volume has 3 local snapshots. blocks they keep are not free space, so the fill cannot reach them. `diskutil apfs listSnapshots /System/Volumes/Data` lists them."));
        assert!(local(Some(1)).contains("  - snapshots: the volume has 1 local snapshot. blocks it keeps are not free space, so the fill cannot reach them. `diskutil apfs listSnapshots /System/Volumes/Data` lists it."));
        assert!(!local(Some(0)).contains("  - snapshots:"));
        assert!(local(Some(0)).contains(", 0 local snapshots."));
        // the observed apfs volume decides, never the filesystem of the temporary directory: an
        // unknown count gets the line that says so and no count in the volume line.
        let unknown = lines(
            &apple(view(None, SnapshotKind::Local, None)),
            Platform::Macos,
        );
        assert!(!unknown[0].contains("local snapshot"), "{unknown:?}");
        assert_eq!(
            unknown
                .iter()
                .filter(|line| line.starts_with("  - snapshots: "))
                .collect::<Vec<_>>(),
            [
                "  - snapshots: local snapshots could not be counted; `diskutil apfs listSnapshots /System/Volumes/Data` lists them."
            ],
            "{unknown:?}"
        );
        let hfs = Volume {
            filesystem: Some("hfs".to_owned()),
            layout: None,
            ..apple(view(None, SnapshotKind::Local, None))
        };
        assert!(!text(&hfs, Platform::Macos).contains("  - snapshots:"));
        let shadow = |count| {
            let volume = Volume {
                filesystem: Some("ntfs".to_owned()),
                layout: None,
                mount: None,
                letter: Some('D'),
                ..apple(view(count, SnapshotKind::Shadow, None))
            };
            text(&volume, Platform::Windows)
        };
        assert!(shadow(Some(3)).contains("  - snapshots: the volume has 3 shadow copies. blocks they keep are not free space, so the fill cannot reach them. `vssadmin list shadows /for=D:` lists them."));
        assert!(shadow(Some(1)).contains("the volume has 1 shadow copy. blocks it keeps"));
        assert!(shadow(None).contains(
            "\n  - snapshots: shadow copies could not be counted; `vssadmin list shadows /for=D:` lists them.\n"
        ));
        assert!(!shadow(Some(0)).contains("  - snapshots:"));
    }

    #[test]
    fn the_text_never_promises_and_ends_with_the_general_limits() {
        let mut volumes = vec![plain()];
        for medium in [Medium::Flash, Medium::Unknown] {
            for encryption in [
                Encryption::DmCrypt,
                Encryption::Ecryptfs,
                Encryption::NotChecked,
            ] {
                for layout in [
                    None,
                    Some(WriteLayout::CopyOnWrite),
                    Some(WriteLayout::LogStructured),
                    Some(WriteLayout::Journaled(JournalMode::FullData)),
                ] {
                    for protection in [
                        None,
                        Some((VolumeEncryption::FileVault, Protection::Enabled)),
                        Some((VolumeEncryption::BitLocker, Protection::Disabled)),
                    ] {
                        volumes.push(Volume {
                            medium,
                            encryption,
                            layout,
                            view: view(Some(2), SnapshotKind::Local, protection),
                            trim: Some(Trim::Online),
                            ..plain()
                        });
                    }
                }
            }
        }
        for volume in &volumes {
            for platform in [Platform::Linux, Platform::Macos, Platform::Windows] {
                let lines = lines(volume, platform);
                assert_eq!(lines.last().map(String::as_str), Some(WIPE_GENERAL));
                let text = lines.join("\n").to_lowercase();
                assert!(
                    !text.contains("securely") && !text.contains("guarantee"),
                    "{text}"
                );
                assert_eq!(
                    text.matches("unrecoverable").count(),
                    text.matches("proves that data is unrecoverable").count(),
                    "{text}"
                );
                assert!(
                    !text.contains("not encrypted") && !text.contains("plaintext"),
                    "{text}"
                );
            }
        }
    }
}
