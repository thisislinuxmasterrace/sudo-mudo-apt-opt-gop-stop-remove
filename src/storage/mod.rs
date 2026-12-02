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
#[cfg(unix)]
mod space;
mod volume;

use std::path::{Path, PathBuf};

use crate::document::Code;

pub(crate) use compression::Compression;
pub(crate) use compression::compressed_in;
#[cfg(target_os = "linux")]
pub(crate) use compression::detect as assessment_compression;
pub(crate) use crypt::Encryption;
#[cfg(target_os = "linux")]
pub(crate) use crypt::detect as assessment_encryption;
#[cfg(target_os = "linux")]
pub(crate) use crypt::detect_for_mount as encryption_for_mount;
#[cfg(target_os = "linux")]
pub(crate) use crypt::encrypted_file;
pub(crate) use device_path::{BadLink, names_device};
pub(crate) use flash::Medium;
#[cfg(target_os = "linux")]
pub(crate) use flash::block_dir;
use flash::is_flash;
#[cfg(target_os = "linux")]
pub(crate) use flash::medium as assessment_medium;
#[cfg(target_os = "linux")]
pub(crate) use flash::medium_for_mount;
#[cfg(target_os = "linux")]
pub(crate) use flash::untrusted_reason as untrusted_medium_reason;
#[cfg(target_os = "linux")]
pub(crate) use fs_name::filesystem_name as assessment_filesystem;
pub(crate) use fs_name::filesystem_name;
pub(crate) use fs_name::opened_filesystem_name;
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

/// warnings for every path that lives on a copy-on-write, network, fuse or unrecognized filesystem.
/// one line per distinct warning: many targets on one disk would otherwise repeat the same line, so
/// a line names its first path and counts the others.
pub fn warnings(paths: &[PathBuf]) -> Vec<String> {
    let mut grouped: Vec<(String, &Path, usize)> = Vec::new();
    for path in paths {
        for message in path_warnings(path) {
            match grouped.iter_mut().find(|(seen, ..)| *seen == message) {
                Some((_, _, count)) => *count += 1,
                None => grouped.push((message, path, 1)),
            }
        }
    }
    grouped
        .into_iter()
        .map(|(message, first, count)| grouped_line(first, count - 1, &message))
        .collect()
}

/// `<first>[ and N more paths]: <message>`, the shape of every grouped path warning.
fn grouped_line(first: &Path, more: usize, message: &str) -> String {
    let first = crate::ui::shown(first);
    match more {
        0 => format!("{first}: {message}"),
        1 => format!("{first} and 1 more path: {message}"),
        more => format!("{first} and {more} more paths: {message}"),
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

/// the warnings for one path, without the path.
fn path_warnings(path: &Path) -> Vec<String> {
    let mut found = Vec::new();
    // a link is erased as a link: the storage that matters is the one that holds the link itself.
    let holder = holder_of(path);
    let holder = holder.as_path();
    match filesystem_name(holder) {
        Some(name) => found.extend(fs_warning(&name)),
        None => found.push(UNREADABLE.to_owned()),
    }
    if is_flash(holder) {
        found.push(
            "on a flash (non-rotational) device, the device may keep old data in blocks it remapped"
                .to_owned(),
        );
    }
    if remote_drive(holder) {
        found.push(
            "remote drive, overwriting happens on the server, which may keep copies".to_owned(),
        );
    }
    found
}

/// the path whose storage is described for `path`: the directory that holds a symbolic link, because
/// erasing a link never touches its target (and a dangling target has no filesystem to read).
fn holder_of(path: &Path) -> PathBuf {
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        };
    }
    path.to_path_buf()
}

/// the type of a path could not be read: statfs failed, or a fuse mount had no mountinfo entry.
const UNREADABLE: &str = "could not read the filesystem type, it may be a remote one";

fn fs_warning(fs_name: &str) -> Option<String> {
    let message = match classify(fs_name) {
        Kind::Local => return None,
        Kind::CopyOnWrite if fs_name == "overlay" => "overlay filesystem: a write to a file from a lower layer copies it up first, and the lower copy is never overwritten".to_owned(),
        Kind::CopyOnWrite => {
            format!("{fs_name} is copy-on-write or log-structured, old data may survive overwriting")
        }
        Kind::Memory => format!(
            "{fs_name} is a memory filesystem, old pages may remain in swap"
        ),
        Kind::Network => format!(
            "{fs_name} is a network filesystem, overwriting happens on the server, which may keep copies"
        ),
        Kind::FuseOrUnknown => format!(
            "{fs_name} is a fuse or unrecognized filesystem, overwriting may happen on a remote server"
        ),
    };
    Some(message)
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
        assert!(fs_warning("tmpfs").is_some_and(|w| w.contains("old pages may remain in swap")));
        assert!(
            fs_warning("overlay").is_some_and(|w| w.contains("lower copy is never overwritten"))
        );
        assert!(assessment_fs_reason("ramfs").is_some_and(|r| r.contains("swap")));
        assert!(assessment_fs_reason("overlay").is_some_and(|r| r.contains("copies it up")));
        assert!(
            assessment_fs_reason("f2fs")
                .is_some_and(|r| r.contains("copy-on-write or log-structured"))
        );
        assert!(
            fs_warning("nilfs2").is_some_and(|w| w.contains("copy-on-write or log-structured"))
        );
    }

    #[test]
    fn paths_with_the_same_warning_share_one_line() {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..3).map(|n| dir.path().join(n.to_string())).collect();
        for path in &paths {
            std::fs::write(path, b"x").unwrap();
        }

        let one = warnings(&paths[..1]);
        let all = warnings(&paths);

        // whatever the temp directory's storage is, three files on it get the same lines.
        assert_eq!(one.len(), all.len());
        let first = crate::ui::shown(&paths[0]);
        for (single, grouped) in one.iter().zip(&all) {
            let message = single.strip_prefix(&format!("{first}: ")).unwrap();
            assert_eq!(*grouped, format!("{first} and 2 more paths: {message}"));
        }
        if let Some(line) = warnings(&paths[..2]).first() {
            assert!(
                line.starts_with(&format!("{first} and 1 more path: ")),
                "{line}"
            );
        }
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

    #[cfg(unix)]
    #[test]
    fn a_link_is_described_by_its_directory_and_a_dangling_one_is_readable() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink("/nonexistent/target", &link).unwrap();

        assert_eq!(holder_of(&link), dir.path());
        assert!(
            warnings(&[link])
                .iter()
                .all(|w| !w.contains("could not read the filesystem type"))
        );
        assert_eq!(holder_of(Path::new("plain")), Path::new("plain"));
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

    #[test]
    fn warns_about_network_and_fuse_but_not_local() {
        assert!(fs_warning("ceph").is_some_and(|w| w.contains("is a network filesystem")));
        assert!(
            fs_warning("fuse.sshfs")
                .is_some_and(|w| w.contains("is a fuse or unrecognized filesystem"))
        );
        assert!(fs_warning("btrfs").is_some_and(|w| w.contains("copy-on-write")));
        assert!(fs_warning("ext4").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_device_filesystem_is_refused_for_a_wipe() {
        // /dev is tmpfs-like or devfs: never a filesystem this module lists as safe to fill.
        let dev_null = std::fs::File::open("/dev/null").unwrap();
        assert!(opened_wipe_refusal(&dev_null, false).is_some());
    }
}
