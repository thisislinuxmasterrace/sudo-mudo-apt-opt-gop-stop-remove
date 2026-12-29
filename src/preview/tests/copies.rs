//! what the walk records for the copies pass: the repositories and syncthing folders inside a
//! tree, and its cloud placeholders.

use super::*;

#[cfg(target_os = "linux")]
#[test]
fn hard_links_share_the_byte_count_but_each_target_checks_its_own_blocks() {
    let mut walk = Walk {
        recursive: true,
        refuse_hard_links: false,
        assess: false,
        excludes: &[],
        seen: HashSet::new(),
        names: HashMap::new(),
        mounts: MountTable::read(),
        shared: true,
    };
    for bytes in [100, 0] {
        let mut summary = Summary::default();
        assert!(walk.count_link(&mut summary, Some((8, 42)), 2, 100));
        assert!(!walk.count_link(&mut summary, Some((8, 42)), 2, 100));
        assert_eq!(summary.bytes, bytes);
        assert_eq!(walk.names.get(&(8, 42)), Some(&(2, 2)));
        walk.names.clear();
    }
}

#[test]
fn the_walk_remembers_repositories_and_syncthing_folders_inside_the_tree() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    for sub in [".git/objects", "own/.git", "kept/.git", "shared/.stfolder"] {
        fs::create_dir_all(tree.join(sub)).unwrap();
    }
    for sub in ["linked", "plain"] {
        fs::create_dir_all(tree.join(sub)).unwrap();
    }
    fs::write(
        tree.join("linked/.git"),
        b"gitdir: /elsewhere/.git/worktrees/linked\n",
    )
    .unwrap();
    // a marker is a directory; a file of that name is not one.
    fs::write(tree.join("plain/.stfolder"), b"").unwrap();
    let excludes = ["kept/.git".to_owned()];

    let parts = summarize(std::slice::from_ref(&tree), true, &excludes, false, false);

    let mut repositories = parts[0].repositories.clone();
    repositories.sort_by(|a, b| a.root.cmp(&b.root));
    let repository = |name: &str, history_erased| NestedRepository {
        root: if name.is_empty() {
            tree.clone()
        } else {
            tree.join(name)
        },
        history_erased,
    };
    assert_eq!(
        repositories,
        [
            repository("", true),
            repository("kept", false),
            repository("linked", false),
            repository("own", true),
        ]
    );
    assert_eq!(parts[0].sync_markers, [tree.join("shared")]);
    // the totals add up counts only; the copies pass reads these per target.
    assert!(total(&parts).repositories.is_empty());
}

#[test]
fn placeholder_and_efs_counts_add_up_and_stay_out_of_the_summary() {
    let parts = [
        Summary {
            files: 1,
            placeholders: 1,
            efs: 1,
            ..Summary::default()
        },
        Summary {
            files: 2,
            placeholders: 2,
            efs: 1,
            ..Summary::default()
        },
    ];
    let total = total(&parts);
    assert_eq!(total.placeholders, 3);
    assert_eq!(total.efs, 2);
    assert!(
        total
            .lines(1)
            .iter()
            .all(|line| !line.contains("placeholder") && !line.contains("efs"))
    );
}

#[test]
fn ordinary_files_are_not_counted_as_placeholders() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("file"), b"data").unwrap();
    let summary = count(&[dir.path().to_path_buf()], true, &[]);
    assert_eq!(summary.files, 1);
    assert_eq!(summary.placeholders, 0);
}

/// an offline file is counted once; an excluded one is not walked, so it is not counted.
#[cfg(windows)]
#[test]
fn offline_files_are_counted_unless_excluded() {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE, SetFileAttributesW,
    };

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("offline");
    std::fs::write(&file, b"metadata probe").unwrap();
    std::fs::write(dir.path().join("plain"), b"local").unwrap();
    let wide = crate::platform::windows::wide_nul(file.as_os_str());
    // safety: wide is nul-terminated, and the path belongs to the disposable test directory.
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_OFFLINE) },
        0
    );
    let meta = std::fs::symlink_metadata(&file).unwrap();
    let flags = crate::storage::placeholder_of(&meta);
    let counted = count(&[dir.path().to_path_buf()], true, &[]);
    let excluded = count(&[dir.path().to_path_buf()], true, &["offline".to_owned()]);
    let (_, assessment) = crate::assessment::Assessment::capture(&file).unwrap();
    // safety: reset the same disposable file so the temporary directory can be removed normally.
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_NORMAL) },
        0
    );
    assert!(flags.offline);
    assert_eq!(counted.files, 2);
    assert_eq!(counted.placeholders, 1);
    assert_eq!(excluded.placeholders, 0);
    assert!(
        assessment.filesystem().is_some(),
        "capture still reports facts"
    );
    assert!(assessment.placeholder().offline);
    // the assessment of each entry counts the same files as the summary.
    assert!(assessment.placeholder_file());
    let explained = counted
        .assessments
        .iter()
        .filter(|entry| entry.assessment.placeholder_file())
        .count();
    assert_eq!(explained, 1);
}
