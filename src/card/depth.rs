//! the depth view that `?` at the question and `-v` print, the same in both: every target without
//! `and N more`, every copy with the available actions, a dim line of facts per
//! target, what reaches the old blocks, and everything that was not checked. commands are printed,
//! never run, and the snapshot commands follow the target's own filesystem.

use super::layout::{Line, Span, command, glyph, verdict_glyph, words};
use super::{Card, Target};
use crate::assessment::target::{Os, TargetKind, TargetVolume};
use crate::assessment::verdict::Cause;
use crate::cli::NAME;
use crate::explain::{Trim, shell_word};
use crate::storage::{Compression, Kind, Medium, Protection, VolumeEncryption};
use crate::ui::glyph::Glyph;
use crate::ui::paint::Paint;
use crate::ui::{count, shown, shown_str};

/// what no run looks at, for any target. the docs list the same places.
const NEVER_CHECKED: [&str; 9] = [
    "renames and unreachable objects in git",
    "editor history elsewhere",
    #[cfg(target_os = "linux")]
    "other thumbnails and application caches",
    #[cfg(not(target_os = "linux"))]
    "application caches and thumbnails",
    "desktop search indexes",
    "sudo's log and shell history (the names you typed)",
    "attachments in mail and chat",
    "the filesystem journal",
    "the page cache",
    "hibernation",
];

/// what filevault off means on a mac whose internal disk the hardware encrypts anyway. the verdict
/// stays as it is: the key that protects the data is the one the mac unlocks at every start.
const FILEVAULT_OFF: &str = "filevault off: a mac with apple silicon or a t2 chip still encrypts its internal disk in hardware, so the system's erase all content and settings destroys that key; until then anyone who starts this mac can read the disk, and filevault would make a start need your password";

/// a mount point can be a file, a protected path or a drive root.
/// start with a preview in a folder the reader chose on the volume.
pub(crate) fn free_space_preview() -> String {
    format!("{NAME} free-space -n .")
}

pub(super) fn lines(card: &Card<'_>) -> Vec<Line> {
    let mut lines = vec![Line::text(2, "details")];
    for (index, target) in card.targets.iter().enumerate() {
        if index > 0 {
            lines.push(Line::Blank);
        }
        lines.push(target.line(4));
        let facts = target
            .facts(card.excludes, usize::MAX)
            .into_iter()
            .chain(extra_facts(target));
        for fact in facts {
            lines.push(Line::item(
                6,
                vec![glyph(Glyph::Fact), words(format!(" {fact}"))],
            ));
        }
        lines.extend(super::copies::depth_lines(target, 4));
        lines.extend(key_lines(target));
        if let Some(facts) = facts_line(&target.report.facts.volume, target.kind()) {
            lines.push(Line::item(4, facts));
        }
        if target.report.facts.volume.protection
            == Some((VolumeEncryption::FileVault, Protection::Disabled))
        {
            lines.push(Line::text(6, FILEVAULT_OFF));
        }
        let verdict = target.report.verdict_line();
        lines.push(Line::item(
            4,
            vec![
                verdict_glyph(verdict.glyph),
                words(format!(" {}", verdict.text)),
            ],
        ));
        lines.extend(reach(target));
        lines.push(Line::text(4, full_not_checked(target)));
    }
    // where the system pages memory out, once for the run: the swap is still not checked.
    if let Some(swap) = crate::storage::swap::report() {
        lines.push(Line::Blank);
        lines.push(Line::text(4, swap));
    }
    lines
}

/// facts from the walk that only the details show.
fn extra_facts(target: &Target<'_>) -> Vec<String> {
    let summary = target.summary;
    let mut notes = Vec::new();
    if summary.efs > 0 {
        notes.push(format!(
            "{} marked as encrypted with efs (windows file encryption)",
            count(summary.efs, "file", "files")
        ));
    }
    if summary.other > 0 {
        notes.push(format!(
            "{} (fifos, sockets, devices) {} refused and kept with {}",
            count(summary.other, "special entry", "special entries"),
            if summary.other == 1 { "is" } else { "are" },
            if summary.other == 1 {
                "its directory"
            } else {
                "their directories"
            }
        ));
    }
    if summary.depth_limited {
        notes.push(format!(
            "directory nesting exceeds {} levels; deeper entries are kept",
            crate::erase::MAX_DEPTH
        ));
    }
    if summary.coverage_limited {
        notes.push(
            "under root, a hard-linked file is erased only when every name is inside the same erased tree"
                .to_owned(),
        );
    }
    notes
}

/// a container whose key protects the target: what it is, how to destroy its key, and what that
/// does not reach.
fn key_lines(target: &Target<'_>) -> Vec<Line> {
    let Some(container) = &target.report.key.container else {
        return Vec::new();
    };
    let detail = container.detail();
    let mut lines = vec![Line::text(4, format!("key: {}", detail.fact))];
    if let Some(action) = detail.action {
        lines.push(Line::item(
            6,
            vec![glyph(Glyph::Action), words(format!(" {action}"))],
        ));
    }
    lines.push(Line::text(6, detail.limits));
    lines
}

/// `btrfs at /home · ssd (nvme0n1) · encryption: none detected`, dim. a link or a special file
/// has no volume read.
pub(super) fn facts_line(volume: &TargetVolume, kind: TargetKind) -> Option<Vec<Span>> {
    if !matches!(kind, TargetKind::File | TargetKind::Dir) {
        return None;
    }
    let mut parts = Vec::new();
    let fs = volume.filesystem.as_deref().map(shown_str);
    parts.push(match (fs, &volume.mount, volume.drive) {
        (Some(fs), Some(mount), _) => format!("{fs} at {}", shown(mount)),
        (Some(fs), None, Some(letter)) => format!("{fs} on drive {letter}:"),
        (Some(fs), None, None) => fs,
        (None, ..) => "filesystem type unknown".to_owned(),
    });
    let disk = volume
        .layers
        .as_ref()
        .and_then(|layers| layers.disk.as_deref())
        .map(|disk| format!(" ({})", shown_str(disk)))
        .unwrap_or_default();
    if matches!(volume.kind(), Some(Kind::Local | Kind::CopyOnWrite)) {
        parts.push(match volume.medium {
            Medium::Flash => format!("ssd{disk}"),
            Medium::Rotational => format!("reported rotational{disk}"),
            Medium::Unknown => "disk type not reported".to_owned(),
        });
    }
    match volume.compression {
        Compression::Enabled => parts.push("compression on".to_owned()),
        Compression::NotSupported => parts.push("no compression".to_owned()),
        Compression::Unknown => {}
    }
    parts.push(encryption(volume));
    if volume.lvm() {
        parts.push("lvm".to_owned());
    }
    let mut spans = Vec::new();
    for (index, part) in parts.into_iter().enumerate() {
        if index > 0 {
            spans.extend([
                words(" "),
                Span::Glyph(Glyph::Fact, Some(Paint::Dim)),
                words(" "),
            ]);
        }
        // each fact is short and painted in one piece; the line breaks between facts.
        spans.push(Span::Whole(part, Some(Paint::Dim)));
    }
    Some(spans)
}

fn encryption(volume: &TargetVolume) -> String {
    let protection = match volume.protection {
        Some((VolumeEncryption::FileVault, Protection::Enabled)) => Some("filevault on"),
        Some((VolumeEncryption::FileVault, Protection::Disabled)) => Some("filevault off"),
        Some((VolumeEncryption::BitLocker, Protection::Enabled)) => Some("bitlocker on"),
        Some((VolumeEncryption::BitLocker, Protection::Disabled)) => Some("bitlocker off"),
        Some((VolumeEncryption::BitLocker, Protection::Suspended)) => Some("bitlocker suspended"),
        Some((VolumeEncryption::BitLocker, Protection::Converting)) => Some("bitlocker converting"),
        Some((VolumeEncryption::BitLocker, Protection::UsedSpaceOnly)) => {
            Some("bitlocker on, used space only")
        }
        Some((VolumeEncryption::FileVault, _)) | None => None,
    };
    if let Some(protection) = protection {
        return protection.to_owned();
    }
    if volume.os != Os::Linux {
        return "encryption: not reported".to_owned();
    }
    match volume.encryption_code() {
        "not_checked" => "encryption: not checked".to_owned(),
        "none_detected" => "encryption: none detected".to_owned(),
        "luks_container" => "encryption: luks container".to_owned(),
        "fscrypt" => "encryption: fscrypt".to_owned(),
        "fscrypt_dm_crypt" => format!(
            "encryption: fscrypt on {}",
            volume.encrypts().unwrap_or("dm-crypt")
        ),
        code => format!(
            "encryption: {}",
            volume
                .encrypts()
                .map_or_else(|| code.replace('_', " "), str::to_owned)
        ),
    }
}

pub(super) fn copy_on_write(filesystem: Option<&str>) -> Line {
    let advice = match filesystem {
        Some("apfs") => {
            "snapshots and clones can keep old blocks. before giving away a supported mac, use erase all content and settings for its internal storage"
        }
        Some("f2fs" | "nilfs2" | "ubifs") => {
            "old blocks become free only when the filesystem reclaims them. a fill can only write blocks that are free while it runs"
        }
        _ => {
            "snapshots and clones can keep old blocks. a fill can only write blocks the filesystem releases"
        }
    };
    action(advice.to_owned(), None)
}

/// `→ what reaches old blocks:` for the verdict's reason, and the commands that go with it.
fn reach(target: &Target<'_>) -> Vec<Line> {
    let volume = &target.report.facts.volume;
    let Some(cause) = target.report.verdict.causes().first().copied() else {
        return Vec::new();
    };
    let key = "destroying the key of encryption that was on before the data was written";
    let what = match cause {
        Cause::CopyOnWrite => return vec![copy_on_write(volume.filesystem.as_deref())],
        Cause::Compression => return vec![action(
            "old compressed blocks may remain. a fill can only write free blocks".to_owned(),
            None,
        )],
        Cause::Overlay => Some(
            "only erasing the lower layer itself, the image or directory it comes from; an image's layers also sit in every registry it was pushed to"
                .to_owned(),
        ),
        Cause::Network if volume.filesystem.as_deref() == Some("drvfs") => Some(
            "running the same erase on windows instead, where the drive's own facts are read"
                .to_owned(),
        ),
        Cause::Network | Cause::RemoteDrive => Some(
            "only the server: erase there, or ask its administrator; it may keep snapshots too"
                .to_owned(),
        ),
        Cause::FuseOrUnknown => Some(
            "whatever is behind this filesystem; find out before relying on an overwrite"
                .to_owned(),
        ),
        Cause::Flash => Some(format!(
            "only the drive's own erase of the whole disk, or {key}"
        )),
        Cause::DataJournal => Some(
            "the journal keeps copies of file data until the filesystem writes over them; nothing here reaches them"
                .to_owned(),
        ),
        _ => None,
    };
    let mut lines = Vec::new();
    if let Some(what) = what {
        lines.push(action(format!("what reaches old blocks: {what}"), None));
    }
    match cause {
        Cause::Memory => lines.push(action(
            "what reaches old pages: the data is in ram; pages written to swap stay there until swap is overwritten, and encrypted swap with a key made at each boot drops them at shutdown".to_owned(),
            None,
        )),
        Cause::Flash => lines.extend(trim(target)),
        Cause::MediumUnknown => lines.extend(disk_report(volume, target.path)),
        Cause::Lvm => lines.push(action(
            "list the lvm snapshots:".to_owned(),
            Some("sudo lvs".to_owned()),
        )),
        _ => {}
    }
    if target.report.verdict.leaves_earlier_versions() && target.kind() != TargetKind::Link {
        lines.push(action(
            "earlier versions may remain. preview a free-space fill from a folder on this volume:"
                .to_owned(),
            Some(free_space_preview()),
        ));
    }
    lines
}

/// the command that shows what the disk reports about itself, and the windows seek hint for
/// `path`.
pub(super) fn disk_report(volume: &TargetVolume, path: &std::path::Path) -> Vec<Line> {
    let mut lines = vec![action(
        "what the disk reports:".to_owned(),
        Some(match volume.os {
            Os::Linux => "lsblk -d -o NAME,ROTA,TRAN,MODEL".to_owned(),
            Os::Macos => {
                let Some(mount) = volume.mount.as_deref().and_then(shell_word) else {
                    return Vec::new();
                };
                format!("diskutil info {mount}")
            }
            Os::Windows => {
                "Get-PhysicalDisk | Format-Table FriendlyName,BusType,MediaType".to_owned()
            }
        }),
    )];
    if let Some(hint) = seek_hint(path) {
        lines.push(Line::item(
            6,
            vec![glyph(Glyph::Fact), words(format!(" {hint}"))],
        ));
    }
    lines
}

/// what the windows disk driver says about seeking, a hint and nothing more: virtual and raid
/// disks can report either.
#[cfg(windows)]
fn seek_hint(path: &std::path::Path) -> Option<&'static str> {
    match crate::storage::facts::volume_at(path).seek_penalty()? {
        false => Some(
            "the driver reports no seek penalty, as ssds usually do, but virtual and raid disks can too; only a hint",
        ),
        true => {
            Some("the driver reports a seek penalty, as spinning disks usually do; only a hint")
        }
    }
}

#[cfg(not(windows))]
fn seek_hint(_path: &std::path::Path) -> Option<&'static str> {
    None
}

/// trim after the erase on flash. it asks the drive to discard freed blocks; it is not an erase.
fn trim(target: &Target<'_>) -> Vec<Line> {
    let facts = &target.report.facts;
    trim_after(
        "the erase",
        &facts.volume,
        crate::assessment::target::trim(target.path, facts),
    )
}

/// trim after `work` on flash, from the linux discard facts `trim` of the volume.
pub(super) fn trim_after(work: &str, volume: &TargetVolume, trim: Option<Trim>) -> Vec<Line> {
    let tail = "asks the drive to discard freed blocks; not an erase".to_owned();
    match volume.os {
        Os::Linux => {
            let note = match trim {
                Some(Trim::Plain) => "",
                Some(Trim::MayFail) => "; a layer below may not pass discard",
                Some(Trim::Online | Trim::Refused) | None => return Vec::new(),
            };
            let Some(mount) = volume.mount.as_deref().and_then(shell_word) else {
                return Vec::new();
            };
            vec![action(
                format!("after {work}, {tail}{note}:"),
                Some(format!("sudo fstrim -v {mount}")),
            )]
        }
        Os::Windows => {
            let Some(letter) = volume.drive.filter(char::is_ascii_alphabetic) else {
                return Vec::new();
            };
            vec![action(
                format!("after {work}, {tail}:"),
                Some(format!("Optimize-Volume -DriveLetter {letter} -ReTrim")),
            )]
        }
        Os::Macos => Vec::new(),
    }
}

/// `→ <text>`, with a command after it.
pub(super) fn action(text: String, run: Option<String>) -> Line {
    let mut spans = vec![glyph(Glyph::Action), words(format!(" {text}"))];
    if let Some(run) = run {
        spans.extend([words(" "), command(run)]);
    }
    Line::item(4, spans)
}

/// every place not checked for the target, the checks that gave no answer first, then the places
/// no run looks at.
fn full_not_checked(target: &Target<'_>) -> String {
    let all: Vec<String> = target
        .report
        .could_not_check
        .iter()
        .map(|item| item.text().to_owned())
        .chain(target.report.not_checked.iter().map(|item| item.text()))
        .chain(NEVER_CHECKED.iter().map(|item| (*item).to_owned()))
        .collect();
    format!("not checked: {}", all.join("; "))
}
