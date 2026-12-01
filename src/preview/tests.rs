use super::*;

fn count(paths: &[PathBuf], recursive: bool, excludes: &[String]) -> Summary {
    summed(paths, recursive, excludes, false)
}

/// the assessed summary, after checking that a walk without assessments counts the same.
fn summed(paths: &[PathBuf], recursive: bool, excludes: &[String], allow: bool) -> Summary {
    let mut assessed = total(&summarize(paths, recursive, excludes, allow, true));
    let counted = total(&summarize(paths, recursive, excludes, allow, false));
    assert!(counted.assessments.is_empty());
    let assessments = std::mem::take(&mut assessed.assessments);
    assert_eq!(assessed, counted);
    assessed.assessments = assessments;
    assessed
}

#[test]
fn empty_summary_lines() {
    assert_eq!(Summary::default().lines(1), ["nothing to erase, 1 pass"]);
}

#[test]
fn summary_names_only_what_is_there() {
    let summary = Summary {
        files: 1,
        bytes: 7,
        ..Summary::default()
    };
    assert_eq!(summary.lines(1), ["1 file, 7 bytes, 1 pass"]);
    let summary = Summary {
        dirs: 1,
        links: 2,
        ..Summary::default()
    };
    assert_eq!(summary.lines(3), ["1 directory, 2 links, 3 passes"]);
}

#[test]
fn exclusions_alone_do_not_mark_the_summary_unchecked() {
    let summary = Summary {
        files: 1,
        excluded: 1,
        kept_dirs: 1,
        ..Summary::default()
    };
    assert!(summary.incomplete());
    assert!(
        !summary
            .lines(1)
            .iter()
            .any(|line| line.contains("not checked"))
    );
}

#[test]
fn summary_lines_include_counters_and_incomplete_coverage() {
    let summary = Summary {
        files: 2,
        dirs: 3,
        links: 4,
        bytes: 1536,
        hard_linked: 5,
        skipped: 6,
        excluded: 7,
        kept_dirs: 8,
        refused: 9,
        unreadable: 10,
        other: 11,
        assessments: vec![EntryAssessment {
            path: PathBuf::from("entry"),
            assessment: Assessment::unknown(),
        }],
        ..Summary::default()
    };

    assert_eq!(
        summary.lines(1),
        [
            "2 files, 3 directories, 4 links, 1.5 kib, 1 pass",
            "5 hard-linked files: the other names lose their content too",
            "6 mount points or other filesystems skipped",
            "7 entries excluded by --exclude",
            "8 directories kept because of --exclude",
            "9 targets refused: a mount point or another filesystem",
            "10 unreadable entries",
            "11 special entries refused (fifos, sockets, devices, unsupported reparse points)",
            "the entries above were not checked for overwrite risks",
        ]
    );
}

#[test]
fn summary_does_not_present_conservative_verdicts_as_findings() {
    let summary = Summary {
        assessments: (0..1000)
            .map(|index| EntryAssessment {
                path: PathBuf::from(format!("entry-{index:02}")),
                assessment: Assessment::unknown(),
            })
            .collect(),
        coverage_limited: true,
        ..Summary::default()
    };
    assert_eq!(
        summary.lines(1),
        [
            "nothing to erase, 1 pass",
            "the entries above were not checked for overwrite risks"
        ]
    );
}

#[test]
fn counts_files_links_and_bytes_in_a_tree() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("sub")).unwrap();
    fs::write(tree.join("a.txt"), [0u8; 10]).unwrap();
    fs::write(tree.join("sub/b.txt"), [0u8; 20]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&tree, tree.join("link")).unwrap();

    let summary = count(std::slice::from_ref(&tree), true, &[]);

    assert_eq!(summary.files, 2);
    assert_eq!(summary.dirs, 2);
    assert_eq!(summary.bytes, 30);
    assert_eq!(summary.unreadable, 0);
    #[cfg(unix)]
    assert_eq!(summary.links, 1);
}

#[test]
fn without_recursive_only_the_top_level_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("a.txt"), [0u8; 10]).unwrap();

    let summary = count(std::slice::from_ref(&tree), false, &[]);

    assert_eq!(summary.dirs, 1);
    assert_eq!(summary.files, 0);
    assert_eq!(summary.assessments.len(), 1);
}

#[test]
fn excluded_entries_are_counted_and_not_walked() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("skip")).unwrap();
    fs::write(tree.join("a.log"), [0u8; 10]).unwrap();
    fs::write(tree.join("skip/b.txt"), [0u8; 20]).unwrap();
    fs::write(tree.join("c.txt"), [0u8; 30]).unwrap();
    let excludes = ["*.log".to_owned(), "skip".to_owned()];

    let summary = count(std::slice::from_ref(&tree), true, &excludes);

    assert_eq!(summary.excluded, 2);
    assert_eq!(summary.kept_dirs, 1);
    assert_eq!(summary.files, 1);
    assert_eq!(summary.dirs, 1);
    assert_eq!(summary.bytes, 30);
    let lines = summary.lines(1);
    assert!(
        lines
            .iter()
            .any(|line| line == "2 entries excluded by --exclude")
    );
    assert!(
        lines
            .iter()
            .any(|line| line == "1 directory kept because of --exclude")
    );
}

#[test]
fn command_line_argument_is_not_excluded() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("a.txt"), [0u8; 10]).unwrap();

    let summary = count(std::slice::from_ref(&tree), true, &["tree".to_owned()]);

    assert_eq!(summary.excluded, 0);
    assert_eq!(summary.dirs, 1);
    assert_eq!(summary.files, 1);
}

#[test]
fn without_exclusions_no_line_is_printed() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    fs::write(&file, [0u8; 10]).unwrap();

    let summary = count(std::slice::from_ref(&file), false, &[]);

    assert!(
        summary
            .lines(1)
            .iter()
            .all(|line| !line.contains("excluded"))
    );
}

#[cfg(unix)]
#[test]
fn hard_links_add_their_size_once() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    fs::write(&a, [0u8; 100]).unwrap();
    fs::hard_link(&a, &b).unwrap();

    let summary = count(&[a, b], false, &[]);

    assert_eq!(summary.hard_linked, 2);
    assert_eq!(summary.bytes, 100);
}

#[cfg(unix)]
#[test]
fn hard_links_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    fs::write(&a, b"data").unwrap();
    fs::hard_link(&a, &b).unwrap();

    let summary = count(std::slice::from_ref(&a), false, &[]);

    assert_eq!(summary.hard_linked, 1);
}

/// a tree with every kind of entry the walk treats differently: links (one dangling), hard links
/// inside and outside the tree, a fifo and an excluded directory. the prompt and the strict
/// confirmation use these counts.
#[cfg(unix)]
fn mixed_tree(root: &Path) -> PathBuf {
    use std::os::unix::fs::symlink;

    let tree = root.join("tree");
    fs::create_dir_all(tree.join("sub/deep")).unwrap();
    fs::create_dir(tree.join("skip")).unwrap();
    fs::write(tree.join("a.txt"), [0u8; 10]).unwrap();
    fs::write(tree.join("sub/b.txt"), [0u8; 20]).unwrap();
    fs::write(tree.join("skip/c.txt"), [0u8; 40]).unwrap();
    fs::hard_link(tree.join("a.txt"), tree.join("sub/deep/a-again.txt")).unwrap();
    fs::write(root.join("outside.txt"), [0u8; 80]).unwrap();
    fs::hard_link(root.join("outside.txt"), tree.join("outside-link.txt")).unwrap();
    symlink("/etc", tree.join("to-etc")).unwrap();
    symlink("missing", tree.join("dangling")).unwrap();
    nix::unistd::mkfifo(&tree.join("fifo"), nix::sys::stat::Mode::S_IRUSR).unwrap();
    tree
}

#[cfg(unix)]
#[test]
fn mixed_tree_counts_links_hard_links_specials_and_exclusions() {
    let dir = tempfile::tempdir().unwrap();
    let tree = mixed_tree(dir.path());
    let excludes = ["skip".to_owned()];

    for allow_protected in [false, true] {
        let summary = summed(
            std::slice::from_ref(&tree),
            true,
            &excludes,
            allow_protected,
        );

        // every visited entry is assessed; the excluded directory is not visited.
        assert_eq!(summary.assessments.len(), 10);
        assert_eq!(
            (summary.files, summary.dirs, summary.links, summary.other),
            (4, 3, 2, 1)
        );
        // the hard-linked file inside the tree adds its size once.
        assert_eq!((summary.bytes, summary.hard_linked), (110, 3));
        assert_eq!((summary.excluded, summary.kept_dirs), (1, 1));
        assert_eq!(
            (summary.skipped, summary.refused, summary.unreadable),
            (0, 0, 0)
        );
        assert!(!summary.depth_limited);
        // under root the hard-link rule may refuse files, unless protected paths are allowed.
        assert_eq!(
            summary.coverage_limited,
            erase::running_as_root() && !allow_protected
        );
        assert_eq!(summary.objects(), 9);
    }
}

/// a bind mount has the device id of its parent: only the mount table tells it apart. it is skipped
/// and its content is not counted. needs root to mount; without it the test is skipped locally.
#[cfg(target_os = "linux")]
#[test]
fn bind_mount_inside_a_tree_is_skipped_by_the_mount_table() {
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

    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    let mount = tree.join("mnt");
    fs::create_dir_all(&mount).unwrap();
    fs::write(tree.join("a.txt"), [0u8; 10]).unwrap();
    fs::write(mount.join("inner.txt"), [0u8; 20]).unwrap();
    let mounted = Command::new("mount")
        .args(["--bind", "--"])
        .args([&mount, &mount])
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
    let _mounted = Mounted(mount.clone());
    let meta = fs::symlink_metadata(&mount).unwrap();
    assert_eq!(
        erase::device(&meta),
        erase::device(&fs::symlink_metadata(&tree).unwrap())
    );

    let summary = count(std::slice::from_ref(&tree), true, &[]);

    assert_eq!((summary.files, summary.dirs, summary.bytes), (1, 1, 10));
    assert_eq!((summary.skipped, summary.unreadable), (1, 0));
    // the mount point itself is refused when it is given as a target.
    let target = count(std::slice::from_ref(&mount), true, &[]);
    assert_eq!((target.refused, target.files), (1, 0));
}

#[cfg(target_os = "linux")]
#[test]
fn mount_point_given_as_target_is_refused() {
    let summary = count(&[PathBuf::from("/proc")], true, &[]);

    assert_eq!(summary.refused, 1);
    assert_eq!(summary.dirs, 0);
    assert_eq!(summary.files, 0);
    assert!(
        summary
            .lines(1)
            .iter()
            .any(|line| line.starts_with("1 target refused"))
    );
}

#[test]
fn missing_path_is_unreadable() {
    let dir = tempfile::tempdir().unwrap();

    let summary = count(&[dir.path().join("missing")], false, &[]);

    assert_eq!(summary.unreadable, 1);
}

#[test]
fn placeholder_counts_stay_out_of_the_json_and_add_up() {
    let parts = [
        Summary {
            files: 1,
            placeholders: 1,
            ..Summary::default()
        },
        Summary {
            files: 2,
            placeholders: 2,
            ..Summary::default()
        },
    ];
    let total = total(&parts);
    assert_eq!(total.placeholders, 3);
    assert!(!to_json(&[PathBuf::from("a")], 1, &total).contains("placeholder"));
    assert!(
        total
            .lines(1)
            .iter()
            .all(|line| !line.contains("placeholder"))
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
    // --explain counts the same files as the warning.
    assert!(assessment.placeholder_file());
    let explained = counted
        .assessments
        .iter()
        .filter(|entry| entry.assessment.placeholder_file())
        .count();
    assert_eq!(explained, 1);
}

#[test]
fn json_summary_is_one_object_with_every_count() {
    let total = Summary {
        files: 2,
        dirs: 1,
        bytes: 30,
        ..Summary::default()
    };

    let json = to_json(&[PathBuf::from("a\"b")], 1, &total);

    assert_eq!(
        json,
        r#"{"schema_version":1,"paths":["a\"b"],"assessments":[],"assessment_coverage":"visited_entries","passes":1,"files":2,"dirs":1,"links":0,"bytes":30,"hard_linked":0,"skipped":0,"refused":0,"unreadable":0,"other":0,"excluded":0,"kept_dirs":0,"objects":3}"#
    );
}

#[cfg(unix)]
#[test]
fn json_summary_keeps_non_utf8_paths_distinct_without_filesystem_access() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let paths = [
        PathBuf::from("plain.txt"),
        PathBuf::from(OsStr::from_bytes(b"a\xffb")),
        PathBuf::from(OsStr::from_bytes(b"a\xfeb")),
    ];

    let json = to_json(&paths, 1, &Summary::default());

    assert!(json.starts_with(
        "{\"schema_version\":1,\"paths\":[\"plain.txt\",\"a\u{fffd}b\",\"a\u{fffd}b\"]"
    ));
    assert!(json.contains("\"path_bytes\":[null,\"61ff62\",\"61fe62\"]"));
}

#[test]
fn human_bytes_picks_a_unit() {
    assert_eq!(human_bytes(1), "1 byte");
    assert_eq!(human_bytes(512), "512 bytes");
    assert_eq!(human_bytes(1536), "1.5 kib");
    assert_eq!(human_bytes(3 * 1024 * 1024), "3.0 mib");
}
