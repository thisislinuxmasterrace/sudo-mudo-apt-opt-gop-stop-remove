use std::fs::{self, File};
use std::path::Path;

use nix::fcntl::{OFlag, open};
use nix::sys::stat::Mode;

use crate::device::linux::topology::{DeviceNumber, NodeId, Topology};
use crate::storage::mountinfo;

use super::cache::Cache;
use super::{Evidence, Source, VolumeFacts, VolumeId};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MountDiscard {
    Enabled,
    Sync,
    Async,
    Disabled,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct DiscardFacts {
    pub(crate) mount_option: Evidence<MountDiscard>,
    pub(crate) stack: Option<DiscardStack>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DiscardStack {
    /// a zero limit is an explicit observation from that queue. missing limits stay unknown.
    pub(crate) queues: Vec<(DeviceNumber, Evidence<u64>)>,
    /// whether the snapshot and every observed queue supplied data.
    pub(crate) complete: bool,
}

pub(super) fn volume_at(path: &Path) -> Option<VolumeFacts> {
    let flags = OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let file = File::from(open(path, flags, Mode::empty()).ok()?);
    if file.metadata().ok()?.is_symlink() {
        return None;
    }
    volume_of_open_directory(&file)
}

/// the discard stack of each mount, read once per run. the card reads the volume of every
/// command-line target, and the topology rereads sysfs and may start `zpool status`.
static PROBES: Cache<(u64, mountinfo::Entry), Option<DiscardStack>, ()> = Cache::new();

pub(super) fn volume_of_open_directory(file: &File) -> Option<VolumeFacts> {
    let mountinfo::Report { id, mount, table } = mountinfo::for_report(file)?;
    let (stack, _) =
        PROBES.get_or_probe((id, mount.clone()), false, || probe(&mount, &table), || ());
    Some(VolumeFacts {
        volume: Some(VolumeId::LinuxMount {
            id,
            point: mount.point,
        }),
        discard: DiscardFacts {
            mount_option: discard_option(&mount.options),
            stack,
        },
        ..VolumeFacts::default()
    })
}

fn probe(mount: &mountinfo::Entry, table: &[u8]) -> Option<DiscardStack> {
    Topology::from_mount(mount, table)
        .ok()
        .map(|(topology, source)| discard_stack(&topology, &source))
}

fn discard_stack(topology: &Topology, source: &NodeId) -> DiscardStack {
    let queues: Vec<_> = topology
        .backing_devices(source)
        .into_iter()
        .map(|id| (id, read_queue(Path::new("/sys"), id)))
        .collect();
    let complete = topology.gaps.is_empty()
        && !queues.is_empty()
        && queues
            .iter()
            .all(|(_, evidence)| *evidence != Evidence::Unknown);
    DiscardStack { queues, complete }
}

fn discard_option(options: &str) -> Evidence<MountDiscard> {
    let mut found = None;
    for option in options.split(',') {
        let value = match option {
            "discard" => MountDiscard::Enabled,
            "discard=sync" => MountDiscard::Sync,
            "discard=async" => MountDiscard::Async,
            "nodiscard" => MountDiscard::Disabled,
            _ => continue,
        };
        if found.is_some_and(|other| other != value) {
            return Evidence::Unknown;
        }
        found = Some(value);
    }
    found.map_or(Evidence::Unknown, |value| {
        Evidence::reported(value, Source::MountInfoDiscard)
    })
}

fn read_queue(sys: &Path, id: DeviceNumber) -> Evidence<u64> {
    let path = sys.join(format!(
        "dev/block/{}:{}/queue/discard_max_bytes",
        id.major, id.minor
    ));
    fs::read_to_string(path)
        .ok()
        .and_then(|text| parse_limit(&text))
        .map_or(Evidence::Unknown, |bytes| {
            Evidence::reported(bytes, Source::LinuxDiscardQueue)
        })
}

fn parse_limit(text: &str) -> Option<u64> {
    let text = text.trim_ascii();
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discard_options_need_an_explicit_unambiguous_value() {
        for (option, expected) in [
            ("rw,discard", MountDiscard::Enabled),
            ("discard=sync", MountDiscard::Sync),
            ("discard=async,relatime", MountDiscard::Async),
            ("rw,nodiscard", MountDiscard::Disabled),
        ] {
            assert_eq!(
                discard_option(option),
                Evidence::reported(expected, Source::MountInfoDiscard)
            );
        }
        for option in [
            "rw",
            "rw,discard=other",
            "rw,discard,nodiscard",
            "discard=sync,discard=async",
        ] {
            assert_eq!(discard_option(option), Evidence::Unknown, "{option}");
        }
    }

    #[test]
    fn queue_values_distinguish_zero_from_unavailable_or_invalid() {
        let sys = tempfile::tempdir().unwrap();
        let id = DeviceNumber {
            major: 8,
            minor: 12,
        };
        let queue = sys.path().join("dev/block/8:12/queue");
        fs::create_dir_all(&queue).unwrap();
        let file = queue.join("discard_max_bytes");
        assert_eq!(read_queue(sys.path(), id), Evidence::Unknown);
        for value in [0, 4096, u64::MAX] {
            fs::write(&file, format!("{value}\n")).unwrap();
            assert_eq!(
                read_queue(sys.path(), id),
                Evidence::reported(value, Source::LinuxDiscardQueue)
            );
        }
        for bad in ["", "-1", "+2", "18446744073709551616", "2M"] {
            assert_eq!(parse_limit(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_discard_report_does_not_follow_a_replaced_target() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        assert!(volume_at(&link).is_none());
    }

    #[test]
    fn native_mount_evidence_stays_with_the_selected_filesystem() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let file = File::open(path).unwrap();
        let table = mountinfo::read_table().unwrap();
        let mount = mountinfo::entry_for_file(&table, &file).unwrap();
        let facts = volume_at(path).unwrap();
        let id = crate::erase::mount_id(&file).unwrap().unwrap();
        assert_eq!(
            facts.volume,
            Some(VolumeId::LinuxMount {
                id,
                point: mount.point
            })
        );
        assert_eq!(facts.discard.mount_option, discard_option(&mount.options));
        if let Some(stack) = &facts.discard.stack {
            assert!(!stack.complete || !stack.queues.is_empty());
            for (id, fact) in &stack.queues {
                assert_eq!(*fact, read_queue(Path::new("/sys"), *id));
            }
        }
        println!("{facts:?}");
    }

    #[test]
    fn two_targets_on_one_mount_build_the_discard_stack_once() {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("first"), dir.path().join("second"));
        fs::write(&first, b"a").unwrap();
        fs::create_dir(&second).unwrap();
        let table = mountinfo::read_table().unwrap();
        let file = File::open(dir.path()).unwrap();
        let mount = mountinfo::entry_for_file(&table, &file).unwrap();
        let id = crate::erase::mount_id(&file).unwrap().unwrap();
        let facts = volume_at(&first).unwrap();
        assert_eq!(volume_at(&second), Some(facts.clone()));
        assert_eq!(volume_at(dir.path()), Some(facts));
        // other tests may read the same mount, but each mount is probed at most once per run.
        assert_eq!(PROBES.probes(&(id, mount)), (1, 0));
    }
}
