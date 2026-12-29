//! the card of a free-space erase: the directory whose volume is filled and how much is free, the
//! facts a reader needs before the volume runs full, how the fill meets the storage, by the same
//! levels as an overwrite, and what was not checked. a dry run prints it on stdout, a run with the
//! question on stderr before the question, and `?` or `-v` add the depth view.

use std::path::{Path, PathBuf};

use super::depth::{action, disk_report, facts_line, trim_after};
use super::layout::{Line, glyph, verdict_glyph, words};
use super::question::Question;
use crate::assessment::known_copies::{self, KnownCopies, KnownCopy};
use crate::assessment::not_checked::{self, NotChecked};
use crate::assessment::target::{self, TargetFacts, TargetKind};
use crate::assessment::verdict::{self, Cause, TargetVerdict};
use crate::explain::Trim;
use crate::preview::human_bytes;
use crate::storage::{Protection, VolumeEncryption};
use crate::ui::glyph::Glyph;
use crate::ui::{count, shown, shown_str};

/// what a fill of free space never reaches, on any volume. the docs list the same places.
const NEVER_REACHED: [&str; 4] = [
    "names and metadata of deleted files",
    "the filesystem journal",
    "spare blocks inside the drive",
    "hibernation",
];

/// everything the card says about one free-space erase.
pub(crate) struct FreeSpace {
    /// the directory as given, absolute.
    dir: PathBuf,
    /// free bytes, the blocks reserved for root included: the run is root and fills them too.
    free: Option<u64>,
    reserved: Option<u64>,
    /// the device or dataset the filesystem is mounted from.
    source: Option<String>,
    facts: TargetFacts,
    verdict: TargetVerdict,
    /// only the snapshots of the volume and the probes that gave no answer.
    snapshots: KnownCopies,
    not_checked: Vec<NotChecked>,
    trim: Option<Trim>,
    /// a dry run with `--log`: the log is not written, and the card says so.
    log_not_written: bool,
}

impl FreeSpace {
    /// reads the facts of the volume that `selected` fills. `dir` is the directory as given;
    /// `filled` is the same directory with links resolved, as the fill follows them. the volume
    /// probes must have been joined.
    pub(crate) fn build(
        dir: &Path,
        filled: &Path,
        selected: &crate::wipe::Directory,
        log_not_written: bool,
    ) -> Self {
        let facts = target::observe(filled);
        let (free, reserved) = selected.space();
        Self {
            dir: crate::paths::absolute_as_given(dir),
            free,
            reserved,
            source: selected.source(),
            verdict: verdict::decide_fill(&facts),
            snapshots: known_copies::volume_snapshots(filled, &facts),
            not_checked: not_checked::for_free_space(facts.volume.os),
            trim: target::trim(filled, &facts),
            facts,
            log_not_written,
        }
    }

    /// the free bytes measured before the question, which the progress bar counts against.
    pub(crate) fn free(&self) -> Option<u64> {
        self.free
    }

    /// the card without the question: the directory and its free space, its facts, the verdict
    /// and what was not checked.
    pub(crate) fn lines(&self) -> Vec<Line> {
        let mut lines = vec![self.line(2)];
        for fact in self.facts() {
            lines.push(Line::item(
                4,
                vec![glyph(Glyph::Fact), words(format!(" {fact}"))],
            ));
        }
        lines.push(Line::Blank);
        lines.push(self.verdict_line(2));
        lines.push(Line::text(
            2,
            not_checked::line(&self.snapshots.could_not_check, &self.not_checked),
        ));
        if self.log_not_written {
            lines.push(Line::text(2, "--log is not written in a dry run"));
        }
        lines
    }

    /// the depth view: the facts of the volume, the commands that list its snapshots, what reaches
    /// the old blocks and everything that was not checked.
    pub(crate) fn depth(&self) -> Vec<Line> {
        let volume = &self.facts.volume;
        let mut lines = vec![Line::text(2, "details"), self.line(4)];
        for fact in self.facts().into_iter().chain(self.encryption_notes()) {
            lines.push(Line::item(
                6,
                vec![glyph(Glyph::Fact), words(format!(" {fact}"))],
            ));
        }
        for copy in &self.snapshots.copies {
            if let KnownCopy::Snapshots { tool, .. } = copy {
                lines.push(action(
                    "list the snapshots:".to_owned(),
                    Some(super::copies::snapshot_listing(tool, volume)),
                ));
            }
        }
        if let Some(facts) = facts_line(volume, TargetKind::Dir) {
            lines.push(Line::item(4, facts));
        }
        lines.push(self.verdict_line(4));
        lines.extend(self.reach());
        let all: Vec<String> = self
            .snapshots
            .could_not_check
            .iter()
            .map(|item| item.text().to_owned())
            .chain(self.not_checked.iter().map(|item| item.text()))
            .chain(NEVER_REACHED.iter().map(|item| (*item).to_owned()))
            .collect();
        lines.push(Line::text(4, format!("not checked: {}", all.join("; "))));
        lines
    }

    /// `erase the free space of /home (212 gib)? [y/N/?]`. the fill asks no typed confirmation,
    /// whatever its size: it removes nothing a reader still has.
    pub(crate) fn question(&self) -> Question {
        let size = self
            .free
            .map(|bytes| format!(" ({})", human_bytes(bytes)))
            .unwrap_or_default();
        Question {
            text: format!(
                "erase the free space of {}{size}? [y/N/?]",
                shown(&self.dir)
            ),
            typed: None,
        }
    }

    /// `free space of /home  212 gib`.
    fn line(&self, indent: usize) -> Line {
        Line::Target {
            indent,
            path: format!("free space of {}", shown(&self.dir)),
            counts: self
                .free
                .map_or_else(|| "size unknown".to_owned(), human_bytes),
        }
    }

    /// the filesystem and where it lives, that the volume runs full, and the snapshots that hold
    /// blocks the fill cannot reach.
    fn facts(&self) -> Vec<String> {
        let volume = &self.facts.volume;
        let fs = volume
            .filesystem
            .as_deref()
            .map_or_else(|| "filesystem type unknown".to_owned(), shown_str);
        let mut place = match (&self.source, volume.drive, &volume.mount) {
            (Some(source), ..) => format!("{fs} on {}", shown_str(source)),
            (None, Some(letter), _) => format!("{fs} on drive {letter}:"),
            (None, None, Some(mount)) => format!("{fs} at {}", shown(mount)),
            (None, None, None) => fs,
        };
        if let Some(reserved) = self.reserved.filter(|&bytes| bytes > 0) {
            place.push_str(&format!(
                ", including {} reserved for root",
                human_bytes(reserved)
            ));
        }
        let mut facts = vec![
            place,
            format!(
                "{} stays full while this runs: programs writing to it may fail",
                volume.label()
            ),
        ];
        facts.extend(self.snapshots.copies.iter().filter_map(|copy| match copy {
            KnownCopy::Snapshots { tool, count: n, .. } => Some(held_by_snapshots(tool, *n)),
            _ => None,
        }));
        facts
    }

    fn verdict_line(&self, indent: usize) -> Line {
        let line = self.verdict.fill_line(&self.facts);
        Line::item(
            indent,
            vec![verdict_glyph(line.glyph), words(format!(" {}", line.text))],
        )
    }

    /// volume encryption that was turned on after data was written leaves that data plain in
    /// free blocks, and the fill reaches those.
    fn encryption_notes(&self) -> Option<String> {
        let volume = &self.facts.volume;
        match volume.protection? {
            (VolumeEncryption::FileVault, Protection::Enabled) => Some(
                "filevault: the internal disk of a mac with apple silicon or a t2 chip was encrypted before filevault was turned on; on other disks, free blocks written before then may hold plain data, and the fill reaches them"
                    .to_owned(),
            ),
            (VolumeEncryption::BitLocker, Protection::UsedSpaceOnly) => Some(
                "bitlocker encrypted only the space in use: free space written before it was turned on may hold plain data, and the fill reaches it"
                    .to_owned(),
            ),
            // a whole-volume encryption, or a used-space one whose free space was wiped, left no
            // plain free blocks; the other states are named by the verdict.
            (VolumeEncryption::BitLocker, _) | (_, Protection::Disabled) => None,
            (VolumeEncryption::FileVault, _) => None,
        }
    }

    /// `→ what reaches old blocks:` for the verdict's reason, and the commands that go with it.
    fn reach(&self) -> Vec<Line> {
        let volume = &self.facts.volume;
        let key = "destroying the key of encryption that was on before the data was written";
        let mount = volume
            .mount
            .as_deref()
            .map_or_else(|| "<mount>".to_owned(), shown);
        let reaches = |what: String| action(format!("what reaches old blocks: {what}"), None);
        let Some(cause) = self.verdict.causes().first().copied() else {
            return Vec::new();
        };
        match cause {
            Cause::Flash => {
                let mut lines = vec![reaches(format!(
                    "only the drive's own erase of the whole disk, or {key}"
                ))];
                lines.extend(trim_after("the fill", volume, self.trim, &mount));
                lines
            }
            Cause::CopyOnWrite if volume.filesystem.as_deref() == Some("apfs") => vec![reaches(
                "an apfs volume whose key is destroyed, or, before giving the mac away, erase all content and settings"
                    .to_owned(),
            )],
            Cause::CopyOnWrite
                if matches!(volume.filesystem.as_deref(), Some("f2fs" | "nilfs2" | "ubifs")) =>
            {
                vec![action(
                    "old data becomes free space only after the cleaner reclaims its segments; the fill reaches what is free while it runs"
                        .to_owned(),
                    None,
                )]
            }
            Cause::CopyOnWrite => vec![reaches(format!(
                "deleting the snapshots and clones first, of every subvolume or dataset that shares the space, then the fill; or {key}"
            ))],
            Cause::Overlay => vec![reaches(
                "only erasing the lower layer itself, the image or directory it comes from; an image's layers also sit in every registry it was pushed to"
                    .to_owned(),
            )],
            Cause::DataJournal => vec![reaches(
                "the journal keeps copies of file data until the filesystem writes over them; nothing here reaches them"
                    .to_owned(),
            )],
            Cause::MediumUnknown => disk_report(volume, &mount, &self.dir),
            Cause::Lvm => vec![action(
                "list the lvm snapshots:".to_owned(),
                Some("sudo lvs".to_owned()),
            )],
            _ => Vec::new(),
        }
    }
}

/// `6 local snapshots hold blocks that are not free space`.
fn held_by_snapshots(tool: &str, n: usize) -> String {
    let n = n as u64;
    let what = match tool {
        "vss" => count(n, "shadow copy", "shadow copies"),
        "btrfs" => format!(
            "{} of this subvolume",
            count(n, "btrfs snapshot", "btrfs snapshots")
        ),
        "zfs" => format!(
            "{} of this dataset",
            count(n, "zfs snapshot", "zfs snapshots")
        ),
        _ => count(n, "local snapshot", "local snapshots"),
    };
    let verb = if n == 1 { "holds" } else { "hold" };
    format!("{what} {verb} blocks that are not free space")
}

#[cfg(test)]
mod tests;
