//! advisory checks on the storage behind a path. warnings never block an erase.

mod compression;
mod crypt;
mod device_path;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) mod facts;
mod flash;
mod fs_name;
#[cfg(target_os = "linux")]
pub(crate) mod fscrypt;
mod layers;
#[cfg(target_os = "linux")]
pub(crate) mod loop_device;
#[cfg(target_os = "linux")]
pub(crate) mod mountinfo;
mod placeholder;
#[cfg(target_os = "linux")]
pub(crate) mod shared;
#[cfg(unix)]
mod space;
pub(crate) mod swap;
mod volume;

use crate::document::Code;

pub(crate) use compression::Compression;
pub(crate) use compression::compressed_in;
#[cfg(target_os = "linux")]
pub(crate) use compression::detect as assessment_compression;
pub(crate) use crypt::Encryption;
#[cfg(target_os = "linux")]
pub(crate) use crypt::detect as assessment_encryption;
#[cfg(target_os = "linux")]
pub(crate) use crypt::encrypted_file;
pub(crate) use device_path::{BadLink, names_device};
pub(crate) use flash::Medium;
#[cfg(target_os = "linux")]
pub(crate) use flash::block_dir;
#[cfg(target_os = "linux")]
pub(crate) use flash::medium as assessment_medium;
#[cfg(target_os = "linux")]
pub(crate) use flash::untrusted_reason as untrusted_medium_reason;
#[cfg(target_os = "linux")]
pub(crate) use fs_name::filesystem_name as assessment_filesystem;
pub(crate) use fs_name::filesystem_name;
pub(crate) use fs_name::opened_filesystem_name;
#[cfg(windows)]
pub(crate) use fs_name::remote_drive;
pub(crate) use layers::Layers;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use layers::LuksContainer;
#[cfg(target_os = "linux")]
pub(crate) use layers::below as layers_below;
pub(crate) use placeholder::{PlaceholderFlags, PlaceholderKind, placeholder_kind, placeholder_of};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use space::free_and_reserved_bytes_of_open;
#[cfg(unix)]
pub use space::{free_bytes_of_open, total_bytes_of_open};
pub(crate) use volume::{Protection, SnapshotKind, VolumeEncryption, VolumeView};

/// filesystems that write to new blocks instead of overwriting in place.
/// refs block cloning makes several files share the same clusters. f2fs, nilfs2 and ubifs are
/// log-structured: they write new data elsewhere. an overlay copies a file up from a lower layer
/// before the first write.
const COPY_ON_WRITE: &[&str] = &[
    "apfs", "btrfs", "zfs", "refs", "bcachefs", "f2fs", "nilfs2", "ubifs", "overlay",
];

/// filesystems that live in ram. there are no disk blocks, but old pages may sit in swap.
const MEMORY: &[&str] = &["tmpfs", "ramfs"];

/// local filesystems: overwriting stays on this machine.
const LOCAL: &[&str] = &[
    "ext2", "ext3", "ext4", "xfs", "jfs", "reiserfs", "squashfs", "iso9660", "cd9660", "cdfs",
    "udf", "vfat", "msdos", "fat", "fat32", "exfat", "ntfs", "ntfs3", "hfs", "hfsplus", "erofs",
    "cramfs", "minix", "ocfs2", "ecryptfs", "ufs",
];

/// network filesystems. overwriting happens on the server, which may keep copies.
const NETWORK: &[&str] = &[
    "nfs",
    "smb",
    "cifs",
    "smb2",
    "smbfs",
    "afpfs",
    "webdav",
    "ceph",
    "glusterfs",
    "9p",
    // a windows drive under wsl: windows writes it, as a server writes a share.
    "drvfs",
    "afs",
    "coda",
    "lustre",
];

/// how a filesystem type is treated. fuse names (`fuse.sshfs`, `fuseblk`, `macfuse`, ...) and
/// unlisted types both end up as `FuseOrUnknown`: they may send writes to a remote server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Local,
    CopyOnWrite,
    Memory,
    Network,
    FuseOrUnknown,
}

pub(crate) fn classify(fs_name: &str) -> Kind {
    if COPY_ON_WRITE.contains(&fs_name) {
        Kind::CopyOnWrite
    } else if LOCAL.contains(&fs_name) {
        Kind::Local
    } else if MEMORY.contains(&fs_name) {
        Kind::Memory
    } else if NETWORK.contains(&fs_name) {
        Kind::Network
    } else {
        Kind::FuseOrUnknown
    }
}

pub(crate) fn assessment_fs_reason(name: &str) -> Option<&'static str> {
    match classify(name) {
        Kind::Local => None,
        Kind::CopyOnWrite if name == "overlay" => Some(
            "overlay filesystem: a write to a file from a lower layer copies it up first, and the lower copy is never overwritten",
        ),
        Kind::CopyOnWrite => Some("copy-on-write or log-structured filesystem may retain old data"),
        Kind::Memory => Some("memory filesystem: old pages may remain in swap"),
        Kind::Network => Some("network filesystem may retain copies on the server"),
        Kind::FuseOrUnknown => Some("filesystem is fuse or unrecognized"),
    }
}

/// why the free space of a filesystem with this refusal code is not filled: the `note:` of the
/// refusal. no flag lifts these: the space belongs to a server or to other users, or is ram.
pub(crate) fn free_space_note(code: Code) -> Option<&'static str> {
    match code {
        Code::NetworkFilesystem | Code::RemoteDrive => {
            Some("its free space belongs to the server and other users")
        }
        Code::MemoryFilesystem => {
            Some("it has no disk blocks to erase, and filling it uses ram and swap")
        }
        Code::FuseFilesystem => Some(
            "the program behind it decides where the data goes, so a fill reaches nothing known",
        ),
        Code::UnknownFilesystem => {
            Some("without the filesystem type nothing tells what a fill would reach")
        }
        _ => None,
    }
}

/// the json code of a refused filesystem kind, `None` when its free space may be filled.
fn free_space_code(kind: Kind, name: &str) -> Option<Code> {
    match kind {
        Kind::Local | Kind::CopyOnWrite => None,
        Kind::Network => Some(Code::NetworkFilesystem),
        Kind::Memory => Some(Code::MemoryFilesystem),
        Kind::FuseOrUnknown if name.starts_with("fuse") => Some(Code::FuseFilesystem),
        Kind::FuseOrUnknown => Some(Code::UnknownFilesystem),
    }
}

/// why filling the filesystem behind this directory is refused: the json code, and what the
/// directory is on, such as `tmpfs` or `a remote drive`.
pub(crate) fn opened_wipe_refusal(file: &std::fs::File, remote: bool) -> Option<(Code, String)> {
    if remote {
        return Some((Code::RemoteDrive, "a remote drive".to_owned()));
    }
    let Some(name) = fs_name::opened_filesystem_name(file) else {
        return Some((
            Code::UnknownFilesystem,
            "a filesystem whose type could not be read".to_owned(),
        ));
    };
    let code = free_space_code(classify(&name), &name)?;
    let on = if code == Code::UnknownFilesystem {
        format!("{name}, a filesystem this tool does not know")
    } else {
        name
    };
    Some((code, on))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_copy_on_write_filesystems() {
        for name in [
            "apfs", "btrfs", "zfs", "refs", "bcachefs", "f2fs", "nilfs2", "overlay",
        ] {
            assert_eq!(classify(name), Kind::CopyOnWrite, "{name}");
        }
    }

    #[test]
    fn classifies_local_filesystems() {
        for name in [
            "ext2", "ext4", "xfs", "vfat", "msdos", "fat32", "exfat", "ntfs", "ntfs3", "hfs",
            "hfsplus", "jfs", "reiserfs", "iso9660", "cd9660", "cdfs", "udf", "squashfs", "erofs",
            "cramfs", "minix", "ocfs2", "ecryptfs", "ufs",
        ] {
            assert_eq!(classify(name), Kind::Local, "{name}");
        }
    }

    #[test]
    fn classifies_memory_filesystems() {
        for name in ["tmpfs", "ramfs"] {
            assert_eq!(classify(name), Kind::Memory, "{name}");
        }
    }

    #[test]
    fn memory_and_overlay_get_their_own_wording() {
        assert!(assessment_fs_reason("ramfs").is_some_and(|r| r.contains("swap")));
        assert!(assessment_fs_reason("overlay").is_some_and(|r| r.contains("copies it up")));
        assert!(
            assessment_fs_reason("f2fs")
                .is_some_and(|r| r.contains("copy-on-write or log-structured"))
        );
    }

    #[test]
    fn wipe_refusals_name_their_reason() {
        assert_eq!(free_space_code(Kind::Local, "ext4"), None);
        assert_eq!(free_space_code(Kind::CopyOnWrite, "btrfs"), None);
        assert_eq!(
            free_space_code(Kind::Memory, "tmpfs"),
            Some(Code::MemoryFilesystem)
        );
        assert_eq!(
            free_space_code(Kind::FuseOrUnknown, "fuse.sshfs"),
            Some(Code::FuseFilesystem)
        );
        assert_eq!(
            free_space_code(Kind::FuseOrUnknown, "weirdfs"),
            Some(Code::UnknownFilesystem)
        );
        for (code, word) in [
            (Code::NetworkFilesystem, "server"),
            (Code::RemoteDrive, "server"),
            (Code::MemoryFilesystem, "ram and swap"),
            (Code::FuseFilesystem, "program behind it"),
            (Code::UnknownFilesystem, "filesystem type"),
        ] {
            assert!(
                free_space_note(code).is_some_and(|note| note.contains(word)),
                "{code:?}"
            );
        }
        assert_eq!(free_space_note(Code::Io), None);
    }

    #[test]
    fn classifies_network_filesystems() {
        for name in [
            "nfs",
            "smb",
            "cifs",
            "smb2",
            "smbfs",
            "afpfs",
            "webdav",
            "ceph",
            "glusterfs",
            "9p",
            "drvfs",
            "afs",
            "coda",
            "lustre",
        ] {
            assert_eq!(classify(name), Kind::Network, "{name}");
        }
    }

    #[test]
    fn classifies_fuse_as_fuse_or_unknown() {
        for name in [
            "fuse",
            "fuse.sshfs",
            "fuse.rclone",
            "fuseblk",
            "macfuse",
            "osxfuse",
        ] {
            assert_eq!(classify(name), Kind::FuseOrUnknown, "{name}");
        }
    }

    #[test]
    fn classifies_unlisted_filesystems_as_unknown() {
        for name in ["", "weirdfs", "unknown"] {
            assert_eq!(classify(name), Kind::FuseOrUnknown, "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_device_filesystem_is_refused_for_a_wipe() {
        // /dev is tmpfs-like or devfs: never a filesystem this module lists as safe to fill.
        let dev_null = std::fs::File::open("/dev/null").unwrap();
        assert!(opened_wipe_refusal(&dev_null, false).is_some());
    }
}
