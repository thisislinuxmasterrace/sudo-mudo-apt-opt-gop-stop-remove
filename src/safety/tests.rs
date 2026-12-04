//! the path checks against real paths: what is refused, the protected roots and their contents, the
//! home directory, and what `free-space` may still use.

use super::*;

#[test]
fn accepts_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.txt");
    fs::write(&path, b"data").unwrap();
    assert!(validate_target(&path, false, false).is_ok());
}

#[test]
fn rejects_missing_path() {
    let dir = tempfile::tempdir().unwrap();
    assert!(validate_target(&dir.path().join("missing"), false, false).is_err());
}

#[test]
fn directory_requires_recursive() {
    let dir = tempfile::tempdir().unwrap();
    assert!(validate_target(dir.path(), false, false).is_err());
    assert!(validate_target(dir.path(), true, false).is_ok());
}

#[cfg(unix)]
#[test]
fn accepts_symlink_without_touching_target() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.txt");
    let link = dir.path().join("link.txt");
    fs::write(&target, b"data").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();

    assert!(validate_target(&link, false, false).is_ok());
    assert!(target.exists());
}

#[test]
fn symlink_location_canonicalizes_its_parent_and_keeps_its_name() {
    let name = Path::new("link");
    let current = fs::canonicalize(".").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let parent = fs::canonicalize(dir.path()).unwrap();

    assert_eq!(location_of(name, true).unwrap(), current.join(name));
    assert_eq!(
        location_of(&dir.path().join(name), true).unwrap(),
        parent.join(name)
    );
}

#[test]
fn subtree_and_exact_roots_cover_different_paths_even_without_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let subtree = [dir.path().join("subtree")];
    let exact = [dir.path().join("exact")];

    assert!(covered_by(&subtree[0].join("child"), &subtree, &exact));
    assert!(covered_by(&exact[0], &subtree, &exact));
    assert!(!covered_by(&exact[0].join("child"), &subtree, &exact));
}

#[test]
fn home_protection_applies_to_the_account_directory_itself() {
    let home = fs::canonicalize(std::env::home_dir().unwrap()).unwrap();
    let dir = tempfile::tempdir_in(&home).unwrap();

    assert!(is_home(&home));
    assert!(!is_home(dir.path()));
}

#[cfg(unix)]
#[test]
fn rejects_socket_even_when_protected_paths_are_allowed() {
    use std::os::unix::fs::FileTypeExt;
    use std::os::unix::net::UnixListener;

    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let path = dir.path().join("socket");
    let _listener = UnixListener::bind(&path).unwrap();

    let err = validate_target(&path, false, true).unwrap_err();

    assert!(
        err.text
            .ends_with(": not a regular file, directory or symbolic link"),
        "{err}"
    );
    assert_eq!(err.code, Code::SpecialFile);
    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
}

#[cfg(unix)]
#[test]
fn identity_distinguishes_exact_and_subtree_roots_named_by_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let child = root.join("child");
    let alias = dir.path().join("alias");
    fs::create_dir_all(&child).unwrap();
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    let roots = [alias];

    assert!(is_protected_by_identity(&root, &[], &roots));
    assert!(!is_protected_by_identity(&child, &[], &roots));
    assert!(is_protected_by_identity(&child, &roots, &[]));
}

#[test]
fn rejects_dot_and_dot_dot() {
    assert!(validate_target(Path::new("."), true, false).is_err());
    assert!(validate_target(Path::new(".."), true, false).is_err());
}

#[cfg(windows)]
#[test]
fn protects_system_root_on_windows() {
    let system_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    let canonical = fs::canonicalize(&system_root).unwrap();
    assert!(is_protected(&canonical));
}

#[cfg(windows)]
#[test]
fn profiles_folder_is_an_exact_erase_root_on_windows() {
    assert_eq!(
        drive_root(std::ffi::OsStr::new("C:")),
        PathBuf::from(r"C:\")
    );
    let drive = std::env::var_os("SystemDrive").unwrap();
    let users = fs::canonicalize(drive_root(&drive).join("Users")).unwrap();
    assert!(is_protected(&users));
    assert!(!is_system_protected(&users));
    let public = fs::canonicalize(users.join("Public")).unwrap();
    assert!(!is_erase_protected(&public));
}

#[cfg(unix)]
#[test]
fn link_to_a_protected_directory_can_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("usr-link");
    std::os::unix::fs::symlink("/usr", &link).unwrap();

    assert!(validate_target(&link, false, false).is_ok());
}

#[cfg(unix)]
#[test]
fn protects_roots_and_system_locations() {
    assert!(is_protected(Path::new("/")));
    assert!(is_protected(Path::new("/usr/bin/env")));
    assert!(!is_protected(Path::new("/tmp/some-file")));
}

#[cfg(unix)]
#[test]
fn protects_exact_roots_but_not_their_contents() {
    let var = fs::canonicalize("/var").unwrap();
    assert!(is_protected(&var));
    assert!(!is_protected(
        &var.join("log").join("file-that-does-not-exist")
    ));
    assert!(!is_protected(Path::new("/Volumes/usb/file")));
}

#[cfg(target_os = "linux")]
#[test]
fn user_data_roots_are_protected_for_erase_only() {
    for root in ["/home", "/root", "/mnt", "/media", "/run", "/srv"] {
        let Ok(root) = fs::canonicalize(root) else {
            continue;
        };
        assert!(is_protected(&root), "{root:?}");
        assert!(!is_system_protected(&root), "{root:?}");
        assert_eq!(validate_wipe_dir(&root, false), Ok(false), "{root:?}");
        assert!(!is_protected(&root.join("entry-that-does-not-exist")));
    }
    assert!(is_protected(Path::new("/efi")));
    assert!(is_protected(Path::new("/efi/boot")));
    assert!(!is_system_protected(Path::new("/efi/boot")));
}

#[test]
fn home_directory_is_protected_but_its_contents_are_not() {
    let Some(home) = std::env::home_dir().and_then(|home| fs::canonicalize(home).ok()) else {
        return;
    };
    assert!(is_protected(&home));
    assert!(!is_protected(
        &home.join("project").join("file-that-does-not-exist")
    ));
}

#[test]
fn wipe_free_allows_the_home_directory() {
    let Some(home) = std::env::home_dir().and_then(|home| fs::canonicalize(home).ok()) else {
        return;
    };
    if is_system_protected(&home) {
        return;
    }
    assert_eq!(validate_wipe_dir(&home, false), Ok(false));
}

#[cfg(unix)]
#[test]
fn wipe_free_check_still_refuses_system_paths() {
    assert!(is_system_protected(Path::new("/")));
    assert!(is_system_protected(Path::new("/usr")));
    assert!(!is_system_protected(Path::new("/tmp/some-file")));
}

#[cfg(target_os = "macos")]
#[test]
fn case_variants_of_system_and_home_paths_are_protected() {
    if fs::symlink_metadata("/USR/bin").is_ok() {
        assert!(is_system_protected(Path::new("/USR/bin")));
    }
    if let Some(home) = std::env::home_dir() {
        let lower = PathBuf::from(home.to_string_lossy().to_lowercase());
        if lower.exists() {
            assert!(is_protected(&lower));
        }
    }
}

#[cfg(unix)]
#[test]
fn wipe_free_refuses_root_even_with_override() {
    assert!(validate_wipe_dir(Path::new("/"), false).is_err());
    assert!(validate_wipe_dir(Path::new("/"), true).is_err());
}

#[cfg(unix)]
#[test]
fn protected_path_needs_the_override_flag() {
    assert!(validate_target(Path::new("/usr"), true, false).is_err());
    assert_eq!(validate_target(Path::new("/usr"), true, true), Ok(true));
    assert!(validate_wipe_dir(Path::new("/usr"), false).is_err());
    assert_eq!(validate_wipe_dir(Path::new("/usr"), true), Ok(true));
}
