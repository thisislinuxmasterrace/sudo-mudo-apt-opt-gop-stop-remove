//! path validation before any erase: protected locations are refused unless explicitly allowed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::document::{Code, Refusal};

#[cfg(unix)]
pub(crate) mod unix;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(windows)]
use windows::{is_protected_by_identity, strip_verbatim_prefix};

/// checks that a path given on the command line may be erased. returns `Ok(true)` when the path is
/// protected and `allow_protected` lets it through; the caller must warn about that.
///
/// symbolic links are accepted because only the link itself is removed.
/// directories require `recursive`. protected system locations are refused unless `allow_protected`.
pub fn validate_target(
    path: &Path,
    recursive: bool,
    allow_protected: bool,
) -> Result<bool, Refusal> {
    let refuse = |code, reason: &dyn std::fmt::Display| {
        Refusal::new(code, format!("{}: {reason}", crate::ui::shown(path)))
    };
    let unreadable = |err: io::Error| refuse(Code::of_io(&err, Code::Io), &err);
    let meta = fs::symlink_metadata(path).map_err(unreadable)?;
    let file_type = meta.file_type();

    if path.file_name().is_none() {
        return Err(refuse(
            Code::FilesystemRoot,
            &"refusing to erase '.', '..' or a filesystem root",
        ));
    }
    if file_type.is_dir() && !recursive {
        return Err(refuse(
            Code::IsDirectory,
            &"is a directory (use -r to erase directories)",
        ));
    }
    if !file_type.is_dir() && !file_type.is_file() && !file_type.is_symlink() {
        return Err(refuse(
            Code::SpecialFile,
            &"not a regular file, directory or symbolic link",
        ));
    }

    let location = location_of(path, file_type.is_symlink()).map_err(unreadable)?;
    if !is_protected(&location) {
        return Ok(false);
    }
    if allow_protected {
        return Ok(true);
    }
    Err(refuse(
        Code::ProtectedPath,
        &"refusing to erase a protected system path (--i-know-what-i-am-doing allows it)",
    ))
}

/// checks that `path` is a directory, and outside protected system locations unless
/// `allow_protected` (then `Ok(true)` means the caller must warn). required by `free-space`.
/// a filesystem root is refused even with `allow_protected`, as it is for erase.
/// the home directory is not checked: filling its free space changes no existing file.
/// a symlink to a directory is accepted: only the filesystem behind it is used, nothing is removed.
/// unix checks the retained directory descriptor instead (`safety::unix::check_wipe`).
#[cfg(test)]
pub fn validate_wipe_dir(path: &Path, allow_protected: bool) -> Result<bool, Refusal> {
    let unreadable = |err: io::Error| {
        Refusal::new(
            Code::of_io(&err, Code::Io),
            format!("{}: {err}", crate::ui::shown(path)),
        )
    };
    // follows a symlink on purpose: the filesystem behind the link is the one that gets filled.
    let meta = fs::metadata(path).map_err(unreadable)?;
    if !meta.is_dir() {
        return Err(Refusal::new(
            Code::NotADirectory,
            format!("{}: not a directory", crate::ui::shown(path)),
        ));
    }
    let location = fs::canonicalize(path).map_err(unreadable)?;
    validate_wipe_location(path, &location, allow_protected)
}

#[cfg(any(windows, test))]
pub(crate) fn validate_wipe_location(
    path: &Path,
    location: &Path,
    allow_protected: bool,
) -> Result<bool, Refusal> {
    if location.parent().is_none() {
        return Err(Refusal::new(
            Code::FilesystemRoot,
            format!(
                "{}: refusing to fill a filesystem root",
                crate::ui::shown(path)
            ),
        ));
    }
    if !is_system_protected(location) {
        return Ok(false);
    }
    if allow_protected {
        return Ok(true);
    }
    Err(Refusal::new(
        Code::ProtectedPath,
        format!(
            "{}: refusing to fill a protected system path (--i-know-what-i-am-doing allows it)",
            crate::ui::shown(path)
        ),
    ))
}

/// resolved location of the entry itself. for a symlink this is the link's own
/// location, not its target's, because the link is what gets removed.
fn location_of(path: &Path, is_symlink: bool) -> io::Result<PathBuf> {
    if is_symlink && let Some(name) = path.file_name() {
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        return fs::canonicalize(parent).map(|dir| dir.join(name));
    }
    fs::canonicalize(path)
}

/// returns true for filesystem roots, for anything under a protected system location, for the
/// directories listed in `exact_roots` and `erase_only_exact_roots`, and for the home directory itself.
fn is_protected(location: &Path) -> bool {
    is_system_protected(location) || is_erase_protected(location) || is_home(location)
}

/// the system part of `is_protected`. `free-space` checks only this, because it touches no files.
/// on unix nothing here reads environment variables, so no environment setting can open a system path.
/// on windows the system directories come from environment variables (`SystemRoot`, `ProgramFiles`, ...).
fn is_system_protected(location: &Path) -> bool {
    let path = strip_verbatim_prefix(location);
    // filesystem roots ("/", "C:\") have no parent.
    if path.parent().is_none() {
        return true;
    }
    covered_by(&path, &protected_roots(), &exact_roots())
}

/// the roots that only erasing protects, which `free-space` may still use: it adds files to them
/// and removes none.
fn is_erase_protected(location: &Path) -> bool {
    covered_by(
        &strip_verbatim_prefix(location),
        &erase_only_subtree_roots(),
        &erase_only_exact_roots(),
    )
}

/// true when `path` is, or is below, one of the `subtree` roots, or is one of the `exact` roots,
/// by spelling or by identity.
fn covered_by(path: &Path, subtree: &[PathBuf], exact: &[PathBuf]) -> bool {
    subtree.iter().any(|root| path.starts_with(root))
        || exact.iter().any(|root| root == path)
        || is_protected_by_identity(path, subtree, exact)
}

/// the home directory itself, as the platform reports it (`HOME` or the passwd entry on unix,
/// `USERPROFILE` on windows), plus the invoking sudo account's home on unix. only erasing checks it;
/// `free-space` does not.
#[cfg(unix)]
fn is_home(location: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    // device and inode, not the spelling: macos is case-insensitive, so `/users/x` is the same directory.
    let homes = [std::env::home_dir(), crate::invocation::sudo_home()];
    let Ok(meta) = fs::symlink_metadata(location) else {
        return false;
    };
    meta.is_dir()
        && homes.into_iter().flatten().any(|home| {
            fs::metadata(home)
                .is_ok_and(|home| meta.dev() == home.dev() && meta.ino() == home.ino())
        })
}

/// `%USERPROFILE%` and the profile of the account that started sudo, which differ when sudo elevated
/// another account. the second is left out when it could not be resolved.
#[cfg(not(unix))]
fn is_home(location: &Path) -> bool {
    let location = strip_verbatim_prefix(location);
    [std::env::home_dir(), crate::invocation::invoking_home()]
        .into_iter()
        .flatten()
        .filter_map(|home| fs::canonicalize(home).ok())
        .any(|home| strip_verbatim_prefix(&home) == location)
}

/// catches protected directories reached under another spelling or name: a bind mount of `/usr`
/// at `~/x`, or `/USR/bin` on a case-insensitive filesystem. the directory itself is compared with
/// both kinds of roots; its ancestors only with the roots that protect everything below them.
#[cfg(unix)]
fn is_protected_by_identity(path: &Path, subtree: &[PathBuf], exact: &[PathBuf]) -> bool {
    use std::os::unix::fs::MetadataExt;

    let subtree: Vec<(u64, u64)> = subtree.iter().filter_map(|root| identity(root)).collect();
    let exact: Vec<(u64, u64)> = exact.iter().filter_map(|root| identity(root)).collect();
    // symlink_metadata: a link to a protected directory is not the directory and may be removed.
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.is_dir()
    {
        let me = (meta.dev(), meta.ino());
        if subtree.contains(&me) || exact.contains(&me) {
            return true;
        }
    }
    path.ancestors()
        .skip(1)
        .filter_map(identity)
        .any(|id| subtree.contains(&id))
}

/// device and inode of a path, following links. `None` when it does not exist. the protected roots
/// are directories, and the ancestors of a canonical location are real directories, so following is safe here.
#[cfg(unix)]
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;

    fs::metadata(path).ok().map(|meta| (meta.dev(), meta.ino()))
}

/// canonical forms of protected locations, comparable with `is_protected` input.
/// resolves symlinks (`/etc` is `/private/etc` on macos) and fixes casing on windows.
fn protected_roots() -> Vec<PathBuf> {
    canonical_forms(platform_protected_roots())
}

/// like `protected_roots`, but only the directory itself is protected: its contents stay erasable.
/// the top-level directories here hold user data, temp files or mounted volumes.
fn exact_roots() -> Vec<PathBuf> {
    canonical_forms(platform_exact_roots())
}

/// directories that hold other accounts' data, mounted volumes or runtime state. unlike
/// `exact_roots`, `free-space` may use them: it only adds files. only the directory itself is protected.
fn erase_only_exact_roots() -> Vec<PathBuf> {
    canonical_forms(platform_erase_only_exact())
}

/// like `erase_only_exact_roots`, but everything below is protected too.
fn erase_only_subtree_roots() -> Vec<PathBuf> {
    canonical_forms(platform_erase_only_subtree())
}

fn canonical_forms(roots: Vec<PathBuf>) -> Vec<PathBuf> {
    roots
        .into_iter()
        .map(|root| {
            let canonical = fs::canonicalize(&root).unwrap_or(root);
            strip_verbatim_prefix(&canonical)
        })
        .collect()
}

#[cfg(unix)]
fn platform_exact_roots() -> Vec<PathBuf> {
    ["/var", "/opt", "/Volumes", "/private"]
        .iter()
        .map(PathBuf::from)
        .collect()
}

#[cfg(windows)]
fn platform_exact_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(unix)]
fn platform_erase_only_exact() -> Vec<PathBuf> {
    ["/home", "/Users", "/root", "/srv", "/mnt", "/media", "/run"]
        .iter()
        .map(PathBuf::from)
        .collect()
}

#[cfg(unix)]
fn platform_erase_only_subtree() -> Vec<PathBuf> {
    vec![PathBuf::from("/efi")]
}

/// the folder that holds every account's profile, like `/home` on unix.
#[cfg(windows)]
fn platform_erase_only_exact() -> Vec<PathBuf> {
    std::env::var_os("SystemDrive")
        .map(|drive| drive_root(&drive).join("Users"))
        .into_iter()
        .collect()
}

/// `C:` alone names the current directory of that drive, so the root needs its separator.
#[cfg(windows)]
fn drive_root(drive: &std::ffi::OsStr) -> PathBuf {
    let mut root = drive.to_os_string();
    root.push("\\");
    PathBuf::from(root)
}

#[cfg(windows)]
fn platform_erase_only_subtree() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(unix)]
fn platform_protected_roots() -> Vec<PathBuf> {
    [
        "/bin", "/sbin", "/usr", "/etc", "/boot", "/lib", "/lib64", "/dev", "/proc", "/sys",
        "/System", "/Library",
    ]
    .iter()
    .map(PathBuf::from)
    .collect()
}

#[cfg(windows)]
fn platform_protected_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
    ]
    .iter()
    .filter_map(std::env::var_os)
    .map(PathBuf::from)
    .collect();
    // without SystemRoot the windows directory is still protected through the system drive.
    if std::env::var_os("SystemRoot").is_none()
        && let Some(drive) = std::env::var_os("SystemDrive")
    {
        roots.push(drive_root(&drive).join("Windows"));
    }
    roots
}

/// windows strips the `\\?\` prefix of canonical paths (`windows::strip_verbatim_prefix`).
#[cfg(not(windows))]
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    path.to_path_buf()
}

#[cfg(test)]
mod tests;
