use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, SetFileAttributesW};

use super::super::Source;
use super::*;

#[test]
fn identifies_volume_guids_without_using_drive_letters() {
    let guid = r"\\?\Volume{e01e3976-9479-4fc4-b3aa-46d700fc6b12}";
    for path in [format!(r"{guid}\"), format!(r"{guid}\mount\file")] {
        assert_eq!(volume_guid(Path::new(&path)), Some(guid.to_owned()));
    }
    for path in [r"C:\", r"\\server\share", r"\\?\Volume{not-a-guid}\file"] {
        assert_eq!(volume_guid(Path::new(path)), None);
    }
}

#[test]
fn distinguishes_all_three_placeholder_attributes() {
    let flags = FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_OFFLINE;
    assert_eq!(
        placeholder_flags(flags),
        Evidence::reported(
            Placeholder::Windows {
                recall_on_open: true,
                recall_on_data_access: true,
                offline: true,
            },
            Source::FindAttributes
        )
    );
    assert_eq!(placeholder_flags(FILE_ATTRIBUTE_NORMAL), Evidence::Unknown);
}

#[test]
fn native_directory_probe_accepts_a_trailing_separator() {
    let dir = tempfile::tempdir().unwrap();
    let mut path = dir.path().as_os_str().to_owned();
    path.push(r"\");
    let entry = entry_at(Path::new(&path)).unwrap();
    assert!(entry.directory);
    assert!(!entry.skip);
    assert!(!entry.reparse);
    assert_eq!(entry.evidence, Evidence::Unknown);
}

#[test]
fn native_probe_rejects_wildcard_paths() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ordinary"), b"test").unwrap();
    assert!(entry_at(&dir.path().join("ordin*")).is_none());
    assert!(entry_at(&dir.path().join("ordinar?")).is_none());
}

#[test]
fn absolute_parent_steps_use_the_same_checked_volume_as_the_direct_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file");
    std::fs::write(&path, b"test").unwrap();
    let alias = dir.path().join("work").join("..").join("file");
    assert_eq!(find_path(&alias).unwrap(), path);
    let guid = detail_guid(&path).unwrap();
    assert_eq!(detail_guid(&alias), Some(guid));
    let facts = volume_at(&path).unwrap();
    assert_eq!(volume_at(&alias), Some(facts));
    assert_eq!(medium_at(&alias), medium_at(&path));
    assert_eq!(file_backed_at(&alias), file_backed_at(&path));
    assert!(detail_jobs(&[alias]).is_empty());
}

#[test]
fn verbatim_parent_steps_are_never_resolved_as_ordinary_paths() {
    assert!(find_path(Path::new(r"\\?\C:\work\..\file")).is_none());
}

#[test]
fn native_probe_stops_at_an_offline_ancestor() {
    let dir = tempfile::tempdir().unwrap();
    let ancestor = dir.path().join("offline");
    let file = ancestor.join("ordinary");
    std::fs::create_dir(&ancestor).unwrap();
    std::fs::write(&file, b"test").unwrap();
    assert!(entry_at(&file).is_some());
    let wide = windows::wide_nul(ancestor.as_os_str());
    // safety: wide is nul-terminated and refers to a disposable directory.
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_OFFLINE) },
        0
    );
    let evidence = placeholder_at(&ancestor);
    let entry = entry_at(&file);
    let guid = detail_guid(&file);
    // safety: reset the same disposable directory before it is removed.
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_NORMAL) },
        0
    );
    assert!(matches!(
        evidence,
        Evidence::Reported {
            value: Placeholder::Windows { offline: true, .. },
            ..
        }
    ));
    assert!(entry.is_none());
    assert!(guid.is_none());
}

#[test]
fn native_offline_attribute_is_observed_without_reading_file_contents() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("offline");
    std::fs::write(&file, b"metadata probe").unwrap();
    assert_eq!(placeholder_at(&file), Evidence::Unknown);
    let wide = windows::wide_nul(file.as_os_str());
    // safety: wide is nul-terminated, and the path belongs to the disposable test directory.
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_OFFLINE) },
        0
    );
    let evidence = placeholder_at(&file);
    let in_metadata = super::super::placeholder_in(&std::fs::symlink_metadata(&file).unwrap());
    // safety: reset the same disposable file so the temporary directory can be removed normally.
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_NORMAL) },
        0
    );
    assert_eq!(
        evidence,
        Evidence::reported(
            Placeholder::Windows {
                recall_on_open: false,
                recall_on_data_access: false,
                offline: true,
            },
            Source::FindAttributes
        )
    );
    assert_eq!(in_metadata, evidence);
}

#[test]
fn detail_guids_require_a_named_entry_and_an_ordinary_open_handle() {
    let temp = tempfile::tempdir().unwrap();
    let guid = detail_guid(temp.path()).unwrap();
    let path = temp.path().join("regular");
    std::fs::write(&path, b"test").unwrap();
    assert_eq!(detail_guid(&path), Some(guid));
    assert_eq!(detail_guid(&temp.path().join("missing")), None);

    for (name, directory) in [("file", false), ("directory", true)] {
        let path = temp.path().join(name);
        let Some(_fixture) = crate::entry::ReparseFixture::new(&path, directory).unwrap() else {
            return;
        };
        assert_eq!(detail_guid(&path), None);
        // a reparse point can replace an ordinary entry between the path check and the open.
        let handle = open_handle(&path).unwrap();
        assert_eq!(guid_of(&handle), None);
    }
}

#[test]
fn native_queries_use_the_temporary_files_volume() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("query");
    std::fs::write(&file, b"test").unwrap();
    let handle = windows::open_for_query(dir.path(), false).unwrap();
    let guid = volume_guid(&windows::volume_path_of(&handle).unwrap()).unwrap();
    let facts = volume_at(&file).unwrap();
    assert_eq!(facts.volume, Some(VolumeId::WindowsGuid(guid.clone())));
    // the cached medium agrees with the disk ioctl, and a second read comes from the cache.
    let disk = disks::facts(&guid).unwrap_or_default();
    assert_eq!(medium_at(&file), Some(disk.solid_state.clone()));
    assert_eq!(facts.solid_state, disk.solid_state);
    assert_eq!(file_backed_at(&file), Some(disk.file_backed));
    assert_eq!(volume_at(&file), Some(facts.clone()));
    // a volume whose details are known starts no job. each tier ran once.
    assert!(detail_jobs(&[file]).is_empty());
    assert_eq!(CACHE.probes(&guid), (1, 1));
    println!("{facts:?}");
}

#[test]
fn targets_on_one_volume_share_one_query() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a");
    std::fs::write(&file, b"test").unwrap();
    let handle = windows::open_for_query(dir.path(), false).unwrap();
    let guid = volume_guid(&windows::volume_path_of(&handle).unwrap()).unwrap();
    let paths = [
        file.clone(),
        dir.path().to_path_buf(),
        dir.path().join("missing"),
    ];
    // one query at most: none when another test of this process already read the volume.
    let jobs = detail_jobs(&paths);
    assert!(jobs.len() <= 1);
    // claimed but not yet run: a second start for the same volume adds nothing.
    assert!(detail_jobs(&paths).is_empty());
    for job in jobs {
        job();
    }
    let facts = volume_at(&file).unwrap();
    assert_eq!(CACHE.probes(&guid).1, 1);
    println!("{facts:?}");
}
