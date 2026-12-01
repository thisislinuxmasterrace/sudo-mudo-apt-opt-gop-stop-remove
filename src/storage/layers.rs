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
    /// the one disk at the bottom of the stack, by its kernel name (`sda`, `nvme0n1`); `None` when
    /// the stack spans several disks.
    pub(crate) disk: Option<String>,
}

/// the layers below the block device at `block_dir` (`/sys/dev/block/major:minor`). `None` when a
/// part of the stack cannot be read or it is too deep to follow: a hidden layer is never assumed
/// absent.
#[cfg(target_os = "linux")]
pub(crate) fn below(block_dir: &Path) -> Option<Layers> {
    let mut layers = Layers::default();
    let mut disks = Vec::new();
    walk(block_dir, 0, &mut layers, &mut disks)?;
    disks.sort();
    disks.dedup();
    layers.disk = match disks.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    };
    Some(layers)
}

/// adds what `block_dir` and the devices below it are, and returns whether a loop device is
/// among them.
#[cfg(target_os = "linux")]
fn walk(
    block_dir: &Path,
    depth: u32,
    layers: &mut Layers,
    disks: &mut Vec<String>,
) -> Option<bool> {
    if depth > 8 {
        return None;
    }
    let dir = std::fs::canonicalize(block_dir).ok()?;
    let name = dir.file_name()?.to_str()?.to_owned();
    let is_loop = dir.join("loop").exists();
    let uuid = dir
        .join("dm")
        .exists()
        .then(|| std::fs::read_to_string(dir.join("dm").join("uuid")).ok())
        .map(|uuid| uuid.map(|text| text.trim().to_owned()));
    let mut loop_below = false;
    let slaves = match std::fs::read_dir(dir.join("slaves")) {
        Ok(slaves) => Some(slaves),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    let mut leaf = true;
    for slave in slaves.into_iter().flatten() {
        leaf = false;
        loop_below |= walk(&slave.ok()?.path(), depth + 1, layers, disks)?;
    }
    match uuid {
        Some(uuid) => {
            let encrypting = uuid
                .as_deref()
                .is_some_and(super::crypt::is_encrypting_uuid);
            match mapper_kind(uuid.as_deref()) {
                MapperKind::Lvm => layers.lvm = true,
                MapperKind::Crypt if encrypting => {
                    layers.crypt = true;
                    if uuid
                        .as_deref()
                        .is_some_and(|uuid| uuid.starts_with("CRYPT-LUKS"))
                    {
                        layers.luks = true;
                        layers.luks_container |= loop_below;
                    }
                }
                MapperKind::Crypt | MapperKind::Other | MapperKind::Unknown => layers.other = true,
            }
        }
        None if is_loop => layers.other = true,
        None if leaf => disks.push(disk_name(&dir, name)),
        None => {}
    }
    Some(loop_below || is_loop)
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

    #[test]
    fn luks_over_a_loop_device_is_a_container() {
        let root = tempfile::tempdir().unwrap();
        let lo = device(root.path(), "loop0");
        fs::create_dir_all(lo.join("loop")).unwrap();
        let crypt = mapping(root.path(), "dm-0", "CRYPT-LUKS2-abc-vault", &[&lo]);
        let layers = below(&crypt).unwrap();
        assert!(layers.luks && layers.luks_container && layers.other);
        assert_eq!(layers.disk, None);
        // a bare loop device is a layer of its own.
        assert!(below(&lo).unwrap().other);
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
