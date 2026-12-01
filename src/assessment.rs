//! conservative assessment of a single filesystem object.

use std::fs::Metadata;
use std::path::Path;

use crate::copies::{self, Found};
pub(crate) use crate::storage::VolumeView;
use crate::storage::{Compression, Encryption, Medium, Protection, SnapshotKind, VolumeEncryption};
use crate::{json, storage};

pub(crate) mod key;
pub(crate) mod known_copies;
pub(crate) mod not_checked;
pub(crate) mod report;
pub(crate) mod target;
pub(crate) mod verdict;
#[cfg(windows)]
mod windows;

/// storage observations collected separately from erase diagnostics.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct StorageObservation {
    pub(crate) volume: storage::facts::VolumeFacts,
    #[cfg(any(target_os = "macos", windows))]
    pub(crate) placeholder: storage::facts::Evidence<storage::facts::Placeholder>,
}

#[cfg(target_os = "linux")]
pub(crate) fn observe_storage(path: &Path) -> StorageObservation {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return StorageObservation::default();
    };
    if metadata.is_symlink() || !(metadata.is_file() || metadata.is_dir()) {
        return StorageObservation::default();
    }
    StorageObservation {
        volume: storage::facts::volume_at(path),
    }
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) fn observe_storage(path: &Path) -> StorageObservation {
    let Some(entry) = storage::facts::placeholder_entry_at(path).filter(|entry| !entry.skip) else {
        return StorageObservation::default();
    };
    let volume =
        if entry.reparse || matches!(entry.evidence, storage::facts::Evidence::Reported { .. }) {
            storage::facts::VolumeFacts::default()
        } else {
            storage::facts::volume_at(path)
        };
    StorageObservation {
        volume,
        placeholder: entry.evidence,
    }
}

/// how far an erase can be trusted for one entry, in the 0.3 json and log records. it is never
/// better than weak. the per-target levels in `verdict` keep the same rule: none is positive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// removing a link changes the name only.
    Cosmetic,
    Weak,
}

impl Verdict {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Cosmetic => "cosmetic",
            Self::Weak => "weak",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Assessment {
    verdict: Verdict,
    reasons: Vec<&'static str>,
    filesystem: Option<String>,
    medium: Medium,
    compression: Compression,
    encryption: Encryption,
    /// the volume's snapshot count and protection, filled on macos and windows.
    volume: VolumeView,
    /// `None` when the object was not looked at for other copies.
    copies: Option<Vec<Found>>,
    /// cloud or offline placeholder flags from metadata; empty when none is reported.
    placeholder: storage::PlaceholderFlags,
    /// a flag is reported on a regular file the erase handles, as counted for the preview warning:
    /// not a directory, a link or a refused reparse point.
    placeholder_file: bool,
}

impl Assessment {
    pub(crate) fn for_path(path: &Path, meta: &Metadata) -> Self {
        let facts = if meta.file_type().is_symlink()
            || crate::entry::is_unsupported_reparse(meta)
            || (!meta.is_file() && !meta.is_dir())
        {
            NO_FACTS
        } else {
            storage_facts(path, meta)
        };
        Self::with_facts(path, meta, facts)
    }

    pub(crate) fn capture(path: &Path) -> std::io::Result<(Metadata, Self)> {
        let meta = std::fs::symlink_metadata(path)?;
        #[cfg(windows)]
        if let Some((opened, facts)) = windows::capture(path, &meta) {
            let assessment = Self::with_facts(path, &opened, facts);
            return Ok((opened, assessment));
        }
        let assessment = Self::for_path(path, &meta);
        Ok((meta, assessment))
    }

    /// the metadata `capture` returns, without its facts: windows reads it through the same handle,
    /// so a walk counts the same entries with or without assessments, and never waits for a volume
    /// probe it does not show.
    pub(crate) fn counted_metadata(path: &Path) -> std::io::Result<Metadata> {
        let meta = std::fs::symlink_metadata(path)?;
        #[cfg(windows)]
        if let Some(opened) = windows::opened_metadata(path, &meta) {
            return Ok(opened);
        }
        Ok(meta)
    }

    fn with_facts(path: &Path, meta: &Metadata, facts: StorageFacts) -> Self {
        if meta.file_type().is_symlink() {
            return Self {
                verdict: Verdict::Cosmetic,
                reasons: vec!["removing the link does not overwrite its target"],
                filesystem: None,
                medium: Medium::Unknown,
                compression: Compression::Unknown,
                encryption: Encryption::NotChecked,
                volume: VolumeView::UNKNOWN,
                copies: None,
                placeholder: storage::PlaceholderFlags::default(),
                placeholder_file: false,
            };
        }
        // special objects are refused by the erase; do not open them for advisory facts.
        if crate::entry::is_unsupported_reparse(meta) || (!meta.is_file() && !meta.is_dir()) {
            return Self::from_parts(NO_FACTS, false, false, None)
                .with_placeholder(storage::placeholder_of(meta));
        }
        let copies = Some(copies::find(path, meta));
        let assessment = Self::from_parts(facts, meta.is_dir(), meta.is_file(), copies);
        let flags = storage::placeholder_of(meta);
        if meta.is_file() {
            assessment.with_placeholder_file(flags)
        } else {
            assessment.with_placeholder(flags)
        }
    }

    /// records placeholder flags read from metadata, with one reason when any is set.
    pub(crate) fn with_placeholder(mut self, flags: storage::PlaceholderFlags) -> Self {
        if !flags.is_empty() {
            self.reasons.push("placeholder flag reported: the data may be kept only by a cloud or storage service, outside this erase");
        }
        self.placeholder = flags;
        self
    }

    /// records placeholder flags of a regular file the erase handles.
    pub(crate) fn with_placeholder_file(self, flags: storage::PlaceholderFlags) -> Self {
        let mut assessment = self.with_placeholder(flags);
        assessment.placeholder_file = !flags.is_empty();
        assessment
    }

    #[cfg(test)]
    pub(crate) fn placeholder(&self) -> storage::PlaceholderFlags {
        self.placeholder
    }

    /// whether a regular file the erase handles reports a flag: what the preview warning counts.
    pub(crate) fn placeholder_file(&self) -> bool {
        self.placeholder_file
    }

    pub(crate) fn encryption(&self) -> Encryption {
        self.encryption
    }

    pub(crate) fn compression(&self) -> Compression {
        self.compression
    }

    pub(crate) fn filesystem(&self) -> Option<&str> {
        self.filesystem.as_deref()
    }

    pub(crate) fn medium(&self) -> Medium {
        self.medium
    }

    pub(crate) fn verdict(&self) -> Verdict {
        self.verdict
    }

    /// the other copies that were found, empty when none were found or none were looked for.
    pub(crate) fn copies(&self) -> impl Iterator<Item = &Found> {
        self.copies.iter().flatten()
    }

    #[cfg(test)]
    pub(crate) fn from_facts(
        filesystem: Option<String>,
        medium: Medium,
        compression: Compression,
        encryption: Encryption,
        is_dir: bool,
        is_file: bool,
        copies: Option<Vec<Found>>,
    ) -> Self {
        Self::from_parts(
            (
                filesystem,
                medium,
                compression,
                encryption,
                VolumeView::UNKNOWN,
            ),
            is_dir,
            is_file,
            copies,
        )
    }

    pub(crate) fn from_parts(
        facts: StorageFacts,
        is_dir: bool,
        is_file: bool,
        copies: Option<Vec<Found>>,
    ) -> Self {
        let (filesystem, medium, compression, encryption, volume) = facts;
        let mut reasons = Vec::new();
        if is_dir {
            reasons.push("directory assessment covers metadata only; descendants are assessed separately and coverage may be incomplete");
        } else if !is_file {
            reasons.push("object contents are not assessed");
        }
        match filesystem.as_deref() {
            Some(name) => reasons.extend(storage::assessment_fs_reason(name)),
            None => reasons.push("filesystem is unknown"),
        }
        match medium {
            Medium::Flash => reasons.push("flash may retain remapped blocks"),
            // a memory or overlay filesystem has its own reason; a block medium is irrelevant there.
            Medium::Unknown
                if !filesystem.as_deref().is_some_and(|name| {
                    matches!(storage::classify(name), storage::Kind::Memory) || name == "overlay"
                }) =>
            {
                reasons.push("storage medium is unknown");
            }
            Medium::Unknown => {}
            Medium::Rotational => {}
        }
        reasons.push(compression.reason());
        reasons.push(match (encryption, volume.protection) {
            (Encryption::NotChecked, Some(protection)) => protection_reason(protection),
            _ => encryption.reason(),
        });
        if volume.snapshots.is_some_and(|count| count > 0) {
            reasons.push(match volume.snapshot_kind {
                SnapshotKind::Local => {
                    "the volume has local snapshots; whether they keep old versions of this object is unknown"
                }
                SnapshotKind::Shadow => {
                    "the volume has shadow copies; whether they keep old versions of this object is unknown"
                }
            });
        }
        match &copies {
            Some(found) if !found.is_empty() => {
                let mut kinds: Vec<_> = found.iter().map(|copy| copy.kind).collect();
                kinds.dedup();
                reasons.extend(kinds.into_iter().map(copies::Kind::reason));
            }
            Some(_) => reasons.push(
                "no other copy was found in the few places checked (git work tree, editor backups, trash, sync folders); others may exist",
            ),
            None => reasons.push("other copies are not checked"),
        }
        Self {
            verdict: Verdict::Weak,
            reasons,
            filesystem,
            medium,
            compression,
            encryption,
            volume,
            copies,
            placeholder: storage::PlaceholderFlags::default(),
            placeholder_file: false,
        }
    }

    pub(crate) fn unknown() -> Self {
        Self {
            verdict: Verdict::Weak,
            reasons: vec!["object could not be assessed; coverage is incomplete"],
            filesystem: None,
            medium: Medium::Unknown,
            compression: Compression::Unknown,
            encryption: Encryption::NotChecked,
            volume: VolumeView::UNKNOWN,
            copies: None,
            placeholder: storage::PlaceholderFlags::default(),
            placeholder_file: false,
        }
    }

    pub(crate) fn unattempted(&self) -> Self {
        let mut assessment = self.clone();
        assessment
            .reasons
            .push("object contents are not scheduled for overwrite");
        assessment
    }

    #[cfg(test)]
    pub(crate) fn line(&self) -> String {
        format!("{}: {}", self.verdict.as_str(), self.reasons.join("; "))
    }

    pub(crate) fn write_fields(&self, out: &mut String) {
        out.push_str(",\"verdict\":");
        json::push_str(out, self.verdict.as_str());
        out.push_str(",\"reasons\":[");
        for (i, reason) in self.reasons.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            json::push_str(out, reason);
        }
        out.push_str("],\"facts\":{\"filesystem\":");
        if let Some(name) = &self.filesystem {
            json::push_str(out, name);
        } else {
            out.push_str("null");
        }
        out.push_str(",\"medium\":");
        json::push_str(out, self.medium.as_str());
        out.push_str(",\"compression\":");
        json::push_str(out, self.compression.as_str());
        out.push_str(",\"snapshots\":\"unknown\",\"encryption\":");
        json::push_str(out, self.encryption.as_str());
        out.push_str(",\"other_copies\":");
        let state = match &self.copies {
            None => "not_checked",
            Some(found) if found.is_empty() => "none_found",
            Some(_) => "found",
        };
        json::push_str(out, state);
        out.push_str(",\"copies\":[");
        for (i, copy) in self.copies.iter().flatten().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"kind\":");
            json::push_str(out, copy.kind.as_str());
            out.push(',');
            json::push_path_fields(out, &copy.path);
            out.push('}');
        }
        out.push(']');
        // present only when a flag is reported: absence does not prove the data is local.
        if !self.placeholder.is_empty() {
            out.push_str(",\"placeholder\":[");
            for (i, name) in self.placeholder.names().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json::push_str(out, name);
            }
            out.push(']');
        }
        #[cfg(any(target_os = "macos", windows))]
        push_volume(out, &self.volume);
        out.push('}');
    }
}

/// a reported protection state, in place of "encryption is not checked". off never reads as
/// plaintext: apple silicon and t2 macs encrypt internally, and a suspended bitlocker volume
/// reports off while it stays encrypted.
fn protection_reason(protection: (VolumeEncryption, Protection)) -> &'static str {
    match protection {
        (VolumeEncryption::FileVault, Protection::Enabled) => {
            "the volume is encrypted with filevault: what makes it unreadable is destroying every copy of the key, and an overwrite only reaches the encrypted blocks"
        }
        (VolumeEncryption::BitLocker, Protection::Enabled) => {
            "the volume is encrypted with bitlocker: what makes it unreadable is destroying every copy of the key, and an overwrite only reaches the encrypted blocks"
        }
        (VolumeEncryption::FileVault, Protection::Disabled) => {
            "filevault is reported off for the volume; other encryption is not checked"
        }
        (VolumeEncryption::BitLocker, Protection::Disabled) => {
            "bitlocker protection is reported off for the volume; other encryption is not checked"
        }
    }
}

/// `,"volume":{...}`, the last key of `facts` on macos and windows. the count is for the volume and
/// is not linked to the object.
#[cfg(any(target_os = "macos", windows, test))]
fn push_volume(out: &mut String, volume: &VolumeView) {
    out.push_str(",\"volume\":{\"snapshots\":");
    match volume.snapshots {
        Some(count) => out.push_str(&count.to_string()),
        None => out.push_str("null"),
    }
    out.push_str(",\"protection\":");
    json::push_str(out, volume.protection_str());
    out.push('}');
}

/// the filesystem name, the medium, the compression and encryption facts and the volume facts for
/// an object.
pub(crate) type StorageFacts = (Option<String>, Medium, Compression, Encryption, VolumeView);

/// what is known when the object could not be opened safely.
const NO_FACTS: StorageFacts = (
    None,
    Medium::Unknown,
    Compression::Unknown,
    Encryption::NotChecked,
    VolumeView::UNKNOWN,
);

#[cfg(target_os = "linux")]
fn storage_facts(path: &Path, meta: &Metadata) -> StorageFacts {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;

    use nix::fcntl::{OFlag, open};
    use nix::sys::stat::Mode;

    let Ok(fd) = open(
        path,
        OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    ) else {
        return NO_FACTS;
    };
    let file = std::fs::File::from(fd);
    let Ok(opened) = file.metadata() else {
        return NO_FACTS;
    };
    if opened.dev() != meta.dev() || opened.ino() != meta.ino() || opened.file_type().is_symlink() {
        return NO_FACTS;
    }
    let descriptor = format!("/proc/self/fd/{}", file.as_raw_fd());
    let descriptor = Path::new(&descriptor);
    let filesystem = storage::assessment_filesystem(descriptor);
    let compression = storage::assessment_compression(descriptor, filesystem.as_deref());
    let mut encryption = storage::assessment_encryption(descriptor, filesystem.as_deref());
    if matches!(filesystem.as_deref(), Some("ext4" | "f2fs" | "ubifs")) {
        encryption = encryption.with_fscrypt(storage::encrypted_file(&file));
    }
    (
        filesystem,
        storage::assessment_medium(descriptor),
        compression,
        encryption,
        VolumeView::UNKNOWN,
    )
}

/// the open, fstat and fstatfs run with materialization off, so a dataless file is never downloaded
/// for its facts: its open either needs no data or fails, which leaves the facts unknown.
#[cfg(target_os = "macos")]
fn storage_facts(path: &Path, meta: &Metadata) -> StorageFacts {
    match storage::facts::without_materializing(|| opened_facts(path, meta)) {
        Ok(facts) => facts,
        // a system without the policy has no dataless files, so the open downloads nothing.
        Err(storage::facts::Unguarded::Unsupported) => opened_facts(path, meta),
        Err(storage::facts::Unguarded::NotSet) => NO_FACTS,
    }
}

#[cfg(target_os = "macos")]
fn opened_facts(path: &Path, meta: &Metadata) -> StorageFacts {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return NO_FACTS;
    };
    let Ok(opened) = file.metadata() else {
        return NO_FACTS;
    };
    if opened.dev() != meta.dev() || opened.ino() != meta.ino() {
        return NO_FACTS;
    }
    let compressed =
        nix::sys::stat::fstat(&file).is_ok_and(|stat| stat.st_flags & libc::UF_COMPRESSED != 0);
    // the volume facts come from the run's cache and are only read when they are shown.
    let (medium, volume) = if storage::facts::volume_details() {
        let facts = storage::facts::volume_of_open_directory(&file);
        (facts.medium(), facts.view())
    } else {
        (Medium::Unknown, VolumeView::UNKNOWN)
    };
    (
        nix::sys::statfs::fstatfs(&file)
            .ok()
            .map(|stat| stat.filesystem_type_name().to_owned()),
        medium,
        if compressed {
            Compression::Enabled
        } else {
            Compression::Unknown
        },
        Encryption::NotChecked,
        volume,
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn storage_facts(_path: &Path, _meta: &Metadata) -> StorageFacts {
    NO_FACTS
}

#[cfg(test)]
mod tests;
