//! the key facts of one target: a key whose destruction would make the target unreadable to
//! anyone without a copy of it. on linux, a luks container file opened through a loop device and
//! the fscrypt folder that shares one key. on windows, a bitlocker volume on a file-backed
//! virtual disk (vhd or vhdx). macos reports none until apfs volumes and disk images are checked
//! on a mac.
//! everything here only reads: two read-only ioctls, sysfs reads, and for a container file on
//! btrfs or zfs the bounded snapshot probe the target's own copies use. nothing is written or
//! destroyed, and the texts name destroying commands without running them.
use std::path::{Path, PathBuf};

use super::not_checked::CouldNotCheck;
use super::target::{TargetFacts, TargetKind};

/// whether the kernel or the system holds the key now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyState {
    #[cfg_attr(
        not(any(target_os = "linux", windows, test)),
        allow(dead_code, reason = "macos has no key detector yet")
    )]
    Present,
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        allow(dead_code, reason = "read by the linux fscrypt detector only")
    )]
    Absent,
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        allow(dead_code, reason = "read by the linux fscrypt detector only")
    )]
    Unknown,
}

impl KeyState {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Absent => "absent",
            Self::Unknown => "unknown",
        }
    }
}

/// the fscrypt folder whose key encrypts the target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FscryptFolder {
    /// the topmost directory with the target's policy: every file below it shares the key.
    pub(crate) folder: PathBuf,
    pub(crate) key: KeyState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContainerKind {
    /// a luks mapping over a loop device; the version when the dm uuid names it.
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        allow(dead_code, reason = "found by the linux layers walk only")
    )]
    Luks { version: Option<u8> },
    /// a bitlocker volume on a disk whose bus is `FileBackedVirtual`.
    #[cfg_attr(
        not(any(windows, test)),
        allow(dead_code, reason = "found by the windows detector only")
    )]
    BitlockerVhdx { used_space_only: bool },
}

impl ContainerKind {
    /// the json `facts.key.container.kind`.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Luks { .. } => "luks",
            Self::BitlockerVhdx { .. } => "bitlocker_vhdx",
        }
    }

    /// how far the detector is trusted: the linux sysfs walk names the container, the windows one
    /// infers it from the disk's bus and cannot name the virtual disk file.
    pub(crate) fn confidence(self) -> &'static str {
        match self {
            Self::Luks { .. } => "high",
            Self::BitlockerVhdx { .. } => "medium",
        }
    }
}

/// what was found where the container file lives: copies of the container are as good as the
/// container, given the passphrase.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    /// the sync folder above the container file.
    pub(crate) sync: Option<PathBuf>,
    pub(crate) snapshots: Option<PlaceSnapshots>,
    /// the snapshot probe ran and gave no answer.
    pub(crate) could_not_check: Option<CouldNotCheck>,
}

/// the snapshots of the subvolume or dataset that holds the container file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlaceSnapshots {
    pub(crate) tool: &'static str,
    /// `subvolume` or `dataset`, as in `copies[].scope`.
    pub(crate) scope: &'static str,
    pub(crate) count: usize,
}

/// a container whose key protects the target's whole filesystem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Container {
    pub(crate) kind: ContainerKind,
    /// the container file; `None` when it cannot be named.
    pub(crate) path: Option<PathBuf>,
    /// the opened mapping, such as `/dev/mapper/vault`.
    pub(crate) mapping: Option<String>,
    /// where the target's filesystem inside the container is mounted.
    pub(crate) mount: Option<PathBuf>,
    pub(crate) key: KeyState,
    pub(crate) place: Place,
}

/// the lines `?` and `-v` print for a container: the fact, the action without its glyph, and the
/// limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContainerDetail {
    pub(crate) fact: String,
    /// `None` where no destroying command is known yet.
    pub(crate) action: Option<String>,
    pub(crate) limits: String,
}

/// every key fact of one target. a fscrypt folder can sit inside a container, so both can hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeyFacts {
    pub(crate) fscrypt: Option<FscryptFolder>,
    pub(crate) container: Option<Container>,
}

impl KeyFacts {
    pub(crate) fn is_empty(&self) -> bool {
        self.fscrypt.is_none() && self.container.is_none()
    }

    /// the `· <fact>` lines under the target, without the glyph and without `(? for how)`. a
    /// target that fscrypt encrypts gets its folder line even when the folder could not be read:
    /// then its own folder is named.
    pub(crate) fn fact_lines(&self, path: &Path, facts: &TargetFacts) -> Vec<String> {
        let mut lines = Vec::new();
        match &self.fscrypt {
            Some(folder) => lines.push(folder.line(path)),
            None if facts.volume.fscrypt() => lines.push(guessed_fscrypt_line(path, facts.kind)),
            None => {}
        }
        if let Some(container) = &self.container {
            lines.push(container.line());
        }
        lines
    }
}

/// the 0.3 line, from the target's own folder.
fn guessed_fscrypt_line(path: &Path, kind: TargetKind) -> String {
    let folder = match kind {
        TargetKind::Dir => Some(path),
        _ => path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty()),
    };
    let folder = folder.map_or_else(|| ".".to_owned(), crate::ui::shown);
    format!("fscrypt folder {folder}: removing one file does not destroy its key")
}

impl FscryptFolder {
    /// `fscrypt folder <dir> (key present): removing one file does not destroy its key; the whole
    /// folder shares it`. a target that is the folder itself keeps the key too.
    pub(crate) fn line(&self, target: &Path) -> String {
        let state = match self.key {
            KeyState::Present => " (key present)",
            KeyState::Absent => " (key absent)",
            KeyState::Unknown => "",
        };
        let folder = crate::ui::shown(&self.folder);
        // the folder has its links resolved; the target is as given. a target that already names
        // the folder is compared as it is: on windows `absolute` adds a drive to a rooted path.
        let names_folder = target == self.folder
            || std::fs::canonicalize(target)
                .or_else(|_| std::path::absolute(target))
                .is_ok_and(|target| target == self.folder);
        if names_folder {
            format!("fscrypt folder {folder}{state}: erasing it does not destroy its key")
        } else {
            format!(
                "fscrypt folder {folder}{state}: removing one file does not destroy its key; the whole folder shares it"
            )
        }
    }
}

impl Container {
    /// the one fact line under the target.
    pub(crate) fn line(&self) -> String {
        match self.kind {
            ContainerKind::Luks { .. } => {
                let container = match &self.path {
                    Some(path) => format!("the luks container {}", crate::ui::shown(path)),
                    None => "a luks container whose file could not be named".to_owned(),
                };
                format!(
                    "inside {container}: destroying its key makes it unreadable to anyone without a copy of the image or its header and the passphrase"
                )
            }
            ContainerKind::BitlockerVhdx { used_space_only } => {
                if used_space_only {
                    "bitlocker encrypted only used space on this virtual disk. older deleted data may still be readable".to_owned()
                } else {
                    "bitlocker on a virtual disk. copies may still open with a password or recovery key".to_owned()
                }
            }
        }
    }

    /// the lines `?` and `-v` print. the command is a template: the container is open, so it has
    /// to be closed first, and nothing here runs it.
    pub(crate) fn detail(&self) -> ContainerDetail {
        match self.kind {
            ContainerKind::Luks { version } => ContainerDetail {
                fact: self.luks_fact(version),
                action: Some(
                    "to make it unreadable: unmount it, close it, then destroy its key slots with cryptsetup erase <container>; check the name first"
                        .to_owned(),
                ),
                limits: self.luks_limits(),
            },
            ContainerKind::BitlockerVhdx { used_space_only } => ContainerDetail {
                fact: if used_space_only {
                    "bitlocker encrypted only used space on this virtual disk (vhd or vhdx). free space may hold older unencrypted data"
                } else {
                    "bitlocker volume on a file-backed virtual disk (vhd or vhdx)"
                }.to_owned(),
                action: None,
                limits: "limits: a copy of the virtual disk may still open with its password or recovery key. on flash or copy-on-write storage an old copy may remain. a hibernation image or page file written while it was unlocked may hold its key".to_owned(),
            },
        }
    }

    /// `luks2 container <file>, open as <mapping>, mounted at <dir>`.
    fn luks_fact(&self, version: Option<u8>) -> String {
        let mut fact = match version {
            Some(version) => format!("luks{version} container"),
            None => "luks container".to_owned(),
        };
        match &self.path {
            Some(path) => {
                fact.push(' ');
                fact.push_str(&crate::ui::shown(path));
            }
            None => fact.push_str(" (its file could not be named)"),
        }
        if let Some(mapping) = &self.mapping {
            fact.push_str(", open as ");
            fact.push_str(&crate::ui::shown_str(mapping));
        }
        if let Some(mount) = &self.mount {
            fact.push_str(", mounted at ");
            fact.push_str(&crate::ui::shown(mount));
        }
        fact
    }

    /// what destroying the key does not reach: copies of the file, what was found where it lives,
    /// header backups, old blocks and memory written to disk. hibernation and swap are not checked,
    /// so they are always named.
    fn luks_limits(&self) -> String {
        let name = self.path.as_deref().and_then(Path::file_name).map_or_else(
            || "the image".to_owned(),
            |name| crate::ui::shown(Path::new(name)),
        );
        let mut first = vec![format!("any copy of {name} opens with the passphrase")];
        first.extend(self.place.lines());
        format!(
            "limits: {}. a header backup opens it too. on flash or copy-on-write storage an old header copy may remain. a hibernation image or unencrypted swap written while it was open may hold its key",
            first.join("; ")
        )
    }
}

impl Place {
    fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(snapshots) = &self.snapshots {
            lines.push(format!(
                "its folder has {}",
                crate::ui::count(
                    snapshots.count as u64,
                    &format!("{} snapshot", snapshots.tool),
                    &format!("{} snapshots", snapshots.tool),
                )
            ));
        }
        if let Some(item) = self.could_not_check {
            lines.push(format!("its folder's {}", item.text()));
        }
        if let Some(root) = &self.sync {
            lines.push(format!(
                "it is in the sync folder {}, which may keep copies elsewhere",
                crate::ui::shown(root)
            ));
        }
        lines
    }
}

/// the key facts of a validated target whose facts were read. only files and directories are
/// looked at, and only what their facts point to: the fscrypt ioctls for a target that fscrypt
/// encrypts, the luks container that the layers walk found. reading where a container file lives
/// adds a stat, the 0.3 sync search and the bounded snapshot probe of its subvolume or dataset.
pub(crate) fn detect(path: &Path, facts: &TargetFacts) -> KeyFacts {
    if !matches!(facts.kind, TargetKind::File | TargetKind::Dir) {
        return KeyFacts::default();
    }
    platform::detect(path, facts)
}

#[cfg(target_os = "linux")]
mod platform {
    use std::path::Path;

    use super::{Container, ContainerKind, FscryptFolder, KeyFacts, KeyState, Place};
    use crate::assessment::target::{TargetFacts, TargetKind};
    use crate::storage::fscrypt::{self, KeyRef, KeyStatus};

    pub(super) fn detect(path: &Path, facts: &TargetFacts) -> KeyFacts {
        KeyFacts {
            fscrypt: facts
                .volume
                .fscrypt()
                .then(|| fscrypt_folder(path, facts.kind, &fscrypt::Kernel))
                .flatten(),
            container: container(facts),
        }
    }

    /// a file shares its directory's policy, so the walk starts there and never opens the file.
    /// the start has its links resolved, so a target reached through a linked directory finds
    /// its folder and the walk up passes no link; a start that cannot be resolved is walked as
    /// given.
    pub(super) fn fscrypt_folder(
        path: &Path,
        kind: TargetKind,
        reader: &impl fscrypt::Reader,
    ) -> Option<FscryptFolder> {
        let absolute = std::path::absolute(path).ok()?;
        let dir = match kind {
            TargetKind::Dir => absolute.as_path(),
            _ => absolute.parent()?,
        };
        let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let found = fscrypt::folder(&dir, reader)?;
        Some(FscryptFolder {
            folder: found.path,
            key: key_state(found.key, found.status),
        })
    }

    /// a v1 key may sit in a process keyring the filesystem does not see, so only its presence
    /// is an answer.
    pub(super) fn key_state(key: KeyRef, status: Option<KeyStatus>) -> KeyState {
        match (status, key) {
            (Some(KeyStatus::Present | KeyStatus::IncompletelyRemoved), _) => KeyState::Present,
            (Some(KeyStatus::Absent), KeyRef::V2(_)) => KeyState::Absent,
            (Some(KeyStatus::Absent), KeyRef::V1(_)) | (None, _) => KeyState::Unknown,
        }
    }

    /// the filesystem is mounted, so the mapping is open and the kernel holds its key. the backing
    /// file is named only while it is a regular file here: a loop device can sit on a block
    /// device, or on a name from another mount namespace that names nothing or another file.
    fn container(facts: &TargetFacts) -> Option<Container> {
        let layers = facts.volume.layers.as_ref()?;
        if !layers.luks_container {
            return None;
        }
        let found = layers.container.clone().unwrap_or_default();
        let file = found.file.and_then(|file| {
            let meta = std::fs::symlink_metadata(&file).ok()?;
            meta.is_file().then_some((file, meta))
        });
        let place = file
            .as_ref()
            .map(|(file, meta)| place_of(file, meta))
            .unwrap_or_default();
        Some(Container {
            kind: ContainerKind::Luks {
                version: found.version,
            },
            path: file.map(|(file, _)| file),
            mapping: found.mapping.map(|name| format!("/dev/mapper/{name}")),
            mount: facts.volume.mount.clone(),
            key: KeyState::Present,
            place,
        })
    }

    /// the sync folder and the snapshots where the container file lives, through the same search
    /// and probe the target's own copies use. the probe runs only with the volume details on,
    /// like the target's, and is bounded by its tool's limits. the container file is usually on
    /// another volume than the targets, which the probes started before the walk did not claim,
    /// so this probe runs when the report is made.
    fn place_of(file: &Path, meta: &std::fs::Metadata) -> Place {
        use crate::snapshots::tools::{Count, Tool};

        let mut place = Place {
            sync: crate::copies::find(file, meta)
                .into_iter()
                .find(|found| found.kind == crate::copies::Kind::SyncFolder)
                .map(|found| found.path),
            ..Place::default()
        };
        if !crate::storage::facts::volume_details() {
            return place;
        }
        let Some(tool) = crate::storage::filesystem_name(file)
            .as_deref()
            .and_then(Tool::of)
        else {
            return place;
        };
        match crate::storage::facts::tool_snapshots(file, tool) {
            Ok(count) if count.count() == 0 => {}
            Ok(count) => {
                place.snapshots = Some(super::PlaceSnapshots {
                    tool: count.tool(),
                    scope: match count {
                        Count::Btrfs(_) => "subvolume",
                        Count::Zfs { .. } => "dataset",
                    },
                    count: count.count(),
                });
            }
            Err(_) => {
                place.could_not_check = Some(match tool {
                    Tool::Btrfs => super::CouldNotCheck::BtrfsSnapshots,
                    Tool::Zfs => super::CouldNotCheck::ZfsSnapshots,
                });
            }
        }
        place
    }
}

/// a volume that bitlocker protects, on a disk whose every extent is on a file-backed virtual
/// bus. the virtual disk file itself is not named yet.
#[cfg(windows)]
mod platform {
    use std::path::Path;

    use super::{Container, ContainerKind, KeyFacts, KeyState, Place};
    use crate::assessment::target::TargetFacts;
    use crate::storage::{Protection, VolumeEncryption};

    pub(super) fn detect(path: &Path, facts: &TargetFacts) -> KeyFacts {
        KeyFacts {
            fscrypt: None,
            container: bitlocker_vhdx(path, facts),
        }
    }

    fn bitlocker_vhdx(path: &Path, facts: &TargetFacts) -> Option<Container> {
        let (VolumeEncryption::BitLocker, protection) = facts.volume.protection? else {
            return None;
        };
        let used_space_only = match protection {
            Protection::Enabled => false,
            Protection::UsedSpaceOnly => true,
            _ => return None,
        };
        crate::storage::facts::file_backed_virtual_at(path).then(|| Container {
            kind: ContainerKind::BitlockerVhdx { used_space_only },
            path: None,
            mapping: None,
            mount: None,
            // the target can be read, so the volume is unlocked.
            key: KeyState::Present,
            place: Place::default(),
        })
    }
}

/// no detector yet: apfs volumes and disk images need a check on a mac first.
#[cfg(not(any(target_os = "linux", windows)))]
mod platform {
    use std::path::Path;

    use super::KeyFacts;
    use crate::assessment::target::TargetFacts;

    pub(super) fn detect(_path: &Path, _facts: &TargetFacts) -> KeyFacts {
        KeyFacts::default()
    }
}

#[cfg(test)]
mod tests;
