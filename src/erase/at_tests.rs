use super::*;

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
