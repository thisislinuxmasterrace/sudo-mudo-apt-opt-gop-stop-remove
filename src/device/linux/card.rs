//! the card of a device run, in the grammar of the file card: each device with its size and up to
//! three facts, the verdict about the overwrite, the other ways to erase the drive and what is not
//! checked. a dry run prints it on stdout; the question and `-y` print it on stderr before each
//! device's path is typed. `?` and `-v` add the details: every fact read, and how the drive's own
//! commands work. nothing printed here comes from a write.

use std::time::Duration;

use crate::card::layout::{Line, glyph, label, verdict_glyph, words};
use crate::device::advice::{self, Hints, Platform};
use crate::preview::human_bytes;
use crate::ui::glyph::Glyph;
use crate::ui::paint::Paint;
use crate::ui::{count, shown, shown_str};

use super::facts::{Facts, Rotational};
use super::sysfs::read_text;
use super::target::Target;

/// what an overwrite of a whole device does not reach, and the copies it never sees.
const NOT_CHECKED: &str =
    "not checked: spare and remapped blocks, hidden areas (hpa, dco), backup tools";

/// one device of the run, with what was read about it before anything was written.
pub(super) struct Device<'a> {
    pub(super) target: &'a Target,
    pub(super) facts: &'a Facts,
    model: Option<String>,
    serial: Option<String>,
}

/// the lines at the end of the card that say how this run differs.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Notes {
    /// a dry run with `--log`: the log is not written.
    pub(super) log_not_written: bool,
    /// `-y` was given, and still every device is typed.
    pub(super) yes: bool,
}

impl<'a> Device<'a> {
    /// reads the model and the serial number of the drive; neither is needed to erase it.
    pub(super) fn new(target: &'a Target, facts: &'a Facts) -> Self {
        let (model, serial) = identity(target);
        Self {
            target,
            facts,
            model,
            serial,
        }
    }

    /// the path as it was named and typed.
    fn shown(&self) -> String {
        shown(&self.target.shown)
    }

    fn disk(&self) -> String {
        format!("/dev/{}", self.target.disk_name())
    }

    /// `whole disk, 2.0 tib` or `partition of /dev/sdb, 931.5 gib`.
    fn counts(&self) -> String {
        let size = human_bytes(self.facts.size);
        if self.target.partition {
            format!("partition of {}, {size}", self.disk())
        } else {
            format!("whole disk, {size}")
        }
    }

    /// the facts under the device on the card: the node a link resolved to, the drive's model and
    /// serial number, and a whole disk's partitions.
    fn card_facts(&self) -> Vec<String> {
        let mut facts = Vec::new();
        if self.target.shown != self.target.path {
            facts.push(format!("resolved to {}", shown(&self.target.path)));
        }
        if self.model.is_some() || self.serial.is_some() {
            let known = |value: &Option<String>| {
                value
                    .as_deref()
                    .map_or_else(|| "unknown".to_owned(), shown_str)
            };
            facts.push(format!(
                "model {}, serial {}",
                known(&self.model),
                known(&self.serial)
            ));
        }
        if !self.target.partition {
            let partitions = &self.facts.partitions;
            if partitions.is_empty() {
                facts.push("no partitions".to_owned());
            } else {
                let mounted = partitions
                    .iter()
                    .filter(|partition| {
                        self.facts
                            .mounts
                            .iter()
                            .any(|(name, _)| *name == partition.name)
                    })
                    .count();
                let state = if self.facts.multi_device_fs.is_some() {
                    format!("{mounted} shown as mounted, the mount table may omit members")
                } else if mounted == 0 {
                    "none mounted".to_owned()
                } else {
                    format!("{mounted} mounted")
                };
                facts.push(format!(
                    "{}, {state}",
                    count(partitions.len() as u64, "partition", "partitions")
                ));
            }
        }
        facts
    }

    /// the facts the details add: the block size, the medium as the kernel reports it, and where
    /// each partition is mounted.
    fn depth_facts(&self) -> Vec<String> {
        let mut facts = self.card_facts();
        facts.push(format!(
            "logical block {}",
            human_bytes(self.facts.logical_block)
        ));
        facts.push(media_line(self.facts));
        if !self.target.partition {
            for partition in &self.facts.partitions {
                let points: Vec<String> = self
                    .facts
                    .mounts
                    .iter()
                    .filter(|(name, _)| *name == partition.name)
                    .map(|(_, point)| shown(point))
                    .collect();
                let state = if points.is_empty() && self.facts.multi_device_fs.is_some() {
                    "mount status unknown".to_owned()
                } else if points.is_empty() {
                    "not mounted".to_owned()
                } else {
                    format!("mounted at {}", points.join(", "))
                };
                facts.push(format!(
                    "/dev/{}: {}, {state}",
                    partition.name,
                    human_bytes(partition.size())
                ));
            }
        }
        if !self.facts.reported_rotating() {
            facts.push(
                "flash or unknown media may keep blocks that an overwrite cannot reach".into(),
            );
        }
        facts
    }

    /// the verdict about the overwrite, in the words of the file card's levels: a report of
    /// rotational is neutral, never a promise.
    fn verdict(&self) -> (Glyph, String) {
        let disk = self.target.disk_name();
        match (&self.facts.rotational, self.facts.untrusted) {
            (Rotational::Reported, None) => (
                Glyph::Fact,
                "overwrite writes in place: reported rotational".to_owned(),
            ),
            (Rotational::Reported, Some(reason)) => (
                Glyph::Unknown,
                format!(
                    "cannot tell if overwrite reaches old blocks: the reported type cannot be trusted ({reason})"
                ),
            ),
            (Rotational::No, _) => (
                Glyph::Warn,
                format!("overwrite may miss old blocks: ssd ({disk})"),
            ),
            (Rotational::Other(_), _) => (
                Glyph::Unknown,
                format!(
                    "cannot tell if overwrite reaches old blocks: {disk} does not report its disk type"
                ),
            ),
        }
    }

    /// the question for this device: its kind, its size and the path to type, as it was named.
    pub(super) fn question(&self) -> String {
        let kind = if self.target.partition {
            "partition"
        } else {
            "whole disk"
        };
        format!(
            "erase 1 {kind} ({})? type {} to confirm [?]:",
            human_bytes(self.facts.size),
            shown_str(&self.target.typed)
        )
    }

    /// the line after the device is written: the path with what the card said about it, so each
    /// device of a run is told apart, and the time the write took:
    /// `erased /dev/sdb (whole disk, 2.0 tib) in 11 s`, only the first word painted.
    pub(super) fn erased(&self, elapsed: Duration) -> Line {
        let took = crate::progress::render::took(elapsed)
            .map(|took| format!(" in {took}"))
            .unwrap_or_default();
        Line::item(
            0,
            vec![
                label("erased", Paint::Ok),
                words(format!(" {} ({}){took}", self.shown(), self.counts())),
            ],
        )
    }
}

/// the drive's own erase that its facts point to. a namespace's controller is what `nvme id-ctrl`
/// reads; a sata disk that reports no rotation is what `hdparm -I` looks at. a usb bridge passes
/// neither reliably, so a disk behind one gets no sata line.
pub(super) fn hints(target: &Target, facts: &Facts) -> Hints {
    let disk = target.disk_name();
    let partition = target.partition;
    if let Some(controller) = nvme_controller(&disk) {
        return Hints {
            nvme: Some(format!("/dev/{controller}")),
            sata_ssd: None,
            partition,
        };
    }
    let sata_ssd =
        (disk.starts_with("sd") && facts.rotational == Rotational::No && facts.untrusted.is_none())
            .then(|| format!("/dev/{disk}"));
    Hints {
        nvme: None,
        sata_ssd,
        partition,
    }
}

/// what a refused device adds to the advice after the refusals: only a whole disk adds anything,
/// since every way the advice names erases a whole drive, which is more than a partition.
pub(super) fn refusal_hints(target: &Target, facts: &Facts) -> Option<Hints> {
    (!target.partition).then(|| hints(target, facts))
}

/// the card for the devices of the run, without the question.
pub(super) fn lines(devices: &[Device<'_>], notes: Notes) -> Vec<Line> {
    let mut lines = Vec::new();
    for device in devices {
        lines.push(Line::Target {
            indent: 2,
            path: device.shown(),
            counts: device.counts(),
        });
        for fact in device.card_facts() {
            lines.push(fact_line(4, &fact));
        }
    }
    lines.push(Line::Blank);
    lines.extend(verdicts(devices));
    let hints: Vec<Hints> = devices
        .iter()
        .map(|device| hints(device.target, device.facts))
        .collect();
    lines.extend(advice::lines(Platform::Linux, &hints, 2));
    lines.push(Line::text(2, NOT_CHECKED));
    if notes.log_not_written {
        lines.push(Line::text(2, "--log is not written in a dry run"));
    }
    if notes.yes {
        lines.push(Line::text(
            2,
            "-y does not skip the question: a device is erased only after its path is typed",
        ));
    }
    lines
}

/// the details that `?` and `-v` print: every fact read per device, what the overwrite reaches,
/// how the drive's own commands work, and what is not checked.
pub(super) fn depth(devices: &[Device<'_>]) -> Vec<Line> {
    let mut lines = vec![Line::text(2, "details")];
    for (index, device) in devices.iter().enumerate() {
        if index > 0 {
            lines.push(Line::Blank);
        }
        lines.push(Line::Target {
            indent: 4,
            path: device.shown(),
            counts: device.counts(),
        });
        for fact in device.depth_facts() {
            lines.push(fact_line(6, &fact));
        }
    }
    lines.push(Line::item(
        4,
        vec![
            glyph(Glyph::Action),
            words(
                " what reaches old blocks: one pass of random data over every addressable block, then fdatasync; spare and remapped blocks and hidden areas (hpa, dco) are not written",
            ),
        ],
    ));
    let partition = devices.iter().any(|device| device.target.partition);
    lines.extend(advice::depth_lines(4, partition));
    lines.push(Line::text(2, NOT_CHECKED));
    lines
}

fn fact_line(indent: usize, fact: &str) -> Line {
    Line::item(indent, vec![glyph(Glyph::Fact), words(format!(" {fact}"))])
}

/// one line per distinct verdict, the ones that ask for attention first.
fn verdicts(devices: &[Device<'_>]) -> Vec<Line> {
    let mut seen: Vec<(Glyph, String)> = Vec::new();
    for device in devices {
        let verdict = device.verdict();
        if !seen.contains(&verdict) {
            seen.push(verdict);
        }
    }
    seen.sort_by_key(|(glyph, _)| *glyph == Glyph::Fact);
    seen.into_iter()
        .map(|(glyph, text)| Line::item(2, vec![verdict_glyph(glyph), words(format!(" {text}"))]))
        .collect()
}

/// what the kernel reports about the medium. a report of rotational is never worded as a hard disk.
fn media_line(facts: &Facts) -> String {
    match (&facts.rotational, facts.untrusted) {
        (Rotational::Reported, None) => {
            "media: reported rotational (queue/rotational is 1)".to_owned()
        }
        (Rotational::Reported, Some(reason)) => format!(
            "media: unknown ({reason}, the reported type cannot be trusted; queue/rotational is 1)"
        ),
        (other, _) => format!(
            "media: not known to be a hard disk (queue/rotational is {})",
            shown_str(other.as_text())
        ),
    }
}

/// model and serial number of the disk, read only under its own sysfs directory. an nvme
/// namespace's `device` is its controller, or its subsystem with native multipath, and both keep
/// the model and serial there. a sata or usb disk under the scsi layer has no `serial` file: its
/// serial is in the unit serial number page (`vpd_pg80`).
fn identity(target: &Target) -> (Option<String>, Option<String>) {
    let device = target.disk_dir().join("device");
    let known = |name: &str| read_text(&device.join(name)).filter(|text| !text.is_empty());
    let serial = known("serial").or_else(|| {
        std::fs::read(device.join("vpd_pg80"))
            .ok()
            .and_then(|page| unit_serial(&page))
    });
    (known("model"), serial)
}

/// the serial number in a scsi unit serial number page: a four-byte header (page code 0x80, the
/// length in byte 3), then ascii padded with spaces or nul bytes.
fn unit_serial(page: &[u8]) -> Option<String> {
    let (header, rest) = page.split_at_checked(4)?;
    if header[1] != 0x80 {
        return None;
    }
    let serial = rest.get(..usize::from(header[3]))?;
    let text = std::str::from_utf8(serial).ok()?;
    let text = text.trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    (!text.is_empty() && text.chars().all(|c| c.is_ascii_graphic() || c == ' '))
        .then(|| text.to_owned())
}

/// the controller of an nvme namespace: `nvme0n1` is on `nvme0`, `nvme12n1` on `nvme12`.
fn nvme_controller(disk: &str) -> Option<String> {
    let digits: String = disk
        .strip_prefix("nvme")?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (!digits.is_empty()).then(|| format!("nvme{digits}"))
}

#[cfg(test)]
#[path = "card/tests.rs"]
mod tests;
