//! advice about the volume a free-space fill would use: medium, trim and volume encryption. the text
//! for each platform is chosen at run time from a parameter, so every variant is tested on every
//! platform.

use std::path::{Path, PathBuf};

use crate::storage::{Medium, VolumeEncryption};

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

/// the volume a fill would use, named by the filled directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) path: PathBuf,
    pub(crate) medium: Medium,
    pub(crate) mount: Option<PathBuf>,
    /// linux only: what the discard facts of the mount allow.
    pub(crate) trim: Option<Trim>,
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

/// the medium line for a known filesystem whose medium is unknown. the windows seek-penalty hint is
/// added only when it is known.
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

/// the end of every trim line that asks the drive to discard blocks.
const NOT_AN_ERASE: &str =
    "trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks.";

/// the linux trim line for one mount. an unknown mount is printed as `<mount>`.
pub(super) fn linux_trim(trim: Trim, mount: Option<&Path>) -> String {
    let (prose, word) = match mount {
        Some(mount) => (
            crate::ui::shown(mount),
            shell_word(&crate::ui::shown(mount)),
        ),
        None => ("<mount>".to_owned(), "<mount>".to_owned()),
    };
    match trim {
        Trim::Refused => format!(
            "  - trim: the device stack under {prose} does not accept discard, so freed blocks cannot be passed to the drive."
        ),
        Trim::Online => format!(
            "  - trim: {prose} is mounted with online discard, so the blocks this fill frees are passed to the drive as they are released. {NOT_AN_ERASE}"
        ),
        Trim::MayFail => format!(
            "  - trim: after the fill, `fstrim -v {word}` asks the drive to discard the unused blocks of {prose}; it may fail if a layer below does not pass discard. {NOT_AN_ERASE}"
        ),
        Trim::Plain => format!(
            "  - trim: after the fill, `fstrim -v {word}` asks the drive to discard the unused blocks of {prose}. {NOT_AN_ERASE}"
        ),
    }
}

pub(super) fn macos_trim() -> String {
    format!(
        "  - trim: macos usually trims ssds by itself; `system_profiler SPNVMeDataType SPSerialATADataType | grep TRIM` shows whether it is on. {NOT_AN_ERASE}"
    )
}

/// an unknown drive letter is printed as `<letter>`.
pub(super) fn windows_trim(letter: Option<char>) -> String {
    format!(
        "  - trim: windows trims ssds when files are deleted and again on a schedule; `Optimize-Volume -DriveLetter {} -ReTrim` trims all free space now, after the fill. {NOT_AN_ERASE}",
        letter_word(letter)
    )
}

/// a drive letter for a printed command, `<letter>` when unknown.
pub(super) fn letter_word(letter: Option<char>) -> String {
    letter.map_or_else(|| "<letter>".to_owned(), String::from)
}

/// trim lines for the flash volumes, once per mount or drive letter. the text never says that trim
/// erases anything.
pub(super) fn trim_lines(records: &[Record], platform: Platform) -> Vec<String> {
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
                );
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        Platform::Windows => {
            for record in flash {
                let line = windows_trim(drive_letter(&record.path.to_string_lossy()));
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
    }
    // the flash entry may lie below a directory whose own medium is not known.
    if lines.is_empty() {
        lines.push(match platform {
            Platform::Linux => linux_trim(Trim::MayFail, None),
            Platform::Macos => macos_trim(),
            Platform::Windows => windows_trim(None),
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
            medium,
            mount: Some(PathBuf::from("/m")),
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
        assert!(
            unknown_medium(Platform::Windows, None, Some(false)).ends_with(
                " the driver reports no seek penalty, as ssds usually do, but virtual and raid disks can too, so this is only a hint."
            )
        );
        for text in [&macos, &windows] {
            assert!(!text.contains("lsblk"), "{text}");
            assert!(!text.contains("spinning disk"), "{text}");
            assert_honest(text);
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
            linux_trim(Trim::Refused, home),
            "  - trim: the device stack under /home does not accept discard, so freed blocks cannot be passed to the drive."
        );
        assert_eq!(
            linux_trim(Trim::Online, home),
            "  - trim: /home is mounted with online discard, so the blocks this fill frees are passed to the drive as they are released. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
        );
        assert_eq!(
            linux_trim(Trim::MayFail, home),
            "  - trim: after the fill, `fstrim -v /home` asks the drive to discard the unused blocks of /home; it may fail if a layer below does not pass discard. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
        );
        assert_eq!(
            linux_trim(Trim::Plain, home),
            "  - trim: after the fill, `fstrim -v /home` asks the drive to discard the unused blocks of /home. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
        );
        assert!(linux_trim(Trim::MayFail, None).contains("`fstrim -v <mount>`"));
        assert!(
            linux_trim(Trim::Plain, Some(Path::new("/mnt/my disk")))
                .contains("`fstrim -v '/mnt/my disk'`")
        );
        for trim in [Trim::Refused, Trim::Online, Trim::MayFail, Trim::Plain] {
            assert_honest(&linux_trim(trim, home));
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
        let lines = trim_lines(&records, Platform::Linux);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("`fstrim -v /home`"));
        assert!(lines[1].contains("/srv is mounted with online discard"));
        // no flash record, but a flash entry below: the mount is unknown.
        assert_eq!(
            trim_lines(&[record(Medium::Unknown)], Platform::Linux),
            [linux_trim(Trim::MayFail, None)]
        );

        let windows = [
            flash(r"C:\Users\a", "", None),
            flash(r"\\?\c:\b", "", None),
            flash(r"D:\x", "", None),
        ];
        let lines = trim_lines(&windows, Platform::Windows);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(
            lines[0],
            "  - trim: windows trims ssds when files are deleted and again on a schedule; `Optimize-Volume -DriveLetter C -ReTrim` trims all free space now, after the fill. trim is not an erase: the drive's firmware decides when, or whether, it clears those blocks."
        );
        assert!(lines[1].contains("-DriveLetter D "));
        assert!(
            trim_lines(&[flash(r"\\server\share\x", "", None)], Platform::Windows)[0].contains(
                "-DriveLetter <letter> -ReTrim` trims all free space now, after the fill."
            )
        );
        let macos = trim_lines(&[record(Medium::Flash)], Platform::Macos);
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
