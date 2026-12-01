//! the fscrypt key behind a linux directory: its policy through `FS_IOC_GET_ENCRYPTION_POLICY_EX`,
//! the folder that shares it, and whether the kernel holds its key through
//! `FS_IOC_GET_ENCRYPTION_KEY_STATUS`. both ioctls only read, need no privilege and work on a
//! locked directory; directories are opened read-only and no file contents are opened. a
//! filesystem without fscrypt support answers `ENOTTY` or `EOPNOTSUPP`, which reports nothing.

use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use nix::fcntl::{OFlag, open};
use nix::sys::ioctl::ioctl_num_type;
use nix::sys::stat::Mode;

/// how many ancestors the walk up looks at.
const MAX_DEPTH: usize = 64;

/// `_IOWR('f', 22, __u8[9])`: the size in the request is the header the kernel reads first.
const GET_POLICY_EX: ioctl_num_type = nix::request_code_readwrite!(b'f', 22, 9);
/// `_IOWR('f', 26, struct fscrypt_get_key_status_arg)`.
const GET_KEY_STATUS: ioctl_num_type =
    nix::request_code_readwrite!(b'f', 26, std::mem::size_of::<KeyStatusArg>());

const POLICY_V1: u8 = 0;
const POLICY_V2: u8 = 2;
const V1_SIZE: usize = 12;
const V2_SIZE: usize = 24;
const KEY_SPEC_DESCRIPTOR: u32 = 1;
const KEY_SPEC_IDENTIFIER: u32 = 2;

/// the master key a policy names: an 8-byte descriptor (v1) or a 16-byte identifier (v2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyRef {
    V1([u8; 8]),
    V2([u8; 16]),
}

/// one directory's policy, compared byte for byte: modes, flags and the key all have to match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Policy {
    bytes: Vec<u8>,
    key: KeyRef,
}

impl Policy {
    /// the policy as the kernel returned it, `None` for an unknown version or size.
    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        let key = match (bytes.first()?, bytes.len()) {
            (&POLICY_V1, V1_SIZE) => KeyRef::V1(bytes[4..12].try_into().ok()?),
            (&POLICY_V2, V2_SIZE) => KeyRef::V2(bytes[8..24].try_into().ok()?),
            _ => return None,
        };
        Some(Self {
            bytes: bytes.to_vec(),
            key,
        })
    }

    pub(crate) fn key(&self) -> KeyRef {
        self.key
    }
}

/// what the kernel says about a master key in the filesystem's keyring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyStatus {
    Absent,
    Present,
    /// removed, but files opened while it was present are still readable.
    IncompletelyRemoved,
}

impl KeyStatus {
    fn parse(status: u32) -> Option<Self> {
        match status {
            1 => Some(Self::Absent),
            2 => Some(Self::Present),
            3 => Some(Self::IncompletelyRemoved),
            _ => None,
        }
    }
}

/// the encrypted folder a target lives in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Folder {
    /// the topmost directory on the same filesystem with the same policy.
    pub(crate) path: PathBuf,
    pub(crate) key: KeyRef,
    /// `None` when the kernel did not answer.
    pub(crate) status: Option<KeyStatus>,
}

/// the answers for one directory. the real reader asks the kernel; tests pass captured ones.
pub(crate) trait Reader {
    /// the directory's policy, `None` when it has none or the filesystem cannot tell.
    fn policy(&self, dir: &Path) -> Option<Policy>;
    /// the device number of the directory's filesystem.
    fn device(&self, dir: &Path) -> Option<u64>;
    fn key_status(&self, dir: &Path, key: KeyRef) -> Option<KeyStatus>;
}

/// the folder whose key encrypts `dir`, an absolute directory. the walk up stops at another
/// filesystem, another policy, a link or after `MAX_DEPTH` ancestors, so the folder it names may
/// sit below the real top, never above it.
pub(crate) fn folder(dir: &Path, reader: &impl Reader) -> Option<Folder> {
    let policy = reader.policy(dir)?;
    let device = reader.device(dir)?;
    let mut top = dir;
    for ancestor in dir.ancestors().skip(1).take(MAX_DEPTH) {
        if ancestor.as_os_str().is_empty()
            || reader.device(ancestor) != Some(device)
            || reader.policy(ancestor).as_ref() != Some(&policy)
        {
            break;
        }
        top = ancestor;
    }
    Some(Folder {
        path: top.to_path_buf(),
        key: policy.key(),
        status: reader.key_status(dir, policy.key()),
    })
}

/// asks the kernel through a read-only directory descriptor opened for each question.
pub(crate) struct Kernel;

impl Kernel {
    fn open(dir: &Path) -> Option<OwnedFd> {
        open(
            dir,
            OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
            Mode::empty(),
        )
        .ok()
    }
}

#[repr(C)]
struct PolicyArg {
    size: u64,
    policy: [u8; 32],
}

#[repr(C)]
struct KeyStatusArg {
    spec_type: u32,
    spec_reserved: u32,
    spec: [u8; 32],
    reserved: [u32; 6],
    status: u32,
    status_flags: u32,
    user_count: u32,
    out_reserved: [u32; 13],
}

const _: () = assert!(std::mem::size_of::<KeyStatusArg>() == 128);

impl Reader for Kernel {
    fn policy(&self, dir: &Path) -> Option<Policy> {
        let fd = Self::open(dir)?;
        let mut arg = PolicyArg {
            size: 32,
            policy: [0; 32],
        };
        // safety: fd is a live descriptor and arg is a writable `fscrypt_get_policy_ex_arg` whose
        // `policy_size` tells the kernel the room it has; the kernel writes at most that much.
        let result = unsafe { libc::ioctl(fd.as_raw_fd(), GET_POLICY_EX as _, &mut arg) };
        if result != 0 {
            return None;
        }
        Policy::parse(arg.policy.get(..usize::try_from(arg.size).ok()?)?)
    }

    fn device(&self, dir: &Path) -> Option<u64> {
        let fd = Self::open(dir)?;
        Some(std::fs::File::from(fd).metadata().ok()?.dev())
    }

    fn key_status(&self, dir: &Path, key: KeyRef) -> Option<KeyStatus> {
        let fd = Self::open(dir)?;
        let mut arg = KeyStatusArg {
            spec_type: 0,
            spec_reserved: 0,
            spec: [0; 32],
            reserved: [0; 6],
            status: 0,
            status_flags: 0,
            user_count: 0,
            out_reserved: [0; 13],
        };
        match key {
            KeyRef::V1(descriptor) => {
                arg.spec_type = KEY_SPEC_DESCRIPTOR;
                arg.spec[..8].copy_from_slice(&descriptor);
            }
            KeyRef::V2(identifier) => {
                arg.spec_type = KEY_SPEC_IDENTIFIER;
                arg.spec[..16].copy_from_slice(&identifier);
            }
        }
        // safety: fd is a live descriptor and arg is a writable, zeroed
        // `fscrypt_get_key_status_arg` of the size the request encodes.
        let result = unsafe { libc::ioctl(fd.as_raw_fd(), GET_KEY_STATUS as _, &mut arg) };
        if result != 0 {
            return None;
        }
        KeyStatus::parse(arg.status)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn v2(identifier: u8, flags: u8) -> Vec<u8> {
        let mut bytes = vec![POLICY_V2, 1, 4, flags, 0, 0, 0, 0];
        bytes.extend([identifier; 16]);
        bytes
    }

    #[test]
    fn policies_parse_by_version_and_size_only() {
        let policy = Policy::parse(&v2(7, 2)).unwrap();
        assert_eq!(policy.key(), KeyRef::V2([7; 16]));
        let v1 = [POLICY_V1, 1, 4, 0, 1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(
            Policy::parse(&v1).unwrap().key(),
            KeyRef::V1([1, 2, 3, 4, 5, 6, 7, 8])
        );
        assert_eq!(Policy::parse(&v1[..11]), None);
        assert_eq!(Policy::parse(&v2(7, 2)[..23]), None);
        let mut unknown = v2(7, 2);
        unknown[0] = 3;
        assert_eq!(Policy::parse(&unknown), None);
        assert_eq!(Policy::parse(&[]), None);
        // the same key under other flags is another policy.
        assert_ne!(Policy::parse(&v2(7, 2)), Policy::parse(&v2(7, 0)));
    }

    #[test]
    fn key_statuses_parse_the_three_kernel_values() {
        assert_eq!(KeyStatus::parse(1), Some(KeyStatus::Absent));
        assert_eq!(KeyStatus::parse(2), Some(KeyStatus::Present));
        assert_eq!(KeyStatus::parse(3), Some(KeyStatus::IncompletelyRemoved));
        assert_eq!(KeyStatus::parse(0), None);
        assert_eq!(KeyStatus::parse(4), None);
    }

    /// captured answers: a policy and a device per directory, and one key status.
    struct Captured {
        policies: HashMap<PathBuf, Vec<u8>>,
        devices: HashMap<PathBuf, u64>,
        status: Option<KeyStatus>,
    }

    impl Captured {
        fn new(dirs: &[(&str, u64, Option<Vec<u8>>)], status: Option<KeyStatus>) -> Self {
            let mut captured = Self {
                policies: HashMap::new(),
                devices: HashMap::new(),
                status,
            };
            for (dir, device, policy) in dirs {
                captured.devices.insert(PathBuf::from(dir), *device);
                if let Some(policy) = policy {
                    captured.policies.insert(PathBuf::from(dir), policy.clone());
                }
            }
            captured
        }
    }

    impl Reader for Captured {
        fn policy(&self, dir: &Path) -> Option<Policy> {
            Policy::parse(self.policies.get(dir)?)
        }

        fn device(&self, dir: &Path) -> Option<u64> {
            self.devices.get(dir).copied()
        }

        fn key_status(&self, _dir: &Path, _key: KeyRef) -> Option<KeyStatus> {
            self.status
        }
    }

    #[test]
    fn the_folder_is_the_topmost_ancestor_with_the_same_policy() {
        let reader = Captured::new(
            &[
                ("/", 1, None),
                ("/home", 1, None),
                ("/home/ann", 1, Some(v2(9, 2))),
                ("/home/ann/private", 1, Some(v2(7, 2))),
                ("/home/ann/private/notes", 1, Some(v2(7, 2))),
                ("/home/ann/private/notes/2026", 1, Some(v2(7, 2))),
            ],
            Some(KeyStatus::Present),
        );
        assert_eq!(
            folder(Path::new("/home/ann/private/notes/2026"), &reader),
            Some(Folder {
                path: PathBuf::from("/home/ann/private"),
                key: KeyRef::V2([7; 16]),
                status: Some(KeyStatus::Present),
            })
        );
        // the folder itself is its own top.
        assert_eq!(
            folder(Path::new("/home/ann/private"), &reader).map(|found| found.path),
            Some(PathBuf::from("/home/ann/private"))
        );
        assert_eq!(folder(Path::new("/home"), &reader), None);
    }

    #[test]
    fn the_walk_stops_at_another_filesystem_and_keeps_an_unknown_status() {
        let reader = Captured::new(
            &[
                ("/mnt", 1, Some(v2(7, 2))),
                ("/mnt/data", 2, Some(v2(7, 2))),
                ("/mnt/data/a", 2, Some(v2(7, 2))),
            ],
            None,
        );
        assert_eq!(
            folder(Path::new("/mnt/data/a"), &reader),
            Some(Folder {
                path: PathBuf::from("/mnt/data"),
                key: KeyRef::V2([7; 16]),
                status: None,
            })
        );
    }

    /// this host's test directory has no fscrypt policy, or its filesystem has no fscrypt support:
    /// either way the real ioctls report nothing.
    #[test]
    fn an_unencrypted_directory_reports_no_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::path::absolute(dir.path()).unwrap();
        assert_eq!(Kernel.policy(&path), None);
        assert_eq!(folder(&path, &Kernel), None);
        assert!(Kernel.device(&path).is_some());
        assert_eq!(Kernel.policy(&path.join("missing")), None);
    }
}
