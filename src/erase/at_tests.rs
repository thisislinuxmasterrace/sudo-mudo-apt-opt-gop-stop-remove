#[cfg(target_os = "linux")]
use std::path::PathBuf;

use nix::errno::Errno;

use super::*;
use crate::erase::hidden::{hide_entry, remove_hidden_with, rename_noreplace};

#[cfg(target_os = "linux")]
proptest::proptest! {
    #[test]
    fn fdinfo_mount_ids_round_trip(id in proptest::prelude::any::<u64>()) {
        let info = format!("pos:\t0\nflags:\t0100000\nmnt_id:\t{id}\nino:\t99\n");
        proptest::prop_assert_eq!(parse_mount_id(&info), Some(id));
    }

    #[test]
    fn fdinfo_uses_only_the_first_exact_mount_id_field(id in proptest::prelude::any::<u64>()) {
        let info = format!("old_mnt_id:\t{id}\nmnt_id:\t18446744073709551616\nmnt_id:\t{id}\n");
        proptest::prop_assert_eq!(parse_mount_id(&info), None);
    }
}

#[test]
fn a_transient_hidden_lookup_error_restores_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    std::fs::write(&path, b"data").unwrap();
    let parent = File::open(dir.path()).unwrap();
    let st = fstatat(&parent, c"data", AtFlags::AT_SYMLINK_NOFOLLOW).unwrap();
    let hidden = hide_entry(&parent, c"data", &st, &path).unwrap();
    let mut first = true;

    let error = remove_hidden_with(&parent, c"data", &hidden, &st, &path, || {
        if std::mem::take(&mut first) {
            Err(Errno::EIO)
        } else {
            fstatat(&parent, hidden.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
        }
    })
    .unwrap_err();

    assert!(
        error
            .to_string()
            .contains("could not check the hidden entry")
    );
    assert_eq!(std::fs::read(path).unwrap(), b"data");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn fdinfo_finds_the_mount_of_an_open_file() {
    let dir = tempfile::tempdir().unwrap();
    let parent = File::open(dir.path()).unwrap();
    let child = File::create(dir.path().join("child")).unwrap();
    let id = mount_id_from_fdinfo(&parent).unwrap();
    assert_eq!(mount_id_from_fdinfo(&child), Some(id));
    assert_eq!(mount_id(&parent).unwrap(), Some(id));
}

#[cfg(target_os = "linux")]
#[test]
fn denied_statx_falls_back_to_the_same_open_descriptor() {
    let file = tempfile::tempfile().unwrap();
    let expected = mount_id_from_fdinfo(&file).unwrap();
    let result = crate::fault::with_failure("statx", 1, libc::EPERM, || mount_id(&file));
    assert_eq!(result.unwrap(), Some(expected));
}

#[cfg(target_os = "linux")]
#[test]
fn statx_mount_id_is_available_even_without_a_spare_descriptor() {
    const CHILD: &str = "MUDO_TEST_STATX_WITHOUT_SPARE_DESCRIPTOR";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "erase::at::tests::statx_mount_id_is_available_even_without_a_spare_descriptor",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}{stderr}");
        assert!(stdout.contains("1 passed; 0 failed"), "{stdout}{stderr}");
        return;
    }

    let file = tempfile::tempfile().unwrap();
    let mut stat = std::mem::MaybeUninit::<libc::statx>::uninit();
    // safety: the file owns the descriptor and stat is writable for the syscall.
    let status = unsafe {
        libc::statx(
            file.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            libc::STATX_MNT_ID,
            stat.as_mut_ptr(),
        )
    };
    if status != 0 {
        return;
    }
    // safety: statx succeeded and initialized the output.
    let stat = unsafe { stat.assume_init() };
    if stat.stx_mask & libc::STATX_MNT_ID == 0 {
        return;
    }
    let mut saved = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // safety: saved is a writable rlimit for the call.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut saved) },
        0
    );
    let limit = libc::rlimit {
        rlim_cur: 0,
        ..saved
    };
    // safety: limit is initialized and this changes only the disposable test subprocess.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);

    let from_fdinfo = mount_id_from_fdinfo(&file);
    let from_statx = mount_id(&file).unwrap();
    // the soft limit goes back before the asserts, so exit-time tools such as leak sanitizer can open files.
    // safety: saved holds the limits read above, and the hard limit was never lowered.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &saved) }, 0);
    assert_eq!(from_fdinfo, None);
    assert_eq!(from_statx, Some(stat.stx_mnt_id));
}

#[cfg(target_os = "linux")]
#[test]
fn path_and_directory_opens_do_not_reopen_through_procfs() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("file"), b"data").unwrap();
    std::fs::create_dir(dir.path().join("child")).unwrap();
    let parent = File::open(dir.path()).unwrap();

    for (name, flags) in [(c"file", OFlag::O_PATH), (c"child", OFlag::O_DIRECTORY)] {
        let st = fstatat(&parent, name, AtFlags::AT_SYMLINK_NOFOLLOW).unwrap();
        let flags = flags | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
        crate::fault::with_failure("openat", 2, libc::EIO, || {
            open_checked(&parent, name, flags, &st).unwrap();
            let error = open_checked(&parent, name, flags, &st).unwrap_err();
            assert_eq!(error.raw_os_error(), Some(libc::EIO));
        });
    }
}

#[test]
fn owner_access_adds_only_the_missing_bits_and_restores_the_original_mode() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file");
    std::fs::write(&path, b"data").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o040)).unwrap();
    let parent = File::open(dir.path()).unwrap();
    let st = fstatat(&parent, c"file", AtFlags::AT_SYMLINK_NOFOLLOW).unwrap();

    let mode = with_owner_access(
        &parent,
        c"file",
        &st,
        OFlag::O_WRONLY | OFlag::O_NOFOLLOW,
        Mode::S_IWUSR,
        |file| Ok(file.metadata()?.permissions().mode() & 0o777),
    )
    .unwrap();
    assert_eq!(mode, 0o240);
    assert_eq!(
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o040
    );
}

#[test]
fn interruption_during_permission_restoration_takes_precedence_over_operation_error() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file");
    std::fs::write(&path, b"data").unwrap();
    let parent = File::open(dir.path()).unwrap();
    for (code, expected) in [
        (libc::EINTR, io::ErrorKind::Interrupted),
        (libc::EIO, io::ErrorKind::PermissionDenied),
    ] {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
        let st = fstatat(&parent, c"file", AtFlags::AT_SYMLINK_NOFOLLOW).unwrap();
        let error = crate::fault::with_failure("fchmod", 1, code, || {
            with_owner_access(
                &parent,
                c"file",
                &st,
                OFlag::O_WRONLY | OFlag::O_NOFOLLOW,
                Mode::S_IWUSR,
                |_| Err::<(), _>(io::ErrorKind::PermissionDenied.into()),
            )
        })
        .unwrap_err();
        assert_eq!(error.kind(), expected);
        assert!(error.to_string().contains("could not restore permissions"));
    }
}

#[test]
fn directory_probe_does_not_follow_a_directory_link() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("child")).unwrap();
    std::fs::write(dir.path().join("file"), b"data").unwrap();
    std::os::unix::fs::symlink("child", dir.path().join("link")).unwrap();
    let parent = File::open(dir.path()).unwrap();

    assert!(is_directory_at(&parent, c"child"));
    assert!(!is_directory_at(&parent, c"link"));
    assert!(!is_directory_at(&parent, c"file"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_replacement_fifo_is_refused_before_opening_for_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    std::fs::write(&path, b"data").unwrap();
    let parent = File::open(dir.path()).unwrap();
    let st = fstatat(&parent, c"data", AtFlags::AT_SYMLINK_NOFOLLOW).unwrap();
    std::fs::rename(&path, dir.path().join("original")).unwrap();
    nix::unistd::mkfifo(&path, Mode::S_IRUSR | Mode::S_IWUSR).unwrap();

    let error = open_checked(
        &parent,
        c"data",
        OFlag::O_WRONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK,
        &st,
    )
    .unwrap_err();
    assert!(error.to_string().contains("entry changed"));
}

#[cfg(target_os = "linux")]
#[test]
fn an_opened_bind_mount_is_refused_even_with_the_same_inode() {
    use std::process::{Command, Stdio};

    struct Mounted(PathBuf);
    impl Drop for Mounted {
        fn drop(&mut self) {
            let _ = Command::new("umount")
                .args(["-l", "--"])
                .arg(&self.0)
                .status();
        }
    }

    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("child");
    std::fs::create_dir(&path).unwrap();
    let parent = File::open(root.path()).unwrap();
    let st = fstatat(&parent, c"child", AtFlags::AT_SYMLINK_NOFOLLOW).unwrap();
    let mounted = Command::new("mount")
        .args(["--bind", "--"])
        .args([&path, &path])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !mounted {
        assert!(
            std::env::var_os("CI").is_none(),
            "could not set up the bind mount"
        );
        return;
    }
    let _mounted = Mounted(path);
    let current = fstatat(&parent, c"child", AtFlags::AT_SYMLINK_NOFOLLOW).unwrap();
    assert!(same_entry(&current, &st));

    let error = open_checked(
        &parent,
        c"child",
        OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        &st,
    )
    .unwrap_err();
    assert!(error.to_string().contains("mount point"));
}

#[test]
fn rename_noreplace_refuses_a_taken_name_and_keeps_both_entries() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), b"a").unwrap();
    std::fs::write(dir.path().join("b"), b"b").unwrap();
    let parent = File::open(dir.path()).unwrap();

    assert_eq!(rename_noreplace(&parent, c"a", c"b"), Err(Errno::EEXIST));
    assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), b"a");
    assert_eq!(std::fs::read(dir.path().join("b")).unwrap(), b"b");
    assert_eq!(rename_noreplace(&parent, c"a", c"c"), Ok(true));
    assert_eq!(std::fs::read(dir.path().join("c")).unwrap(), b"a");
}
