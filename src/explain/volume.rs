//! advice about the volumes under the targets: medium, trim and volume encryption. the text for each
//! platform is chosen at run time from a parameter, so every variant is tested on every platform.

use std::path::{Path, PathBuf};

use crate::preview::EntryAssessment;
use crate::storage::{Medium, Protection, VolumeEncryption, VolumeView};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Platform {
    Linux,
    Macos,
    Windows,
}

impl Platform {
    pub(crate) const CURRENT: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::Macos
    } else {
        Self::Linux
    };
}

/// what trim would do after the operation: the erase of paths or the free-space fill.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Op {
    Erase,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos", windows)),
        allow(dead_code)
    )]
    Fill,
}

impl Op {
    fn noun(self) -> &'static str {
        match self {
            Self::Erase => "erase",
            Self::Fill => "fill",
        }
    }
}

/// what the linux discard facts say about trim, in order of precedence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) enum Trim {
    /// the whole device stack was read and no queue accepts discard.
    Refused,
    /// the mount discards freed blocks as they are released.
    Online,
    /// a layer could not be read, or a layer does not pass discard.
    MayFail,
    /// every observed queue accepts discard.
    Plain,
}

/// the volume of one or more targets, named by the first of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) path: PathBuf,
    /// the volume identity was read; otherwise the record stands for one target alone.
    pub(crate) known: bool,
    pub(crate) medium: Medium,
    pub(crate) view: VolumeView,
    pub(crate) mount: Option<PathBuf>,
    pub(crate) seek_penalty: Option<bool>,
    /// linux only: what the discard facts of the mount allow.
    pub(crate) trim: Option<Trim>,
}

/// one record per volume, and the record of each target in argument order.
#[derive(Debug, Default)]
pub(crate) struct Volumes {
    pub(crate) records: Vec<Record>,
    pub(crate) of_target: Vec<usize>,
}

/// reads the volume facts of every command-line target once per volume. the facts never say
/// anything about one object.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) fn observe(paths: &[PathBuf], entries: &[EntryAssessment]) -> Volumes {
    let mut volumes = Volumes::default();
    // a target whose volume identity is unknown never shares a record.
    let mut ids: Vec<Option<crate::storage::facts::VolumeId>> = Vec::new();
    for path in paths {
        let facts = crate::assessment::observe_storage(path).volume;
        if let Some(id) = &facts.volume
            && let Some(index) = ids.iter().position(|seen| seen.as_ref() == Some(id))
        {
            volumes.of_target.push(index);
            continue;
        }
        let medium = entries
            .iter()
            .find(|entry| entry.path == *path)
            .map_or(facts.medium(), |entry| entry.assessment.medium());
        #[cfg(target_os = "linux")]
        let trim = facts.volume.is_some().then(|| trim_of(&facts.discard));
        #[cfg(not(target_os = "linux"))]
        let trim = None;
        volumes.of_target.push(volumes.records.len());
        ids.push(facts.volume.clone());
        volumes.records.push(Record {
            path: path.clone(),
            known: facts.volume.is_some(),
            medium,
            view: facts.view(),
            mount: facts.mount().map(Path::to_path_buf),
            seek_penalty: facts.seek_penalty(),
            trim,
        });
    }
    volumes
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) fn observe(_paths: &[PathBuf], _entries: &[EntryAssessment]) -> Volumes {
    Volumes::default()
}

/// precedence: a complete stack that refuses discard everywhere, then an online discard mount
/// option, then any gap or refusing layer, then a stack that accepts discard. `nodiscard` is not on.
#[cfg(target_os = "linux")]
pub(crate) fn trim_of(discard: &crate::storage::facts::DiscardFacts) -> Trim {
    use crate::storage::facts::{Evidence, MountDiscard};
    let limits: Option<Vec<u64>> = discard
        .stack
        .as_ref()
        .filter(|stack| stack.complete)
        .and_then(|stack| {
            stack
                .queues
                .iter()
                .map(|(_, limit)| match limit {
                    Evidence::Reported { value, .. } => Some(*value),
                    Evidence::Unknown => None,
                })
                .collect()
        });
    let limits = limits.filter(|limits| !limits.is_empty());
    if limits
        .as_ref()
        .is_some_and(|limits| limits.iter().all(|&limit| limit == 0))
    {
        return Trim::Refused;
    }
    if matches!(
        discard.mount_option,
        Evidence::Reported {
            value: MountDiscard::Enabled | MountDiscard::Sync | MountDiscard::Async,
            ..
        }
    ) {
        return Trim::Online;
    }
    match limits {
        Some(limits) if limits.iter().all(|&limit| limit > 0) => Trim::Plain,
        _ => Trim::MayFail,
    }
}

pub(super) const FLASH: &str = "  - flash storage (ssd, usb stick, sd card): the drive may keep old blocks that an overwrite never reaches. only the drive's own erase of the whole disk, or destroying the key of encryption that was on before the data was written, is designed to reach them. the documentation explains this under \"before selling or giving away a device\".";

pub(super) const UNKNOWN_MEDIUM: &str = "  - storage medium unknown: `lsblk -d -o NAME,ROTA,TRAN,MODEL` shows what the kernel reports. ROTA 1 is only a report: usb bridges, removable media and virtual disks often claim it, and 0 can also be a virtual disk.";

/// the last sentence for an erase of paths, after the volume encryption lines.
pub(super) const FILE_REACH: &str = "an overwrite of one file only reaches the encrypted blocks.";

pub(super) fn dm_crypt(reach: &str) -> String {
    format!(
        "  - dm-crypt volume: what is unreadable without the key is the whole volume, not one file. for a luks volume `cryptsetup luksErase /dev/<device>` removes every key slot, which makes the volume unreadable unless a header or key backup exists, so check `<device>` first. other dm-crypt types have no such command. {reach}"
    )
}

/// the first sentence of every line about a volume whose filevault or bitlocker protection is
/// reported on.
pub(super) fn volume_encryption_lead(encryption: VolumeEncryption) -> &'static str {
    match encryption {
        VolumeEncryption::FileVault => "  - filevault: the volume is encrypted.",
        VolumeEncryption::BitLocker => "  - bitlocker: the volume is encrypted.",
    }
}

/// the line for an erase of paths on a volume whose filevault or bitlocker protection is reported on.
pub(super) fn volume_encryption(encryption: VolumeEncryption, reach: &str) -> String {
    let keys = match encryption {
        VolumeEncryption::FileVault => {
            "erasing the volume replaces its key; until then a saved recovery key still opens it."
        }
        VolumeEncryption::BitLocker => {
            "recovery keys saved elsewhere (a microsoft account, a file, a printout) still open it."
        }
    };
    format!(
        "{} what is unreadable without the key is the whole volume, not one file. {keys} {reach}",
        volume_encryption_lead(encryption)
    )
}

/// one line per volume encryption that is reported on for some volume. off and unknown say nothing
/// here: off does not mean plaintext.
pub(super) fn encryption_lines(records: &[Record]) -> Vec<String> {
    let mut found = Vec::new();
    for record in records {
        if let Some((encryption, Protection::Enabled)) = record.view.protection
            && !found.contains(&encryption)
        {
            found.push(encryption);
        }
    }
    found
        .into_iter()
        .map(|encryption| volume_encryption(encryption, FILE_REACH))
        .collect()
}

/// the medium line for a known filesystem whose medium is unknown. the windows seek-penalty hint is
/// added only when every such volume reports the same value.
pub(super) fn unknown_medium(
    platform: Platform,
    mount: Option<&Path>,
    seek_penalty: Option<bool>,
) -> String {
    match platform {
        Platform::Linux => UNKNOWN_MEDIUM.to_owned(),
        Platform::Macos => format!(
            "  - storage medium unknown: `diskutil info {}` shows \"Solid State\" only when macos knows it. external enclosures and fusion drives often do not tell.",
            shell_word(&mount.map_or_else(|| "/".to_owned(), crate::ui::shown))
        ),
        Platform::Windows => {
            let hint = match seek_penalty {
                Some(false) => {
                    " the driver reports no seek penalty, as ssds usually do, but virtual and raid disks can too, so this is only a hint."
                }
                Some(true) => {
                    " the driver reports a seek penalty, as spinning disks usually do; this is only a hint."
                }
                None => "",
            };
            format!(
                "  - storage medium unknown: `Get-PhysicalDisk | Format-Table FriendlyName,BusType,MediaType` shows what windows reports. if it says SSD, treat it as flash: the drive may keep old blocks that an overwrite never reaches. only an nvme bus counts as flash here; usb, raid and virtual disks often report nothing reliable.{hint}"
            )
        }
    }
}

/// the unknown-medium line from the records of the volumes whose medium is unknown.
pub(super) fn unknown_medium_for(records: &[Record], platform: Platform) -> String {
    let unknown: Vec<&Record> = records
        .iter()
        .filter(|record| record.medium == Medium::Unknown)
        .collect();
    let mount = unknown.iter().find_map(|record| record.mount.as_deref());
    let seek_penalty = match unknown.first().map(|record| record.seek_penalty) {
        Some(Some(value))
            if unknown
                .iter()
                .all(|record| record.seek_penalty == Some(value)) =>
        {
            Some(value)
        }
        _ => None,
    };
    unknown_medium(platform, mount, seek_penalty)
}

/// the end of every trim line that asks the drive to discard blocks.
const NOT_AN_ERASE: &str =
    "trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks.";

/// the linux trim line for one mount. an unknown mount is printed as `<mount>`.
pub(super) fn linux_trim(trim: Trim, mount: Option<&Path>, op: Op) -> String {
    let (prose, word) = match mount {
        Some(mount) => (
            crate::ui::shown(mount),
            shell_word(&crate::ui::shown(mount)),
        ),
        None => ("<mount>".to_owned(), "<mount>".to_owned()),
    };
    let op = op.noun();
    match trim {
        Trim::Refused => format!(
            "  - trim: the device stack under {prose} does not accept discard, so freed blocks cannot be passed to the drive."
        ),
        Trim::Online => format!(
            "  - trim: {prose} is mounted with online discard, so the blocks this {op} frees are passed to the drive as they are released. {NOT_AN_ERASE}"
        ),
        Trim::MayFail => format!(
            "  - trim: after the {op}, `fstrim -v {word}` asks the drive to discard the unused blocks of {prose}; it may fail if a layer below does not pass discard. {NOT_AN_ERASE}"
        ),
        Trim::Plain => format!(
            "  - trim: after the {op}, `fstrim -v {word}` asks the drive to discard the unused blocks of {prose}. {NOT_AN_ERASE}"
        ),
    }
}

pub(super) fn macos_trim() -> String {
    format!(
        "  - trim: macos usually trims ssds by itself; `system_profiler SPNVMeDataType SPSerialATADataType | grep TRIM` shows whether it is on. {NOT_AN_ERASE}"
    )
}

/// an unknown drive letter is printed as `<letter>`.
pub(super) fn windows_trim(letter: Option<char>, op: Op) -> String {
    format!(
        "  - trim: windows trims ssds when files are deleted and again on a schedule; `Optimize-Volume -DriveLetter {} -ReTrim` trims all free space now, after the {}. {NOT_AN_ERASE}",
        letter_word(letter),
        op.noun()
    )
}

/// a drive letter for a printed command, `<letter>` when unknown.
pub(super) fn letter_word(letter: Option<char>) -> String {
    letter.map_or_else(|| "<letter>".to_owned(), String::from)
}

/// trim lines for the flash volumes, once per mount or drive letter. the text never says that trim
/// erases anything.
pub(super) fn trim_lines(records: &[Record], platform: Platform, op: Op) -> Vec<String> {
    let flash = records
        .iter()
        .filter(|record| record.medium == Medium::Flash);
    let mut lines: Vec<String> = Vec::new();
    match platform {
        Platform::Macos => lines.push(macos_trim()),
        Platform::Linux => {
            for record in flash {
                let line = linux_trim(
                    record.trim.unwrap_or(Trim::MayFail),
                    record.mount.as_deref(),
                    op,
                );
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        Platform::Windows => {
            for record in flash {
                let line = windows_trim(drive_letter(&record.path.to_string_lossy()), op);
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
    }
    // the flash entry may lie below a target whose own medium is not known.
    if lines.is_empty() {
        lines.push(match platform {
            Platform::Linux => linux_trim(Trim::MayFail, None, op),
            Platform::Macos => macos_trim(),
            Platform::Windows => windows_trim(None, op),
        });
    }
    lines
}

/// the drive letter of a windows path (`C:\x`, `\\?\C:\x`), `None` for relative or unc paths.
pub(super) fn drive_letter(path: &str) -> Option<char> {
    let absolute;
    let path = if cfg!(windows) && !path.starts_with('\\') && path.get(1..2) != Some(":") {
        absolute = std::path::absolute(path)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        absolute.as_str()
    } else {
        path
    };
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let mut chars = path.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':')).then(|| letter.to_ascii_uppercase())
}

/// a word for a printed shell command: quoted with single quotes unless it is plain.
pub(crate) fn shell_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'/' | b'.' | b'_' | b'+' | b':' | b'@' | b'%' | b'-')
        });
    if plain {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(medium: Medium) -> Record {
        Record {
            path: PathBuf::from("/m/x"),
            known: true,
            medium,
            view: VolumeView::UNKNOWN,
            mount: Some(PathBuf::from("/m")),
            seek_penalty: None,
            trim: None,
        }
    }

    const BANNED: [&str; 4] = ["unrecoverable", "guarantee", "securely", "trim erases"];

    fn assert_honest(text: &str) {
        let text = text.to_lowercase();
        for banned in BANNED {
            assert!(!text.contains(banned), "{banned}: {text}");
        }
    }

    #[test]
    fn unknown_medium_text_is_chosen_per_platform() {
        let linux = unknown_medium(Platform::Linux, Some(Path::new("/m")), Some(false));
        assert_eq!(linux, UNKNOWN_MEDIUM);
        assert!(linux.contains("ROTA 1 is only a report"));
        let macos = unknown_medium(
            Platform::Macos,
            Some(Path::new("/System/Volumes/Data")),
            None,
        );
        assert_eq!(
            macos,
            "  - storage medium unknown: `diskutil info /System/Volumes/Data` shows \"Solid State\" only when macos knows it. external enclosures and fusion drives often do not tell."
        );
        assert!(unknown_medium(Platform::Macos, None, None).contains("`diskutil info /`"));
        let windows = unknown_medium(Platform::Windows, None, None);
        assert!(windows.contains("Get-PhysicalDisk"), "{windows}");
        assert!(
            windows.contains("if it says SSD, treat it as flash: the drive may keep old blocks that an overwrite never reaches. only an nvme bus"),
            "{windows}"
        );
        assert!(!windows.contains("seek penalty"), "{windows}");
        for text in [&macos, &windows] {
            assert!(!text.contains("lsblk"), "{text}");
            assert!(!text.contains("spinning disk"), "{text}");
            assert_honest(text);
        }
    }

    #[test]
    fn the_seek_hint_needs_every_unknown_volume_to_agree() {
        let with = |values: &[Option<bool>]| {
            let records: Vec<Record> = values
                .iter()
                .map(|&seek_penalty| Record {
                    seek_penalty,
                    ..record(Medium::Unknown)
                })
                .collect();
            unknown_medium_for(&records, Platform::Windows)
        };
        assert!(with(&[Some(false), Some(false)]).ends_with(
            " the driver reports no seek penalty, as ssds usually do, but virtual and raid disks can too, so this is only a hint."
        ));
        assert!(with(&[Some(true)]).ends_with(
            " the driver reports a seek penalty, as spinning disks usually do; this is only a hint."
        ));
        for disagree in [&[Some(true), Some(false)][..], &[Some(true), None], &[None]] {
            assert!(!with(disagree).contains("seek penalty"), "{disagree:?}");
        }
        // a flash volume does not take part.
        let records = [
            Record {
                seek_penalty: Some(false),
                ..record(Medium::Unknown)
            },
            Record {
                seek_penalty: Some(true),
                ..record(Medium::Flash)
            },
        ];
        assert!(unknown_medium_for(&records, Platform::Windows).contains("no seek penalty"));
        assert!(!unknown_medium_for(&records, Platform::Linux).contains("seek"));
    }

    #[test]
    fn volume_encryption_is_named_once_and_only_when_on() {
        let on = |encryption| Record {
            view: VolumeView {
                protection: Some((encryption, Protection::Enabled)),
                ..VolumeView::UNKNOWN
            },
            ..record(Medium::Flash)
        };
        let off = Record {
            view: VolumeView {
                protection: Some((VolumeEncryption::FileVault, Protection::Disabled)),
                ..VolumeView::UNKNOWN
            },
            ..record(Medium::Flash)
        };
        let lines = encryption_lines(&[
            on(VolumeEncryption::FileVault),
            on(VolumeEncryption::FileVault),
        ]);
        assert_eq!(
            lines,
            [
                "  - filevault: the volume is encrypted. what is unreadable without the key is the whole volume, not one file. erasing the volume replaces its key; until then a saved recovery key still opens it. an overwrite of one file only reaches the encrypted blocks."
            ]
        );
        assert_eq!(
            encryption_lines(&[on(VolumeEncryption::BitLocker)]),
            [
                "  - bitlocker: the volume is encrypted. what is unreadable without the key is the whole volume, not one file. recovery keys saved elsewhere (a microsoft account, a file, a printout) still open it. an overwrite of one file only reaches the encrypted blocks."
            ]
        );
        assert!(encryption_lines(&[off, record(Medium::Flash)]).is_empty());
        for line in lines {
            assert!(!line.contains("not encrypted") && !line.contains("plaintext"));
            assert_honest(&line);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn trim_follows_the_discard_precedence() {
        use crate::device::linux::topology::DeviceNumber;
        use crate::storage::facts::{DiscardFacts, DiscardStack, Evidence, MountDiscard};

        let queue = |minor, limit: Option<u64>| {
            (
                DeviceNumber { major: 8, minor },
                limit.map_or(Evidence::Unknown, |value| Evidence::Reported {
                    value,
                    source: crate::storage::facts::Source::LinuxDiscardQueue,
                }),
            )
        };
        let option = |value| Evidence::Reported {
            value,
            source: crate::storage::facts::Source::MountInfoDiscard,
        };
        let facts = |mount_option, queues: Option<(Vec<_>, bool)>| DiscardFacts {
            mount_option,
            stack: queues.map(|(queues, complete)| DiscardStack { queues, complete }),
        };
        let zero = Some((vec![queue(0, Some(0)), queue(1, Some(0))], true));
        let accepts = Some((vec![queue(0, Some(4096))], true));
        // a complete stack that refuses discard beats an enabled option.
        assert_eq!(
            trim_of(&facts(option(MountDiscard::Enabled), zero.clone())),
            Trim::Refused
        );
        for enabled in [
            MountDiscard::Enabled,
            MountDiscard::Sync,
            MountDiscard::Async,
        ] {
            assert_eq!(trim_of(&facts(option(enabled), None)), Trim::Online);
            assert_eq!(
                trim_of(&facts(option(enabled), accepts.clone())),
                Trim::Online
            );
        }
        // nodiscard is not on.
        assert_eq!(
            trim_of(&facts(option(MountDiscard::Disabled), accepts.clone())),
            Trim::Plain
        );
        assert_eq!(trim_of(&facts(Evidence::Unknown, accepts)), Trim::Plain);
        for gap in [
            None,
            Some((vec![queue(0, Some(4096))], false)),
            Some((vec![queue(0, Some(4096)), queue(1, None)], true)),
            Some((vec![queue(0, Some(4096)), queue(1, Some(0))], true)),
            Some((Vec::new(), true)),
        ] {
            assert_eq!(
                trim_of(&facts(Evidence::Unknown, gap.clone())),
                Trim::MayFail,
                "{gap:?}"
            );
        }
        assert_eq!(
            trim_of(&facts(option(MountDiscard::Disabled), zero)),
            Trim::Refused
        );
    }

    #[test]
    fn linux_trim_lines_name_the_mount_and_leave_the_decision_to_the_drive() {
        let home = Some(Path::new("/home"));
        assert_eq!(
            linux_trim(Trim::Refused, home, Op::Erase),
            "  - trim: the device stack under /home does not accept discard, so freed blocks cannot be passed to the drive."
        );
        assert_eq!(
            linux_trim(Trim::Online, home, Op::Erase),
            "  - trim: /home is mounted with online discard, so the blocks this erase frees are passed to the drive as they are released. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
        );
        assert_eq!(
            linux_trim(Trim::MayFail, home, Op::Erase),
            "  - trim: after the erase, `fstrim -v /home` asks the drive to discard the unused blocks of /home; it may fail if a layer below does not pass discard. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
        );
        assert_eq!(
            linux_trim(Trim::Plain, home, Op::Erase),
            "  - trim: after the erase, `fstrim -v /home` asks the drive to discard the unused blocks of /home. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
        );
        assert!(linux_trim(Trim::MayFail, None, Op::Erase).contains("`fstrim -v <mount>`"));
        assert!(linux_trim(Trim::Plain, home, Op::Fill).contains("after the fill,"));
        assert!(
            linux_trim(Trim::Plain, Some(Path::new("/mnt/my disk")), Op::Erase)
                .contains("`fstrim -v '/mnt/my disk'`")
        );
        for trim in [Trim::Refused, Trim::Online, Trim::MayFail, Trim::Plain] {
            assert_honest(&linux_trim(trim, home, Op::Erase));
        }
    }

    #[test]
    fn trim_lines_need_flash_and_are_given_once_per_mount_or_letter() {
        let flash = |path: &str, mount: &str, trim| Record {
            path: PathBuf::from(path),
            mount: Some(PathBuf::from(mount)),
            trim,
            ..record(Medium::Flash)
        };
        let records = [
            flash("/home/a", "/home", Some(Trim::Plain)),
            flash("/home/b", "/home", Some(Trim::Plain)),
            flash("/srv/c", "/srv", Some(Trim::Online)),
            Record {
                trim: Some(Trim::Plain),
                ..record(Medium::Unknown)
            },
        ];
        let lines = trim_lines(&records, Platform::Linux, Op::Erase);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("`fstrim -v /home`"));
        assert!(lines[1].contains("/srv is mounted with online discard"));
        // no flash record, but a flash entry below: the mount is unknown.
        assert_eq!(
            trim_lines(&[record(Medium::Unknown)], Platform::Linux, Op::Erase),
            [linux_trim(Trim::MayFail, None, Op::Erase)]
        );

        let windows = [
            flash(r"C:\Users\a", "", None),
            flash(r"\\?\c:\b", "", None),
            flash(r"D:\x", "", None),
        ];
        let lines = trim_lines(&windows, Platform::Windows, Op::Erase);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(
            lines[0],
            "  - trim: windows trims ssds when files are deleted and again on a schedule; `Optimize-Volume -DriveLetter C -ReTrim` trims all free space now, after the erase. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
        );
        assert!(lines[1].contains("-DriveLetter D "));
        assert!(
            trim_lines(
                &[flash(r"\\server\share\x", "", None)],
                Platform::Windows,
                Op::Fill
            )[0]
            .contains("-DriveLetter <letter> -ReTrim` trims all free space now, after the fill.")
        );
        let macos = trim_lines(&[record(Medium::Flash)], Platform::Macos, Op::Erase);
        assert_eq!(
            macos,
            [
                "  - trim: macos usually trims ssds by itself; `system_profiler SPNVMeDataType SPSerialATADataType | grep TRIM` shows whether it is on. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
            ]
        );
        for line in lines.iter().chain(&macos) {
            assert_honest(line);
        }
    }

    #[test]
    fn drive_letters_come_from_disk_and_verbatim_disk_prefixes() {
        assert_eq!(drive_letter(r"C:\x"), Some('C'));
        assert_eq!(drive_letter(r"d:\x"), Some('D'));
        assert_eq!(drive_letter(r"\\?\E:\x"), Some('E'));
        assert_eq!(drive_letter(r"\\server\share"), None);
        assert_eq!(drive_letter(r"\\?\UNC\server\share"), None);
        assert_eq!(drive_letter(r"\\?\Volume{x}\a"), None);
    }

    #[test]
    fn shell_words_are_quoted_only_when_needed() {
        assert_eq!(shell_word("/System/Volumes/Data"), "/System/Volumes/Data");
        assert_eq!(shell_word("/a-b_c.d+e:f@g%h"), "/a-b_c.d+e:f@g%h");
        assert_eq!(shell_word("/Volumes/My Disk"), "'/Volumes/My Disk'");
        assert_eq!(shell_word("/Volumes/it's"), r"'/Volumes/it'\''s'");
        assert_eq!(shell_word(""), "''");
    }
}
