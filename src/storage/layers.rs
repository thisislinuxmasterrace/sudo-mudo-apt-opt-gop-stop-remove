//! the block layers below a linux filesystem, read from sysfs: lvm and other device-mapper targets,
//! loop devices and encrypting mappings. `queue/rotational` is followed down through every layer, so
//! an lvm volume with a snapshot or a thin pool reports the disk below it; only this walk shows that
//! the overwrite passes through a layer that may not write in place. other systems have no walk and
//! leave the layers unknown.

#[cfg(target_os = "linux")]
use std::path::Path;

#[cfg(target_os = "linux")]
use crate::device::linux::topology::{MapperKind, mapper_kind};

/// what the walk found below one filesystem. a layer anywhere in the stack counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Layers {
    /// an lvm logical volume (dm uuid `LVM-`).
    pub(crate) lvm: bool,
    /// a device-mapper target that is neither lvm nor encrypting (verity, integrity, multipath,
    /// raw dm tables), or a loop device.
    pub(crate) other: bool,
    /// an encrypting dm-crypt mapping.
    pub(crate) crypt: bool,
    /// an encrypting mapping with a luks header (dm uuid `CRYPT-LUKS`).
    pub(crate) luks: bool,
    /// a luks mapping over a loop device: the data sits in a container file.
    pub(crate) luks_container: bool,
    /// what names that container. `None` without one, and when the stack holds more than one, so
    /// the key facts never name the wrong file; for the same reason its file is named only when
    /// the luks mapping sits right on one loop device.
    pub(crate) container: Option<LuksContainer>,
    /// the one disk at the bottom of the stack, by its kernel name (`sda`, `nvme0n1`); `None` when
    /// the stack spans several disks.
    pub(crate) disk: Option<String>,
}

/// a luks mapping over a loop device, as sysfs names it. each part is `None` when it cannot be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LuksContainer {
    /// the device-mapper name, opened as `/dev/mapper/<name>`.
    pub(crate) mapping: Option<String>,
    /// 1 or 2, from the dm uuid (`CRYPT-LUKS2-...`).
    pub(crate) version: Option<u8>,
    /// the loop device's backing file: the container itself. `None` also when the mapping sits on
    /// raid, lvm or several devices over loop devices: then no one file holds the container.
    pub(crate) file: Option<std::path::PathBuf>,
}

/// the layers below the block device at `block_dir` (`/sys/dev/block/major:minor`). `None` when a
/// part of the stack cannot be read or it is too deep to follow: a hidden layer is never assumed
/// absent.
#[cfg(target_os = "linux")]
pub(crate) fn below(block_dir: &Path) -> Option<Layers> {
    let mut layers = Layers::default();
    let mut found = Found::default();
    walk(block_dir, 0, &mut layers, &mut found)?;
    found.disks.sort();
    found.disks.dedup();
    layers.disk = match found.disks.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    };
    if let [one] = found.containers.as_slice() {
        layers.container = Some(one.clone());
    }
    Some(layers)
}

/// the disks at the bottom of the stack and the luks containers in it.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Found {
    disks: Vec<String>,
    containers: Vec<LuksContainer>,
}

/// what one device of the stack tells the device above it.
#[cfg(target_os = "linux")]
struct Below {
    /// the sysfs directory of the loop device this device is. a partition of a partitioned loop
    /// device counts as that loop device.
    own_loop: Option<std::path::PathBuf>,
    /// this device or one below it is a loop device.
    any_loop: bool,
}

/// adds what `block_dir` and the devices below it are to `layers` and `found`.
#[cfg(target_os = "linux")]
fn walk(block_dir: &Path, depth: u32, layers: &mut Layers, found: &mut Found) -> Option<Below> {
    if depth > 8 {
        return None;
    }
    let dir = std::fs::canonicalize(block_dir).ok()?;
    let name = dir.file_name()?.to_str()?.to_owned();
    let loop_dir = if dir.join("loop").exists() {
        Some(dir.clone())
    } else {
        dir.join("partition")
            .exists()
            .then(|| dir.parent().filter(|parent| parent.join("loop").exists()))
            .flatten()
            .map(Path::to_path_buf)
    };
    let uuid = dir
        .join("dm")
        .exists()
        .then(|| std::fs::read_to_string(dir.join("dm").join("uuid")).ok())
        .map(|uuid| uuid.map(|text| text.trim().to_owned()));
    let slaves = match std::fs::read_dir(dir.join("slaves")) {
        Ok(slaves) => Some(slaves),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    let mut loop_below = false;
    // the loop device of each direct slave, so a container is named only from a mapping right on
    // one loop device.
    let mut direct = Vec::new();
    for slave in slaves.into_iter().flatten() {
        let below = walk(&slave.ok()?.path(), depth + 1, layers, found)?;
        loop_below |= below.any_loop;
        direct.push(below.own_loop);
    }
    let leaf = direct.is_empty();
    match uuid {
        Some(uuid) => {
            let encrypting = uuid
                .as_deref()
                .is_some_and(super::crypt::is_encrypting_uuid);
            match mapper_kind(uuid.as_deref()) {
                MapperKind::Lvm => layers.lvm = true,
                MapperKind::Crypt if encrypting => {
                    layers.crypt = true;
                    if let Some(version) = uuid.as_deref().and_then(luks_version) {
                        layers.luks = true;
                        if loop_below {
                            layers.luks_container = true;
                            found.containers.push(LuksContainer {
                                mapping: std::fs::read_to_string(dir.join("dm").join("name"))
                                    .ok()
                                    .map(|name| name.trim_end_matches('\n').to_owned())
                                    .filter(|name| !name.is_empty() && !name.contains('/')),
                                version,
                                file: match direct.as_slice() {
                                    [Some(loop_dir)] => super::loop_device::backing_file(loop_dir),
                                    _ => None,
                                },
                            });
                        }
                    }
                }
                MapperKind::Crypt | MapperKind::Other | MapperKind::Unknown => layers.other = true,
            }
        }
        None if loop_dir.is_some() => layers.other = true,
        None if leaf => found.disks.push(disk_name(&dir, name)),
        None => {}
    }
    Some(Below {
        any_loop: loop_below || loop_dir.is_some(),
        own_loop: loop_dir,
    })
}

/// `Some(version)` for the dm uuid of a luks mapping, `Some(None)` when its version is not one
/// of the known two, `None` for any other mapping.
#[cfg(target_os = "linux")]
fn luks_version(uuid: &str) -> Option<Option<u8>> {
    let rest = uuid.strip_prefix("CRYPT-LUKS")?;
    Some(match rest.split('-').next() {
        Some("1") => Some(1),
        Some("2") => Some(2),
        _ => None,
    })
}

/// a partition is named by the disk that holds it.
#[cfg(target_os = "linux")]
fn disk_name(dir: &Path, name: String) -> String {
    if dir.join("partition").exists()
        && let Some(disk) = dir
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
    {
        return disk.to_owned();
    }
    name
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn device(root: &Path, name: &str) -> PathBuf {
        let dir = root.join(name);
        fs::create_dir_all(dir.join("queue")).unwrap();
        dir
    }

    fn mapping(root: &Path, name: &str, uuid: &str, slaves: &[&Path]) -> PathBuf {
        let dir = device(root, name);
        fs::create_dir_all(dir.join("dm")).unwrap();
        fs::write(dir.join("dm").join("uuid"), format!("{uuid}\n")).unwrap();
        fs::create_dir_all(dir.join("slaves")).unwrap();
        for slave in slaves {
            std::os::unix::fs::symlink(slave, dir.join("slaves").join(slave.file_name().unwrap()))
                .unwrap();
        }
        dir
    }

    fn partition(root: &Path, disk: &str, name: &str) -> PathBuf {
        let dir = device(&device(root, disk), name);
        fs::write(dir.join("partition"), "1\n").unwrap();
        dir
    }

    #[test]
    fn a_plain_partition_has_no_layers_and_names_its_disk() {
        let root = tempfile::tempdir().unwrap();
        let sda2 = partition(root.path(), "sda", "sda2");
        assert_eq!(
            below(&sda2),
            Some(Layers {
                disk: Some("sda".to_owned()),
                ..Layers::default()
            })
        );
        let whole = device(root.path(), "nvme0n1");
        assert_eq!(below(&whole).unwrap().disk.as_deref(), Some("nvme0n1"));
    }

    #[test]
    fn lvm_over_luks_reports_both_and_the_disk() {
        let root = tempfile::tempdir().unwrap();
        let sda2 = partition(root.path(), "sda", "sda2");
        let crypt = mapping(root.path(), "dm-0", "CRYPT-LUKS2-abc-root", &[&sda2]);
        let lv = mapping(root.path(), "dm-1", "LVM-xyz", &[&crypt]);
        let layers = below(&lv).unwrap();
        assert!(layers.lvm && layers.crypt && layers.luks);
        assert!(!layers.other && !layers.luks_container);
        assert_eq!(layers.disk.as_deref(), Some("sda"));
    }

    #[test]
    fn plain_dm_crypt_is_not_luks_and_verity_is_another_layer() {
        let root = tempfile::tempdir().unwrap();
        let sdb = device(root.path(), "sdb");
        let plain = mapping(root.path(), "dm-0", "CRYPT-PLAIN-name", &[&sdb]);
        let layers = below(&plain).unwrap();
        assert!(layers.crypt && !layers.luks && !layers.lvm && !layers.other);
        for (name, uuid) in [
            ("dm-1", "CRYPT-VERITY-abc-name"),
            ("dm-2", "CRYPT-INTEGRITY-abc-name"),
            ("dm-3", "mpath-3600"),
            ("dm-4", ""),
        ] {
            let layers = below(&mapping(root.path(), name, uuid, &[&sdb])).unwrap();
            assert!(layers.other && !layers.crypt && !layers.lvm, "{uuid}");
        }
    }

    fn loop_device(root: &Path, name: &str, backing: &[u8]) -> PathBuf {
        let lo = device(root, name);
        fs::create_dir_all(lo.join("loop")).unwrap();
        fs::write(lo.join("loop").join("backing_file"), backing).unwrap();
        lo
    }

    #[test]
    fn luks_over_a_loop_device_is_a_container() {
        let root = tempfile::tempdir().unwrap();
        let lo = loop_device(root.path(), "loop0", b"/home/ann/vault.img\n");
        let crypt = mapping(root.path(), "dm-0", "CRYPT-LUKS2-abc-vault", &[&lo]);
        fs::write(crypt.join("dm").join("name"), "vault\n").unwrap();
        let layers = below(&crypt).unwrap();
        assert!(layers.luks && layers.luks_container && layers.other);
        assert_eq!(layers.disk, None);
        assert_eq!(
            layers.container,
            Some(LuksContainer {
                mapping: Some("vault".to_owned()),
                version: Some(2),
                file: Some(PathBuf::from("/home/ann/vault.img")),
            })
        );
        // a bare loop device is a layer of its own.
        let bare = below(&lo).unwrap();
        assert!(bare.other && !bare.luks_container && bare.container.is_none());
    }

    #[test]
    fn a_container_keeps_what_can_be_read_and_lvm_above_it_still_finds_it() {
        let root = tempfile::tempdir().unwrap();
        let lo = device(root.path(), "loop1");
        fs::create_dir_all(lo.join("loop")).unwrap();
        let crypt = mapping(root.path(), "dm-0", "CRYPT-LUKS1-abc-old", &[&lo]);
        let lv = mapping(root.path(), "dm-1", "LVM-xyz", &[&crypt]);
        let layers = below(&lv).unwrap();
        assert!(layers.lvm && layers.luks_container);
        assert_eq!(
            layers.container,
            Some(LuksContainer {
                mapping: None,
                version: Some(1),
                file: None,
            })
        );
    }

    #[test]
    fn a_partition_of_a_loop_device_is_that_loop_device() {
        let root = tempfile::tempdir().unwrap();
        let lo = loop_device(root.path(), "loop2", b"/srv/disk.img\n");
        let part = device(&lo, "loop2p1");
        fs::write(part.join("partition"), "1\n").unwrap();
        let crypt = mapping(root.path(), "dm-0", "CRYPT-LUKS2-abc-data", &[&part]);
        let layers = below(&crypt).unwrap();
        assert!(layers.luks_container && layers.other);
        assert_eq!(
            layers.container.and_then(|container| container.file),
            Some(PathBuf::from("/srv/disk.img"))
        );
    }

    #[test]
    fn luks_over_raid_or_lvm_on_loop_devices_names_no_file() {
        let root = tempfile::tempdir().unwrap();
        let a = loop_device(root.path(), "loop0", b"/a.img\n");
        let b = loop_device(root.path(), "loop1", b"/b.img\n");
        let md = device(root.path(), "md0");
        fs::create_dir_all(md.join("slaves")).unwrap();
        for lo in [&a, &b] {
            std::os::unix::fs::symlink(lo, md.join("slaves").join(lo.file_name().unwrap()))
                .unwrap();
        }
        let crypt = mapping(root.path(), "dm-0", "CRYPT-LUKS2-abc-raid", &[&md]);
        fs::write(crypt.join("dm").join("name"), "raid\n").unwrap();
        let layers = below(&crypt).unwrap();
        assert!(layers.luks_container);
        assert_eq!(
            layers.container,
            Some(LuksContainer {
                mapping: Some("raid".to_owned()),
                version: Some(2),
                file: None,
            })
        );

        // a mapping on two loop devices at once, and one on an lv whose one pv is a loop device.
        let striped = mapping(root.path(), "dm-1", "CRYPT-LUKS2-def-two", &[&a, &b]);
        let layers = below(&striped).unwrap();
        assert_eq!(layers.container.and_then(|container| container.file), None);
        let lv = mapping(root.path(), "dm-2", "LVM-xyz", &[&a]);
        let crypt = mapping(root.path(), "dm-3", "CRYPT-LUKS2-ghi-lv", &[&lv]);
        let layers = below(&crypt).unwrap();
        assert!(layers.luks_container && layers.lvm);
        assert_eq!(layers.container.and_then(|container| container.file), None);
    }

    #[test]
    fn plain_dm_crypt_over_a_loop_or_two_containers_name_no_container() {
        let root = tempfile::tempdir().unwrap();
        let lo = loop_device(root.path(), "loop0", b"/a.img\n");
        let plain = mapping(root.path(), "dm-0", "CRYPT-PLAIN-p", &[&lo]);
        let layers = below(&plain).unwrap();
        assert!(layers.crypt && !layers.luks_container && layers.container.is_none());

        let outer = mapping(root.path(), "dm-1", "CRYPT-LUKS2-abc-outer", &[&lo]);
        let inner_lo = loop_device(root.path(), "loop1", b"/b.img\n");
        let inner = mapping(root.path(), "dm-2", "CRYPT-LUKS2-def-inner", &[&inner_lo]);
        let both = mapping(root.path(), "md0", "", &[&outer, &inner]);
        let layers = below(&both).unwrap();
        assert!(layers.luks_container);
        assert_eq!(layers.container, None);
    }

    #[test]
    fn luks_versions_come_from_the_uuid() {
        assert_eq!(luks_version("CRYPT-LUKS2-abc-name"), Some(Some(2)));
        assert_eq!(luks_version("CRYPT-LUKS1-abc-name"), Some(Some(1)));
        assert_eq!(luks_version("CRYPT-LUKS3-abc-name"), Some(None));
        assert_eq!(luks_version("CRYPT-PLAIN-name"), None);
        assert_eq!(luks_version("LVM-xyz"), None);
    }

    #[test]
    fn several_disks_name_none_and_unreadable_stacks_are_unknown() {
        let root = tempfile::tempdir().unwrap();
        let (sda, sdb) = (device(root.path(), "sda"), device(root.path(), "sdb"));
        let md = device(root.path(), "md0");
        fs::create_dir_all(md.join("slaves")).unwrap();
        for disk in [&sda, &sdb] {
            std::os::unix::fs::symlink(disk, md.join("slaves").join(disk.file_name().unwrap()))
                .unwrap();
        }
        let layers = below(&md).unwrap();
        assert_eq!(layers.disk, None);
        assert!(!layers.lvm && !layers.other);
        assert_eq!(below(&root.path().join("missing")), None);
        let cycle = root.path().join("a");
        fs::create_dir_all(cycle.join("slaves")).unwrap();
        std::os::unix::fs::symlink(&cycle, cycle.join("slaves").join("a")).unwrap();
        assert_eq!(below(&cycle), None);
    }
}
