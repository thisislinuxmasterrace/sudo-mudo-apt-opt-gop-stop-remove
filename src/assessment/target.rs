//! the storage facts of one command-line target, read once per target. the walk never crosses a
//! filesystem boundary, so the filesystem, the medium, volume encryption and the layers below hold
//! for every entry of a tree. per-file flags are counted by the walk (`preview::Summary`).
use std::fs::Metadata;
use std::path::{Path, PathBuf};

use crate::storage::{self, Compression, Encryption, Layers, Medium, Protection, VolumeEncryption};
use crate::wipe::facts::JournalMode;

/// the system the facts were read on. the same facts mean different things per system: no
/// `in_place` without linux sysfs, and the not-checked places differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Os {
    Linux,
    Macos,
    Windows,
}

impl Os {
    pub(crate) const CURRENT: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::Macos
    } else {
        Self::Linux
    };
}

/// what the target itself is. a junction or another name-surrogate reparse point is a link, as
/// the erase treats it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TargetKind {
    Link,
    File,
    Dir,
    /// a special file, or a target whose metadata could not be read.
    Other,
}

/// how file data passes through the filesystem's journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Journal {
    /// the filesystem has no data journal mode, or its mount shows none.
    None,
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        allow(dead_code, reason = "read from linux mounts only")
    )]
    Mode(JournalMode),
    /// ext3 or ext4 whose data mode could not be read.
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        allow(dead_code, reason = "read from linux mounts only")
    )]
    Unknown,
}

/// the volume facts of one target. unknown stays unknown: nothing here is a guess.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetVolume {
    pub(crate) os: Os,
    /// `None` when the type could not be read.
    pub(crate) filesystem: Option<String>,
    /// the mount point on unix.
    pub(crate) mount: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    pub(crate) mount_id: Option<u64>,
    /// the directory holding the encrypted files below an ecryptfs mount, when identified.
    pub(crate) lower: Option<PathBuf>,
    /// the drive letter on windows.
    pub(crate) drive: Option<char>,
    /// windows reports the drive as remote.
    pub(crate) remote: bool,
    pub(crate) medium: Medium,
    pub(crate) compression: Compression,
    pub(crate) encryption: Encryption,
    /// filevault or bitlocker as reported for the volume; read only when volume details are on.
    pub(crate) protection: Option<(VolumeEncryption, Protection)>,
    pub(crate) journal: Journal,
    /// the block layers under the filesystem on linux; `None` elsewhere or when sysfs could not be
    /// read.
    pub(crate) layers: Option<Layers>,
}

impl TargetVolume {
    /// nothing could be read: the target could not be opened, or it is not looked at.
    pub(crate) fn unread(os: Os) -> Self {
        Self {
            os,
            filesystem: None,
            mount: None,
            #[cfg(target_os = "linux")]
            mount_id: None,
            lower: None,
            drive: None,
            remote: false,
            medium: Medium::Unknown,
            compression: Compression::Unknown,
            encryption: Encryption::NotChecked,
            protection: None,
            journal: Journal::None,
            layers: None,
        }
    }

    pub(crate) fn kind(&self) -> Option<storage::Kind> {
        self.filesystem.as_deref().map(storage::classify)
    }

    pub(crate) fn snapshot_path<'a>(&'a self, path: &'a Path) -> &'a Path {
        self.lower.as_deref().unwrap_or(path)
    }

    /// the encryption that is on for the volume, as the verdict names it in `(<x> encrypts them)`.
    /// fscrypt is a fact of its own, and off or unknown is never named.
    pub(crate) fn encrypts(&self) -> Option<&'static str> {
        match self.protection {
            Some((VolumeEncryption::FileVault, Protection::Enabled)) => return Some("filevault"),
            Some((VolumeEncryption::BitLocker, Protection::Enabled)) => return Some("bitlocker"),
            _ => {}
        }
        match self.encryption {
            Encryption::DmCrypt | Encryption::FscryptDmCrypt => {
                Some(if self.layers.as_ref().is_some_and(|layers| layers.luks) {
                    "luks"
                } else {
                    "dm-crypt"
                })
            }
            Encryption::Ecryptfs => Some("ecryptfs"),
            Encryption::NotChecked | Encryption::NoneDetected | Encryption::Fscrypt => None,
        }
    }

    pub(crate) fn fscrypt(&self) -> bool {
        matches!(
            self.encryption,
            Encryption::Fscrypt | Encryption::FscryptDmCrypt
        )
    }

    /// the `facts.encryption` code: the 0.3 values, and `luks_container` for a luks mapping over
    /// a loop device. fscrypt keeps its own code, since its key is the one a file erase meets first.
    pub(crate) fn encryption_code(&self) -> &'static str {
        let container = self
            .layers
            .as_ref()
            .is_some_and(|layers| layers.luks_container);
        match self.encryption {
            Encryption::DmCrypt if container => "luks_container",
            encryption => encryption.as_str(),
        }
    }

    /// the `facts.journal` code, `None` where the filesystem has no data journal mode.
    pub(crate) fn journal_code(&self) -> Option<&'static str> {
        match self.journal {
            Journal::None => None,
            Journal::Mode(JournalMode::FullData) => Some("journal"),
            Journal::Mode(JournalMode::Ordered) => Some("ordered"),
            Journal::Mode(JournalMode::Writeback) => Some("writeback"),
            Journal::Unknown => Some("unknown"),
        }
    }

    /// the `facts.protection` code: what macos or windows reported for filevault or bitlocker,
    /// `unknown` when nothing was read there, and `None` on linux, which has no such report.
    /// off means key protection is reported off, not that the data is plaintext.
    pub(crate) fn protection_code(&self) -> Option<&'static str> {
        if self.os == Os::Linux {
            return None;
        }
        Some(match self.protection {
            Some((VolumeEncryption::FileVault, Protection::Enabled)) => "filevault_on",
            Some((VolumeEncryption::FileVault, Protection::Disabled)) => "filevault_off",
            Some((VolumeEncryption::BitLocker, Protection::Enabled)) => "bitlocker_on",
            Some((VolumeEncryption::BitLocker, Protection::Disabled)) => "bitlocker_off",
            Some((VolumeEncryption::BitLocker, Protection::Suspended)) => "bitlocker_suspended",
            Some((VolumeEncryption::BitLocker, Protection::Converting)) => "bitlocker_converting",
            Some((VolumeEncryption::BitLocker, Protection::UsedSpaceOnly)) => {
                "bitlocker_used_space_only"
            }
            // filevault is only ever reported on or off.
            Some((VolumeEncryption::FileVault, _)) | None => "unknown",
        })
    }

    /// an lvm logical volume sits under the filesystem.
    pub(crate) fn lvm(&self) -> bool {
        self.layers.as_ref().is_some_and(|layers| layers.lvm)
    }

    /// the volume as a reader names it: the drive on windows, the mount point on unix.
    pub(crate) fn label(&self) -> String {
        match (self.drive, &self.mount) {
            (Some(letter), _) => format!("drive {letter}:"),
            (None, Some(mount)) => crate::ui::shown(mount),
            (None, None) => "the volume".to_owned(),
        }
    }
}

/// the facts of one target: what it is and the volume it lives on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetFacts {
    pub(crate) kind: TargetKind,
    /// where a link points, as the link stores it.
    pub(crate) link: Option<PathBuf>,
    pub(crate) volume: TargetVolume,
}

/// what the linux discard facts allow for the target's mount, `None` where they are not read. a
/// memory, network or fuse filesystem has no block device to discard on.
#[cfg(target_os = "linux")]
pub(crate) fn trim(path: &Path, facts: &TargetFacts) -> Option<crate::explain::Trim> {
    if !matches!(facts.kind, TargetKind::File | TargetKind::Dir)
        || !matches!(
            facts.volume.kind(),
            Some(storage::Kind::Local | storage::Kind::CopyOnWrite)
        )
    {
        return None;
    }
    let volume = storage::facts::volume_at(path);
    let storage::facts::VolumeId::LinuxMount { id, point } = volume.volume?;
    if facts.volume.mount.as_ref()? != &point || facts.volume.mount_id? != id {
        return None;
    }
    Some(crate::explain::trim_of(&volume.discard))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn trim(_path: &Path, _facts: &TargetFacts) -> Option<crate::explain::Trim> {
    None
}

/// reads the facts of one normalized, validated target. a link is erased as a link, so the volume
/// of what it points to is never read.
pub(crate) fn observe(path: &Path) -> TargetFacts {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return TargetFacts {
            kind: TargetKind::Other,
            link: None,
            volume: TargetVolume::unread(Os::CURRENT),
        };
    };
    if meta.file_type().is_symlink() {
        return TargetFacts {
            kind: TargetKind::Link,
            link: std::fs::read_link(path).ok(),
            volume: TargetVolume::unread(Os::CURRENT),
        };
    }
    let kind = if meta.is_dir() {
        TargetKind::Dir
    } else if meta.is_file() {
        TargetKind::File
    } else {
        TargetKind::Other
    };
    let volume = if crate::entry::is_unsupported_reparse(&meta) || kind == TargetKind::Other {
        // the erase refuses these; their storage is not looked at.
        TargetVolume::unread(Os::CURRENT)
    } else {
        volume_of(path, &meta)
    };
    TargetFacts {
        kind,
        link: None,
        volume,
    }
}

/// the facts are read through a descriptor whose identity matches `meta`, so a swapped path cannot
/// lend another object's filesystem.
#[cfg(target_os = "linux")]
fn volume_of(path: &Path, meta: &Metadata) -> TargetVolume {
    let (volume, lower) = read_volume(path, meta);
    match lower {
        Some(lower) if volume.filesystem.as_deref() == Some("ecryptfs") => {
            below_ecryptfs(volume, &lower)
        }
        _ => volume,
    }
}

/// read exactly one layer. an ecryptfs source can resolve to its own mount or to another
/// ecryptfs, so looking through mounts recursively could revisit the same one forever.
#[cfg(target_os = "linux")]
fn read_volume(path: &Path, meta: &Metadata) -> (TargetVolume, Option<PathBuf>) {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;

    use nix::fcntl::{OFlag, open};
    use nix::sys::stat::Mode;

    let Ok(fd) = open(
        path,
        OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    ) else {
        return (TargetVolume::unread(Os::Linux), None);
    };
    let file = std::fs::File::from(fd);
    let Ok(opened) = file.metadata() else {
        return (TargetVolume::unread(Os::Linux), None);
    };
    if opened.dev() != meta.dev() || opened.ino() != meta.ino() || opened.file_type().is_symlink() {
        return (TargetVolume::unread(Os::Linux), None);
    }
    let descriptor = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    let report = storage::mountinfo::for_report(&file);
    let mount_id = report.as_ref().map(|report| report.id);
    let mount = report.map(|report| report.mount);
    let filesystem = crate::wipe::facts::linux_filesystem_name(
        storage::assessment_filesystem(&descriptor),
        mount.as_ref().map(|entry| entry.fs_type.as_str()),
        mount.as_ref().map(|entry| entry.options.as_str()),
    );
    let name = filesystem.as_deref();
    let mut encryption = storage::assessment_encryption(&descriptor, name);
    if matches!(name, Some("ext4" | "f2fs" | "ubifs")) {
        encryption = encryption.with_fscrypt(storage::encrypted_file(&file));
    }
    let block = storage::block_dir(&descriptor);
    let lower = mount
        .as_ref()
        .filter(|entry| entry.fs_type == "ecryptfs" && entry.source.is_absolute())
        .map(|entry| entry.source.clone());
    let volume = TargetVolume {
        os: Os::Linux,
        compression: storage::assessment_compression(&descriptor, name),
        encryption,
        medium: storage::assessment_medium(&descriptor),
        journal: journal_of(name, mount.as_ref(), block.as_deref()),
        layers: block.as_deref().and_then(storage::layers_below),
        mount: mount.map(|entry| entry.point),
        mount_id,
        filesystem,
        ..TargetVolume::unread(Os::Linux)
    };
    (volume, lower)
}

/// ecryptfs keeps each file encrypted in a file of the filesystem below it, the source of its
/// mount, so that filesystem and its device decide where an overwrite lands. the target keeps its
/// own mount point and the ecryptfs encryption. a lower directory that cannot be read, or another
/// ecryptfs, leaves the ecryptfs facts, which cannot tell.
#[cfg(target_os = "linux")]
fn below_ecryptfs(upper: TargetVolume, lower: &Path) -> TargetVolume {
    if upper.mount.as_deref() == Some(lower) {
        return upper;
    }
    let Ok(meta) = std::fs::symlink_metadata(lower) else {
        return upper;
    };
    if !meta.is_dir() {
        return upper;
    }
    let (below, _) = read_volume(lower, &meta);
    if matches!(below.filesystem.as_deref(), None | Some("ecryptfs")) {
        return upper;
    }
    TargetVolume {
        encryption: Encryption::Ecryptfs,
        mount: upper.mount,
        mount_id: upper.mount_id,
        lower: Some(lower.to_path_buf()),
        ..below
    }
}

/// ext4 prints `data=` among the mount options only when it differs from the superblock default,
/// which `tune2fs -o journal_data` can change; `/proc/fs/ext4/<device>/options` lists every
/// option. other filesystems are read from the mount line.
#[cfg(target_os = "linux")]
fn journal_of(
    filesystem: Option<&str>,
    mount: Option<&storage::mountinfo::Entry>,
    block: Option<&Path>,
) -> Journal {
    use crate::wipe::facts::journal_mode;

    let from_mount = mount.and_then(|entry| journal_mode(&entry.options));
    if !matches!(filesystem, Some("ext3" | "ext4")) {
        return from_mount.map_or(Journal::None, Journal::Mode);
    }
    let all = block
        .and_then(|dir| std::fs::canonicalize(dir).ok())
        .and_then(|dir| dir.file_name().map(|name| name.to_owned()))
        .and_then(|name| {
            std::fs::read_to_string(Path::new("/proc/fs/ext4").join(name).join("options")).ok()
        })
        .and_then(|options| journal_mode(&options.replace('\n', ",")));
    all.or(from_mount).map_or(Journal::Unknown, Journal::Mode)
}

/// the type comes from statfs by path, which opens nothing and so never downloads a dataless
/// file. the medium is the cached diskutil answer; filevault is read only with volume details.
#[cfg(target_os = "macos")]
fn volume_of(path: &Path, _meta: &Metadata) -> TargetVolume {
    let details = storage::facts::volume_details().then(|| storage::facts::volume_at(path));
    TargetVolume {
        filesystem: storage::filesystem_name(path),
        medium: storage::facts::medium_at(path).medium(),
        protection: details.as_ref().and_then(|facts| facts.volume_protection()),
        mount: details
            .as_ref()
            .and_then(|facts| facts.mount().map(Path::to_path_buf)),
        ..TargetVolume::unread(Os::Macos)
    }
}

/// the medium is the cached disk answer; bitlocker is read only with volume details.
#[cfg(windows)]
fn volume_of(path: &Path, _meta: &Metadata) -> TargetVolume {
    let protection = storage::facts::volume_details()
        .then(|| storage::facts::volume_at(path).volume_protection())
        .flatten();
    TargetVolume {
        filesystem: storage::filesystem_name(path),
        remote: storage::remote_drive(path),
        medium: storage::facts::medium_at(path).medium(),
        drive: drive_of(path),
        protection,
        ..TargetVolume::unread(Os::Windows)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn volume_of(_path: &Path, _meta: &Metadata) -> TargetVolume {
    TargetVolume::unread(Os::CURRENT)
}

#[cfg(windows)]
fn drive_of(path: &Path) -> Option<char> {
    use std::path::{Component, Prefix};

    let absolute = std::path::absolute(path).ok()?;
    match absolute.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some(char::from(letter).to_ascii_uppercase())
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests;
