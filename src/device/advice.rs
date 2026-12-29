//! the other ways to erase a whole drive, printed next to a device's card and after a device
//! refusal. nothing here is ever run. a command that destroys data is named only by its tool or as
//! a template such as `/dev/<disk>`, without the command color; the real device name appears only
//! in commands that just read, and those are colored for copying.

use super::refusal::PARTITION_NOTE;
use crate::card::layout::{Line, Span, command, glyph, words};
use crate::ui::glyph::Glyph;

/// the system the advice is for: each has its own way to erase the drive it runs from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Linux,
    Mac,
    Windows,
    Other,
}

impl Platform {
    pub(crate) const CURRENT: Self = if cfg!(target_os = "linux") {
        Self::Linux
    } else if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Other
    };
}

/// what a drive's own read-only facts allow the advice to name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Hints {
    /// the nvme controller of the drive, such as `/dev/nvme0`.
    pub(crate) nvme: Option<String>,
    /// a sata drive that reports itself non-rotational, such as `/dev/sdb`.
    pub(crate) sata_ssd: Option<String>,
    /// the target is a partition: what the advice erases is more than the target.
    pub(crate) partition: bool,
}

/// the advice block: a heading at `indent`, one `→` line per way, then what none of them is. the
/// ways come from every target's hints, each named once. with no way to name, there is no block.
pub(crate) fn lines(platform: Platform, hints: &[Hints], indent: usize) -> Vec<Line> {
    let item = indent + 2;
    let mut lines = vec![Line::text(
        indent,
        "to erase a whole disk, check the device name first, then:",
    )];
    if let Some((way, notes)) = platform_way(platform) {
        let mut spans = vec![glyph(Glyph::Action)];
        spans.extend(way);
        lines.push(Line::item(item, spans));
        lines.extend(notes.iter().map(|note| Line::text(item + 2, *note)));
    }
    let mut named: Vec<&str> = Vec::new();
    for controller in hints.iter().filter_map(|hints| hints.nvme.as_deref()) {
        if named.contains(&controller) {
            continue;
        }
        named.push(controller);
        lines.push(Line::item(
            item,
            vec![
                glyph(Glyph::Action),
                words(" nvme ssd: the drive's sanitize or format erases data. this command only checks support:"),
            ],
        ));
        lines.push(Line::item(
            item + 2,
            vec![command(format!("sudo nvme id-ctrl {controller}"))],
        ));
    }
    for disk in hints.iter().filter_map(|hints| hints.sata_ssd.as_deref()) {
        if named.contains(&disk) {
            continue;
        }
        named.push(disk);
        lines.push(Line::item(
            item,
            vec![
                glyph(Glyph::Action),
                words(" sata ssd: ata security erase, following the drive maker's procedure;"),
            ],
        ));
        lines.push(Line::item(
            item + 2,
            vec![
                words("look first: "),
                command(format!("sudo hdparm -I {disk}")),
            ],
        ));
    }
    if lines.len() == 1 {
        return Vec::new();
    }
    // a partition is not what these erase: its whole drive goes, with every other partition.
    lines.push(Line::text(
        indent,
        if hints.iter().any(|hints| hints.partition) {
            "none of these is run from here; each destroys everything on the whole drive, other partitions included, and cannot be undone."
        } else {
            "none of these is run from here; each destroys everything on the whole drive and cannot be undone."
        },
    ));
    lines.push(Line::text(
        indent,
        if platform == Platform::Linux {
            "blkdiscard and trim are not an erase."
        } else {
            "trim is not an erase."
        },
    ));
    lines
}

/// the way that also erases the drive the system runs from, which no erase from inside it can, and
/// the lines under it: where the vendor's way does not apply, and what the vendor itself says it is
/// not.
fn platform_way(platform: Platform) -> Option<(Vec<Span>, &'static [&'static str])> {
    let menu = |steps: &[&str]| {
        let mut spans = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            if index > 0 {
                spans.push(glyph(Glyph::Menu));
            }
            let last = index + 1 == steps.len();
            spans.push(words(if last {
                format!(" {step}")
            } else {
                format!(" {step} ")
            }));
        }
        spans
    };
    match platform {
        Platform::Linux => Some((
            vec![words(
                " nwipe, or boot shredos (it runs nwipe) to erase the system disk",
            )],
            &[],
        )),
        // apple offers erase all content and settings only on apple silicon or the t2 chip, from
        // macos 12; older macs erase from recovery.
        Platform::Mac => Some((
            vec![words(
                " this mac: erase all content and settings (apple silicon or t2, macos 12 or later)",
            )],
            &["older macs: disk utility in macos recovery; external disks: disk utility"],
        )),
        // microsoft's own words on the reset: its erasure is for consumers, and an encrypted
        // drive may ask for its bitlocker recovery key. the reset can include other volumes.
        Platform::Windows => Some((
            menu(&[
                "this pc: settings",
                "system",
                "recovery",
                "reset this pc",
                "remove everything, with clean data",
            ]),
            &[
                "check which drives the reset will erase before you confirm",
                "keep the bitlocker recovery key at hand if the drive is encrypted",
                "microsoft says this does not meet government and industry data erasure standards",
                "a disk windows does not run from: diskpart, list disk, select disk <n>, clean all; it writes zeros over every sector",
            ],
        )),
        Platform::Other => None,
    }
}

/// what `?` and `-v` add on linux: how the drive's own commands work and where they stop. these
/// are templates, never a command to copy.
#[cfg_attr(
    not(any(target_os = "linux", test)),
    allow(dead_code, reason = "only linux shows a device's details")
)]
pub(crate) fn depth_lines(indent: usize, partition: bool) -> Vec<Line> {
    let item = |text: &str| {
        Line::item(
            indent,
            vec![glyph(Glyph::Action), words(format!(" {text}"))],
        )
    };
    let mut lines = Vec::new();
    if partition {
        lines.push(item(&format!(
            "a partition: {PARTITION_NOTE}; never put a partition path into one"
        )));
    }
    lines.extend([
        item(
            "nvme: nvme sanitize /dev/<controller> --sanact=2 asks for a block erase, nvme format /dev/<namespace> --ses=1 for a user-data erase; which ones work and which namespaces they reach depend on the controller, and both can destroy data beyond the target. nvme sanitize-log /dev/<controller> shows how a sanitize went",
        ),
        item(
            "ata: a security erase needs a password set first, and an interruption can leave the drive locked; a frozen drive refuses it until it is power cycled, and hdparm -I shows whether it is frozen. hdparm -N with no value shows a hidden area at the end of the disk that an overwrite of the visible size misses; do not give it a value, which changes the size the drive shows and can lose data",
        ),
        item(
            "a self-encrypting (opal) drive can be reset with the psid printed on its label, which destroys its key and with it everything on the drive; that takes the drive maker's tool, and this tool never runs it",
        ),
        item(
            "luks: cryptsetup luksErase /dev/<luks-volume> removes the keyslots and leaves the data area; access is gone only when no key, header backup or open mapping remains",
        ),
        Line::text(
            indent,
            "no command shown here proves physical erasure: usb bridges, virtual disks and firmware without support may keep it from happening.",
        ),
    ]);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::stream::{ColorChoice, Env, Output};

    fn text(lines: &[Line], unicode: bool, color: bool) -> String {
        let env = Env {
            utf8_locale: unicode,
            windows_terminal: unicode,
            ..Env::default()
        };
        let choice = if color {
            ColorChoice::Always
        } else {
            ColorChoice::Never
        };
        crate::card::render(lines, &Output::decide(choice, &env, unicode, None))
    }

    #[test]
    fn a_linux_hard_disk_gets_nwipe_and_what_is_not_an_erase() {
        let lines = lines(Platform::Linux, &[Hints::default()], 0);
        assert_eq!(
            text(&lines, true, false),
            "to erase a whole disk, check the device name first, then:\n\
             \x20 → nwipe, or boot shredos (it runs nwipe) to erase the system disk\n\
             none of these is run from here; each destroys everything on the whole drive and cannot be undone.\n\
             blkdiscard and trim are not an erase.\n"
        );
    }

    #[test]
    fn nvme_and_sata_ssds_get_their_read_only_look_with_the_real_name() {
        let nvme = Hints {
            nvme: Some("/dev/nvme0".to_owned()),
            ..Hints::default()
        };
        let hints = [
            nvme.clone(),
            Hints {
                sata_ssd: Some("/dev/sdb".to_owned()),
                ..Hints::default()
            },
            // a second namespace of the same controller is named once.
            nvme,
        ];
        let lines = lines(Platform::Linux, &hints, 2);
        assert_eq!(
            text(&lines, false, false),
            "  to erase a whole disk, check the device name first, then:\n\
             \x20   -> nwipe, or boot shredos (it runs nwipe) to erase the system disk\n\
             \x20   -> nvme ssd: the drive's sanitize or format erases data. this command only checks support:\n\
             \x20     sudo nvme id-ctrl /dev/nvme0\n\
             \x20   -> sata ssd: ata security erase, following the drive maker's procedure;\n\
             \x20     look first: sudo hdparm -I /dev/sdb\n\
             \x20 none of these is run from here; each destroys everything on the whole drive and cannot be undone.\n\
             \x20 blkdiscard and trim are not an erase.\n"
        );
    }

    #[test]
    fn only_the_read_only_commands_are_colored() {
        let hints = [Hints {
            nvme: Some("/dev/nvme0".to_owned()),
            sata_ssd: Some("/dev/sda".to_owned()),
            partition: false,
        }];
        let colored = text(&lines(Platform::Linux, &hints, 0), true, true);
        assert!(colored.contains("\x1b[36msudo nvme id-ctrl /dev/nvme0\x1b[0m"));
        assert!(colored.contains("look first: \x1b[36msudo hdparm -I /dev/sda\x1b[0m"));
        assert_eq!(colored.matches("\x1b[36m").count(), 2, "{colored}");
        // the destructive commands are templates in the details, never colored.
        let depth = text(&depth_lines(4, false), true, true);
        assert!(!depth.contains("\x1b[36m"), "{depth}");
        assert!(depth.contains("/dev/<controller>") && depth.contains("/dev/<namespace>"));
        assert!(depth.contains("both can destroy data beyond the target"));
        assert!(depth.contains("header backup"));
        // the read-only looks are named; hdparm -N is warned about when given a value.
        assert!(depth.contains("nvme sanitize-log /dev/<controller> shows how a sanitize went"));
        assert!(depth.contains("hdparm -I shows whether it is frozen"));
        assert!(depth.contains("do not give it a value, which changes the size the drive shows"));
        assert!(depth.contains("psid printed on its label"));
        assert!(!depth.contains("partition"), "{depth}");
    }

    #[test]
    fn a_partition_is_told_that_the_drive_goes_with_its_other_partitions() {
        let hints = [Hints {
            nvme: Some("/dev/nvme0".to_owned()),
            partition: true,
            ..Hints::default()
        }];
        let card = text(&lines(Platform::Linux, &hints, 0), true, false);
        assert!(
            card.contains(
                "\nnone of these is run from here; each destroys everything on the whole drive, other partitions included, and cannot be undone.\n"
            ),
            "{card}"
        );
        let depth = text(&depth_lines(4, true), true, false);
        assert!(
            depth.starts_with(&format!(
                "    → a partition: {PARTITION_NOTE}; never put a partition path into one\n"
            )),
            "{depth}"
        );
    }

    #[test]
    fn mac_and_windows_name_their_own_reset() {
        let mac = text(&lines(Platform::Mac, &[], 0), true, false);
        assert!(mac.contains(
            "  → this mac: erase all content and settings (apple silicon or t2, macos 12 or later)\n\
             \x20   older macs: disk utility in macos recovery; external disks: disk utility\n"
        ));
        assert!(mac.ends_with("trim is not an erase.\n"), "{mac}");
        assert!(!mac.contains("blkdiscard"));
        let windows = lines(Platform::Windows, &[], 0);
        assert!(text(&windows, true, false).contains(
            "  → this pc: settings › system › recovery › reset this pc › remove everything, with clean data\n\
             \x20   check which drives the reset will erase before you confirm\n\
             \x20   keep the bitlocker recovery key at hand if the drive is encrypted\n\
             \x20   microsoft says this does not meet government and industry data erasure standards\n\
             \x20   a disk windows does not run from: diskpart, list disk, select disk <n>, clean all; it writes zeros over every sector\n\
             none of these is run from here; each destroys everything on the whole drive and cannot be undone.\n"
        ));
        assert!(text(&windows, false, false).contains(
            "  -> this pc: settings > system > recovery > reset this pc > remove everything, with clean data\n"
        ));
        // no way of its own and nothing the facts point to: no heading over an empty list.
        assert!(lines(Platform::Other, &[Hints::default()], 0).is_empty());
    }
}
