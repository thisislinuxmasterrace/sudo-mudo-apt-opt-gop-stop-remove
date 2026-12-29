//! the verdict of one target: how an overwrite meets its storage. only the physics of writing in
//! place counts here: shared extents, the filesystem, the medium and the layers below them.
//! snapshots, git, sync folders and backups are reported apart, or every file on a volume with
//! restore points would get the same "will not reach".
//!
//! no level is positive. the best one, `in_place`, is a neutral fact: the filesystem writes the
//! file's current blocks in place on a disk that reports itself rotational. it never says "hard
//! disk" or that nothing else is needed, and the not-checked list of such a target always names
//! the earlier versions in free space (`not_checked::for_erase`).
use super::target::{Journal, Os, TargetFacts, TargetKind};
use crate::storage::{Compression, Kind, Medium};
use crate::ui::glyph::Glyph;

/// the json `verdict.level`. several rows of the table share `unknown`; the row itself is in
/// `TargetVerdict::row`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level {
    LinkOnly,
    NameOnly,
    WillNotReach,
    Unknown,
    MayMiss,
    InPlace,
}

impl Level {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::LinkOnly => "link_only",
            Self::NameOnly => "name_only",
            Self::WillNotReach => "will_not_reach",
            Self::Unknown => "unknown",
            Self::MayMiss => "may_miss",
            Self::InPlace => "in_place",
        }
    }

    /// the glyph in front of the verdict line. `in_place` gets the neutral fact glyph, like the
    /// levels that overwrite nothing.
    pub(crate) fn glyph(self) -> Glyph {
        match self {
            Self::LinkOnly | Self::NameOnly | Self::InPlace => Glyph::Fact,
            Self::WillNotReach | Self::MayMiss => Glyph::Warn,
            Self::Unknown => Glyph::Unknown,
        }
    }
}

/// the json `verdict.causes`, declared in the order of the levels table: an earlier row is worse
/// and wins, and causes of one row keep this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Cause {
    /// row 1: a symbolic link or a junction.
    Link,
    /// row 2: every file is a dataless cloud placeholder.
    Placeholder,
    /// row 3.
    CopyOnWrite,
    Overlay,
    Compression,
    SharedBlocks,
    ReadOnly,
    /// row 4.
    Network,
    RemoteDrive,
    FuseOrUnknown,
    FsUnreadable,
    /// row 5.
    Flash,
    Memory,
    DataJournal,
    /// row 6.
    MediumUnknown,
    Lvm,
    /// a device-mapper layer that is neither lvm nor encrypting, a loop device, or a stack that
    /// could not be read.
    DeviceLayer,
    /// ext3 or ext4 whose data journal mode could not be read.
    JournalUnknown,
    SharedBlocksUnknown,
    /// row 7.
    Rotational,
}

impl Cause {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Link => "link",
            Self::Placeholder => "placeholder",
            Self::CopyOnWrite => "copy_on_write",
            Self::Overlay => "overlay",
            Self::Compression => "compression",
            Self::SharedBlocks => "shared_blocks",
            Self::ReadOnly => "read_only",
            Self::Network => "network",
            Self::RemoteDrive => "remote_drive",
            Self::FuseOrUnknown => "fuse_or_unknown",
            Self::FsUnreadable => "fs_unreadable",
            Self::Flash => "flash",
            Self::Memory => "memory",
            Self::DataJournal => "data_journal",
            Self::MediumUnknown => "medium_unknown",
            Self::Lvm => "lvm",
            Self::DeviceLayer => "device_layer",
            Self::JournalUnknown => "journal_unknown",
            Self::SharedBlocksUnknown => "shared_blocks_unknown",
            Self::Rotational => "rotational",
        }
    }

    /// the row of the levels table, 1 to 7, in the order the rows are evaluated: the first row with
    /// a cause decides. the card ranks the rows by how bad they are (`card::severity`).
    pub(crate) fn row(self) -> u8 {
        match self {
            Self::Link => 1,
            Self::Placeholder => 2,
            Self::CopyOnWrite
            | Self::Overlay
            | Self::Compression
            | Self::SharedBlocks
            | Self::ReadOnly => 3,
            Self::Network | Self::RemoteDrive | Self::FuseOrUnknown | Self::FsUnreadable => 4,
            Self::Flash | Self::Memory | Self::DataJournal => 5,
            Self::MediumUnknown
            | Self::Lvm
            | Self::DeviceLayer
            | Self::JournalUnknown
            | Self::SharedBlocksUnknown => 6,
            Self::Rotational => 7,
        }
    }

    pub(crate) fn level(self) -> Level {
        match self.row() {
            1 => Level::LinkOnly,
            2 => Level::NameOnly,
            3 => Level::WillNotReach,
            5 => Level::MayMiss,
            7 => Level::InPlace,
            _ => Level::Unknown,
        }
    }
}

/// what the walk of one target counted from the metadata it already holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileFacts {
    pub(crate) files: u64,
    /// regular files with no local data (macos dataless).
    pub(crate) dataless: u64,
    /// regular files marked compressed (the ntfs attribute, macos `UF_COMPRESSED`).
    pub(crate) compressed: u64,
    /// the walk could not tell whether more regular files were selected.
    incomplete: bool,
    shared: bool,
    shared_checked: bool,
}

impl FileFacts {
    pub(crate) fn of(summary: &crate::preview::Summary) -> Self {
        Self {
            files: summary.files,
            dataless: summary.dataless,
            compressed: summary.compressed,
            incomplete: summary.unreadable > 0 || summary.depth_limited || summary.refused > 0,
            shared: summary.shared > 0,
            shared_checked: summary.shared_checked && summary.shared_unknown == 0,
        }
    }
}

/// the level of one target and every cause of its row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetVerdict {
    level: Level,
    /// never empty; every cause is of the same row.
    causes: Vec<Cause>,
}

impl TargetVerdict {
    pub(crate) fn level(&self) -> Level {
        self.level
    }

    pub(crate) fn causes(&self) -> &[Cause] {
        &self.causes
    }

    /// the row of the levels table.
    pub(crate) fn row(&self) -> u8 {
        self.causes.first().map_or(6, |cause| cause.row())
    }

    /// rows 6 and 7: the overwrite may reach the current blocks, and then what is left are the
    /// versions an editor or a save wrote elsewhere before, now in free space.
    pub(crate) fn leaves_earlier_versions(&self) -> bool {
        matches!(self.row(), 6 | 7)
    }

    /// the verdict line of the card, without the glyph: `<verdict>: <reason>[ (<x> encrypts them)]`.
    pub(crate) fn line(&self, target: &TargetFacts, files: &FileFacts) -> VerdictLine {
        let first = self.first();
        match first {
            Cause::Link => {
                let target = target
                    .link
                    .as_deref()
                    .map_or_else(|| "its target".to_owned(), crate::ui::shown);
                return VerdictLine {
                    glyph: Glyph::Fact,
                    text: format!("removes the link only; {target} is not touched"),
                };
            }
            Cause::Placeholder => {
                let text = if target.kind == TargetKind::Dir {
                    "the selected files have no local data. removing their names may delete them online"
                } else {
                    "no local data. removing the name may delete the file online"
                };
                return VerdictLine {
                    glyph: Glyph::Fact,
                    text: text.to_owned(),
                };
            }
            _ => {}
        }
        let verdict = match (self.level, first) {
            (_, Cause::Memory) => "overwrite may miss old copies",
            (_, Cause::SharedBlocks) => "overwrite will not reach shared blocks",
            (Level::WillNotReach, _) => "overwrite will not reach old blocks",
            (Level::MayMiss, _) => "overwrite may miss old blocks",
            (Level::InPlace, _) => "overwrite writes in place",
            _ => "cannot tell if overwrite reaches old blocks",
        };
        let reason = reason(first, target, files);
        self.verdict_line(verdict, &reason, target)
    }

    /// the verdict line of the free-space card: how a fill of the free blocks meets the same
    /// storage. an ssd keeps spare blocks the fill cannot reach, and an overlay fills its upper
    /// layer only; the other reasons read as they do for an overwrite.
    pub(crate) fn fill_line(&self, target: &TargetFacts) -> VerdictLine {
        let first = self.first();
        let verdict = match (self.level, first) {
            (_, Cause::Memory) => "the fill may miss old copies",
            (Level::WillNotReach, _) => "the fill cannot reliably reach old blocks",
            (Level::MayMiss, _) => "the fill may miss old blocks",
            (Level::InPlace, _) => "the fill writes free blocks in place",
            _ => "cannot tell if the fill reaches old blocks",
        };
        let reason = match first {
            Cause::Flash => "ssd keeps spare blocks it does not expose".to_owned(),
            Cause::Overlay => {
                "overlay fills its upper layer; the lower layers are never written".to_owned()
            }
            cause => reason(cause, target, &FileFacts::default()),
        };
        self.verdict_line(verdict, &reason, target)
    }

    fn first(&self) -> Cause {
        self.causes.first().copied().unwrap_or(Cause::MediumUnknown)
    }

    /// `<verdict>: <reason>[ (<x> encrypts them)]`, with the level's glyph.
    fn verdict_line(&self, verdict: &str, reason: &str, target: &TargetFacts) -> VerdictLine {
        let encrypts = target
            .volume
            .encrypts()
            .map(|name| format!(" ({name} encrypts them)"))
            .unwrap_or_default();
        VerdictLine {
            glyph: self.level.glyph(),
            text: format!("{verdict}: {reason}{encrypts}"),
        }
    }
}

/// the reason after the verdict for every cause from row 3 on. a link and a placeholder have whole
/// lines of their own (`TargetVerdict::line`); here they only name the filesystem.
fn reason(cause: Cause, target: &TargetFacts, files: &FileFacts) -> String {
    let volume = &target.volume;
    let fs = volume
        .filesystem
        .as_deref()
        .map_or_else(|| "the filesystem".to_owned(), crate::ui::shown_str);
    match cause {
        Cause::Link | Cause::Placeholder => fs,
        Cause::CopyOnWrite if log_structured(volume.filesystem.as_deref()) => {
            format!("{fs} is log-structured")
        }
        Cause::CopyOnWrite => format!("{fs} is copy-on-write"),
        Cause::Overlay => "overlay copies the file up; the lower layer is never written".to_owned(),
        Cause::Compression => format!("{fs} compresses {}", compressed_subject(target, files)),
        Cause::SharedBlocks => format!("{fs} keeps them for other files"),
        Cause::ReadOnly => format!("{fs} is read-only"),
        Cause::Network if volume.filesystem.as_deref() == Some("drvfs") => {
            "a windows drive seen through wsl; run mudo on windows for its facts".to_owned()
        }
        Cause::Network => format!("{fs} is a network filesystem; the server writes"),
        Cause::RemoteDrive => {
            format!("{} is a remote drive; the server writes", volume.label())
        }
        Cause::FuseOrUnknown => format!("{fs} is fuse or unrecognized"),
        Cause::FsUnreadable => "the filesystem type could not be read".to_owned(),
        Cause::Flash => match volume.layers.as_ref().and_then(|l| l.disk.as_deref()) {
            Some(disk) => format!("ssd ({}), {fs}", crate::ui::shown_str(disk)),
            None => format!("ssd, {fs}"),
        },
        Cause::Memory => format!("{fs} lives in ram; old pages may be in swap"),
        Cause::DataJournal => format!("{fs} journals file data (data=journal)"),
        Cause::MediumUnknown => format!("{} does not report its disk type", volume.label()),
        Cause::Lvm => "lvm volume; its snapshots are not checked".to_owned(),
        Cause::DeviceLayer if volume.layers.is_none() => {
            format!("the device layers under {fs} could not be read")
        }
        Cause::DeviceLayer => format!("a device-mapper or loop layer sits under {fs}"),
        Cause::JournalUnknown => format!("the journal mode of {fs} could not be read"),
        Cause::SharedBlocksUnknown => format!("could not check for shared blocks on {fs}"),
        Cause::Rotational => format!("reported rotational, {fs}"),
    }
}

/// a verdict line: the glyph goes in front of the text, painted by the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VerdictLine {
    pub(crate) glyph: Glyph,
    pub(crate) text: String,
}

fn log_structured(filesystem: Option<&str>) -> bool {
    matches!(filesystem, Some("f2fs" | "nilfs2" | "ubifs"))
}

/// which files a compression reason is about: all of them when the mount compresses, otherwise
/// the counted ones.
fn compressed_subject(target: &TargetFacts, files: &FileFacts) -> String {
    if target.kind == TargetKind::File {
        return "this file".to_owned();
    }
    if target.volume.compression == Compression::Enabled || files.compressed >= files.files {
        return "these files".to_owned();
    }
    format!("{} of these files", files.compressed)
}

/// every cause the facts show, in no particular order.
fn causes(target: &TargetFacts, files: &FileFacts) -> Vec<Cause> {
    if target.kind == TargetKind::Link {
        return vec![Cause::Link];
    }
    let mut found = Vec::new();
    if matches!(target.kind, TargetKind::File | TargetKind::Dir)
        && !files.incomplete
        && files.files > 0
        && files.dataless == files.files
    {
        found.push(Cause::Placeholder);
    }
    let volume = &target.volume;
    if files.shared {
        found.push(Cause::SharedBlocks);
    } else if matches!(volume.filesystem.as_deref(), Some("xfs" | "ocfs2"))
        && (files.incomplete || (files.files > 0 && !files.shared_checked))
    {
        found.push(Cause::SharedBlocksUnknown);
    }
    if volume.remote {
        found.push(Cause::RemoteDrive);
    }
    if volume.compression == Compression::Enabled || files.compressed > 0 {
        found.push(Cause::Compression);
    }
    match volume.kind() {
        None => found.push(Cause::FsUnreadable),
        Some(Kind::CopyOnWrite) if volume.filesystem.as_deref() == Some("overlay") => {
            found.push(Cause::Overlay);
        }
        Some(Kind::CopyOnWrite) => found.push(Cause::CopyOnWrite),
        Some(Kind::Memory) => found.push(Cause::Memory),
        Some(Kind::Network) => found.push(Cause::Network),
        Some(Kind::FuseOrUnknown) => found.push(Cause::FuseOrUnknown),
        Some(Kind::Local)
            if volume
                .filesystem
                .as_deref()
                .is_some_and(|fs| crate::storage::READ_ONLY.contains(&fs)) =>
        {
            found.push(Cause::ReadOnly);
        }
        Some(Kind::Local) => found.extend(in_place_causes(target)),
    }
    found
}

/// the causes of a filesystem that writes in place. `rotational` only when nothing else speaks
/// against it: linux sysfs reported it and trusted it, no data journal, and no layer below that
/// may write elsewhere. macos and windows never get it: a seek penalty proves nothing.
fn in_place_causes(target: &TargetFacts) -> Vec<Cause> {
    let volume = &target.volume;
    let mut found = Vec::new();
    match (volume.medium, volume.os) {
        (Medium::Flash, _) => found.push(Cause::Flash),
        (Medium::Rotational, Os::Linux) => {}
        (Medium::Rotational | Medium::Unknown, _) => found.push(Cause::MediumUnknown),
    }
    match volume.journal {
        Journal::Mode(crate::wipe::facts::JournalMode::FullData) => found.push(Cause::DataJournal),
        Journal::Unknown => found.push(Cause::JournalUnknown),
        Journal::Mode(_) | Journal::None => {}
    }
    if volume.os == Os::Linux {
        match &volume.layers {
            Some(layers) => {
                if layers.lvm {
                    found.push(Cause::Lvm);
                }
                if layers.other {
                    found.push(Cause::DeviceLayer);
                }
            }
            None => found.push(Cause::DeviceLayer),
        }
    }
    if found.is_empty() {
        found.push(Cause::Rotational);
    }
    found
}

/// the verdict of one target: the worst row among its causes wins, and the verdict lists every
/// cause of that row.
pub(crate) fn decide(target: &TargetFacts, files: &FileFacts) -> TargetVerdict {
    let mut found = causes(target, files);
    found.sort();
    found.dedup();
    let row = found.first().map_or(6, |cause| cause.row());
    found.retain(|cause| cause.row() == row);
    let causes = if found.is_empty() {
        vec![Cause::MediumUnknown]
    } else {
        found
    };
    TargetVerdict {
        level: causes[0].level(),
        causes,
    }
}

/// the verdict of a free-space fill of the volume that holds a directory, by the same rows. the
/// fill is random data, which no filesystem compresses, so compression is no cause here.
pub(crate) fn decide_fill(dir: &TargetFacts) -> TargetVerdict {
    let mut dir = dir.clone();
    dir.kind = TargetKind::Dir;
    dir.volume.compression = Compression::Unknown;
    decide(&dir, &FileFacts::default())
}

/// the fact lines under a target that come from the verdict's inputs: files compressed by the
/// filesystem. the fscrypt folder line is a key fact (`key::KeyFacts::fact_lines`).
pub(crate) fn fact_lines(target: &TargetFacts, files: &FileFacts) -> Vec<String> {
    let mut lines = Vec::new();
    let fs = target
        .volume
        .filesystem
        .as_deref()
        .map_or_else(|| "the filesystem".to_owned(), crate::ui::shown_str);
    match files.compressed {
        0 => {}
        1 => lines.push(format!("1 file is compressed by {fs}")),
        n => lines.push(format!("{n} files are compressed by {fs}")),
    }
    lines
}

#[cfg(test)]
mod tests;
