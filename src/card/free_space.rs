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
            snapshots: known_copies::volume_snapshots(filled),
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
            (VolumeEncryption::BitLocker, Protection::Enabled) => Some(format!(
                "bitlocker: with used-space-only encryption, free space written before it was turned on may hold plain data, and the fill reaches it; manage-bde -status {}: shows the mode",
                volume.drive.map_or_else(|| "<letter>".to_owned(), String::from)
            )),
            (_, Protection::Disabled) => None,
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
                "only erasing the lower layer itself, the image or directory it comes from"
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
mod tests {
    use super::*;
    use crate::assessment::known_copies::SnapshotScope;
    use crate::assessment::not_checked::CouldNotCheck;
    use crate::assessment::target::{Os, TargetVolume};
    use crate::storage::{Encryption, Layers, Medium};
    use crate::ui::stream::{ColorChoice, Env, Output};

    fn text(lines: &[Line]) -> String {
        let output = Output::decide(ColorChoice::Never, &Env::default(), false, None);
        super::super::render(lines, &output)
    }

    fn card(volume: TargetVolume) -> FreeSpace {
        let facts = TargetFacts {
            kind: TargetKind::Dir,
            link: None,
            volume,
        };
        FreeSpace {
            dir: PathBuf::from("/home"),
            free: Some(212 << 30),
            reserved: Some(9_800 << 20),
            source: Some("/dev/sda2".to_owned()),
            verdict: verdict::decide_fill(&facts),
            snapshots: KnownCopies::default(),
            not_checked: not_checked::for_free_space(facts.volume.os),
            trim: None,
            facts,
            log_not_written: false,
        }
    }

    fn linux(medium: Medium) -> TargetVolume {
        TargetVolume {
            filesystem: Some("ext4".to_owned()),
            mount: Some(PathBuf::from("/home")),
            medium,
            encryption: Encryption::NoneDetected,
            layers: Some(Layers::default()),
            ..TargetVolume::unread(Os::Linux)
        }
    }

    #[test]
    fn a_rotational_volume_gets_the_neutral_card_of_the_design() {
        assert_eq!(
            text(&card(linux(Medium::Rotational)).lines()),
            "  free space of /home  212.0 gib\n\
             \x20   - ext4 on /dev/sda2, including 9.6 gib reserved for root\n\
             \x20   - /home stays full while this runs: programs writing to it may fail\n\
             \n\
             \x20 - the fill writes free blocks in place: reported rotational, ext4\n\
             \x20 not checked: blocks held by open files, backup tools, swap\n"
        );
        assert_eq!(
            card(linux(Medium::Rotational)).question().text,
            "erase the free space of /home (212.0 gib)? [y/N/?]"
        );
    }

    #[test]
    fn the_fill_verdict_follows_the_levels_of_an_overwrite() {
        let verdict = |volume| {
            let card = card(volume);
            card.verdict.fill_line(&card.facts).text
        };
        assert_eq!(
            verdict(linux(Medium::Flash)),
            "the fill may miss old blocks: ssd keeps spare blocks it does not expose"
        );
        let apfs = TargetVolume {
            filesystem: Some("apfs".to_owned()),
            mount: Some(PathBuf::from("/System/Volumes/Data")),
            medium: Medium::Flash,
            ..TargetVolume::unread(Os::Macos)
        };
        assert_eq!(
            verdict(apfs),
            "the fill will not reach old blocks: apfs is copy-on-write"
        );
        let lvm = TargetVolume {
            layers: Some(Layers {
                lvm: true,
                ..Layers::default()
            }),
            ..linux(Medium::Rotational)
        };
        assert_eq!(
            verdict(lvm),
            "cannot tell if the fill reaches old blocks: lvm volume; its snapshots are not checked"
        );
        let ntfs = TargetVolume {
            filesystem: Some("ntfs".to_owned()),
            drive: Some('C'),
            ..TargetVolume::unread(Os::Windows)
        };
        assert_eq!(
            verdict(ntfs),
            "cannot tell if the fill reaches old blocks: drive C: does not report its disk type"
        );
    }

    #[test]
    fn compression_is_no_reason_for_a_fill_of_random_data() {
        let compressed = TargetVolume {
            filesystem: Some("btrfs".to_owned()),
            compression: crate::storage::Compression::Enabled,
            ..linux(Medium::Rotational)
        };
        let card = card(compressed);
        assert_eq!(card.verdict.causes(), [Cause::CopyOnWrite]);
    }

    #[test]
    fn snapshots_are_a_fact_and_an_unanswered_count_is_not_checked() {
        let mut card = card(TargetVolume {
            filesystem: Some("apfs".to_owned()),
            mount: Some(PathBuf::from("/System/Volumes/Data")),
            ..TargetVolume::unread(Os::Macos)
        });
        card.source = None;
        card.reserved = Some(0);
        card.snapshots.copies.push(KnownCopy::Snapshots {
            tool: "tmutil",
            scope: SnapshotScope::Volume,
            count: 6,
        });
        let lines = text(&card.lines());
        assert!(
            lines.contains("    - apfs at /System/Volumes/Data\n"),
            "{lines}"
        );
        assert!(
            lines.contains("    - 6 local snapshots hold blocks that are not free space\n"),
            "{lines}"
        );
        assert!(
            lines.contains("not checked: blocks held by open files, backup tools, the trash\n"),
            "{lines}"
        );
        let depth = text(&card.depth());
        assert!(
            depth.contains(
                "-> list the snapshots: diskutil apfs listSnapshots /System/Volumes/Data"
            ),
            "{depth}"
        );
        card.snapshots.copies.clear();
        card.snapshots
            .could_not_check
            .push(CouldNotCheck::LocalSnapshots);
        assert!(
            text(&card.lines()).contains(
                "not checked: local snapshots (could not count), blocks held by open files"
            ),
            "{}",
            text(&card.lines())
        );
        assert_eq!(
            held_by_snapshots("vss", 1),
            "1 shadow copy holds blocks that are not free space"
        );
    }

    #[test]
    fn the_depth_view_names_what_reaches_old_blocks_and_never_promises_more() {
        let mut flash = card(linux(Medium::Flash));
        flash.trim = Some(Trim::Plain);
        let depth = text(&flash.depth());
        assert!(
            depth.starts_with("  details\n    free space of /home  212.0 gib\n"),
            "{depth}"
        );
        assert!(
            depth.contains(
                "-> after the fill, asks the drive to discard freed blocks; not an erase: sudo fstrim -v /home"
            ),
            "{depth}"
        );
        assert!(
            depth.contains("names and metadata of deleted files; the filesystem journal"),
            "{depth}"
        );
        for text in [depth, text(&flash.lines())] {
            assert!(
                !text.contains("unrecoverable") && !text.contains("hard disk"),
                "{text}"
            );
        }
        let unknown = card(TargetVolume {
            filesystem: Some("ntfs".to_owned()),
            drive: Some('D'),
            protection: Some((VolumeEncryption::BitLocker, Protection::Enabled)),
            ..TargetVolume::unread(Os::Windows)
        });
        let depth = text(&unknown.depth());
        assert!(depth.contains("Get-PhysicalDisk"), "{depth}");
        assert!(
            depth.contains("manage-bde -status D: shows the mode"),
            "{depth}"
        );
    }

    #[test]
    fn unknown_free_space_says_so_and_a_dry_run_with_a_log_notes_it() {
        let mut card = card(linux(Medium::Rotational));
        card.free = None;
        card.log_not_written = true;
        let lines = text(&card.lines());
        assert!(
            lines.starts_with("  free space of /home  size unknown\n"),
            "{lines}"
        );
        assert!(
            lines.ends_with("  --log is not written in a dry run\n"),
            "{lines}"
        );
        assert_eq!(
            card.question().text,
            "erase the free space of /home? [y/N/?]"
        );
    }
}
