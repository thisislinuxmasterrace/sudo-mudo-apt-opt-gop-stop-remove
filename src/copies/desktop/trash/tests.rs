use super::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

struct Trash {
    temp: tempfile::TempDir,
    root: Directory,
    uid: u32,
    dev: u64,
}

fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

fn regular(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    mode(path, 0o600);
}

impl Trash {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        mode(temp.path(), 0o700);
        for name in ["info", "files"] {
            let path = temp.path().join(name);
            fs::create_dir(&path).unwrap();
            mode(&path, 0o700);
        }
        let uid = nix::unistd::geteuid().as_raw();
        let root = Directory::open(temp.path(), uid).unwrap();
        let (dev, _) = root.identity().unwrap();
        Self {
            temp,
            root,
            uid,
            dev,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.temp.path().join(name)
    }

    fn record(&self, name: &str, path: &str) {
        let bytes = format!("[Trash Info]\nPath={path}\n");
        regular(
            &self.path(&format!("info/{name}.trashinfo")),
            bytes.as_bytes(),
        );
    }

    fn entry(&self, name: &str, path: &str) {
        self.record(name, path);
        regular(&self.path(&format!("files/{name}")), b"data");
    }

    fn home(&self, budget: &mut Budget) -> Index {
        index(
            &self.root,
            Path::new("/data/Trash"),
            Path::new("/data"),
            false,
            self.uid,
            budget,
        )
    }
}

#[test]
fn home_keeps_distinct_entries_per_exact_path_and_preserves_name_bytes() {
    let trash = Trash::new();
    trash.entry("second", "/old/a%20b%ff");
    let info = OsStr::from_bytes(b"info/a\xff.trashinfo");
    let file = OsStr::from_bytes(b"files/a\xff");
    regular(
        &trash.temp.path().join(info),
        b"[Trash Info]\nPath=/old/a%20b%FF\nDeletionDate=2025-11-02T03:04:05\n",
    );
    regular(&trash.temp.path().join(file), b"");
    trash.record("folder", "folder%2Fchild");
    fs::create_dir(trash.path("files/folder")).unwrap();
    regular(&trash.path("info/unrelated"), b"ignored");

    let result = trash.home(&mut Budget::default());
    assert!(!result.incomplete);
    assert!(result.unverified.is_empty());
    assert_eq!(result.entries.len(), 2);
    let key = Path::new(OsStr::from_bytes(b"/old/a b\xff"));
    assert_eq!(
        result.entries[key],
        [
            Item {
                path: Path::new("/data/Trash").join(file),
                date: Some("2025-11-02".into()),
            },
            Item {
                path: "/data/Trash/files/second".into(),
                date: None,
            },
        ]
    );
    let folder = &result.entries[Path::new("/data/folder/child")];
    assert_eq!(folder[0].path, Path::new("/data/Trash/files/folder"));
}

#[test]
fn a_volume_record_must_stay_below_the_mount_point_after_decoding() {
    let trash = Trash::new();
    trash.entry("relative", "a%2fb");
    trash.entry("absolute", "/mnt/data/c");
    let lookup = |location: &str| {
        index(
            &trash.root,
            Path::new(location),
            Path::new("/mnt/data"),
            true,
            trash.uid,
            &mut Budget::default(),
        )
    };
    for location in ["/mnt/data/.Trash/1000", "/mnt/data/.Trash-1000"] {
        let result = lookup(location);
        assert_eq!(result.entries.len(), 2);
        assert_eq!(
            result.entries[Path::new("/mnt/data/a/b")][0].path,
            Path::new(location).join("files/relative")
        );
        assert!(result.entries.contains_key(Path::new("/mnt/data/c")));
        assert!(!result.incomplete);
    }
    for (name, value) in [
        ("sibling", "%2fmnt/data2/c"),
        ("mount", "/mnt/data"),
        ("escape", "child/%2e%2e/c"),
        ("absolute-escape", "/mnt/data/../c"),
    ] {
        trash.entry(name, value);
    }
    let result = lookup("/mnt/data/.Trash-1000");
    assert!(result.incomplete);
    assert_eq!(result.entries.len(), 2);
}

#[test]
fn missing_payloads_and_unsafe_names_only_affect_the_decoded_original() {
    for name in ["missing", "", ".", ".."] {
        let trash = Trash::new();
        trash.record(name, "old%20name");
        let result = trash.home(&mut Budget::default());
        assert!(!result.incomplete);
        assert_eq!(result.unverified, HashSet::from(["/data/old name".into()]));
        assert!(result.entries.is_empty());
    }
}

#[test]
fn a_stale_record_does_not_hide_verified_matches_for_the_same_path() {
    let trash = Trash::new();
    trash.record("missing", "/old");
    trash.entry("present", "/old");
    trash.entry("unrelated", "/other");
    let result = trash.home(&mut Budget::default());
    assert!(!result.incomplete);
    assert_eq!(result.unverified, HashSet::from(["/old".into()]));
    let items = &result.entries[Path::new("/old")];
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].path, Path::new("/data/Trash/files/present"));
    assert!(result.entries.contains_key(Path::new("/other")));
}

#[test]
fn malformed_or_unsafe_records_leave_the_whole_index_incomplete() {
    let trash = Trash::new();
    trash.entry("good", "/good");
    trash.entry("malformed", "/bad%");
    trash.entry("writable", "/bad");
    mode(&trash.path("info/writable.trashinfo"), 0o666);
    let result = trash.home(&mut Budget::default());
    assert!(result.incomplete);
    assert!(result.unverified.is_empty());
    assert_eq!(result.entries.len(), 1);
    assert!(result.entries.contains_key(Path::new("/good")));
}

#[test]
fn linked_records_leave_the_whole_index_incomplete() {
    let trash = Trash::new();
    regular(&trash.path("record"), b"[Trash Info]\nPath=/old\n");
    for name in ["symlink", "hardlink"] {
        regular(&trash.path(&format!("files/{name}")), b"data");
    }
    symlink("../record", trash.path("info/symlink.trashinfo")).unwrap();
    fs::hard_link(trash.path("record"), trash.path("info/hardlink.trashinfo")).unwrap();
    let result = trash.home(&mut Budget::default());
    assert!(result.incomplete);
    assert!(result.unverified.is_empty());
    assert!(result.entries.is_empty());
}

#[test]
fn unsupported_payloads_only_affect_their_originals() {
    let trash = Trash::new();
    trash.record("link", "/linked");
    regular(&trash.path("files/target"), b"data");
    symlink("target", trash.path("files/link")).unwrap();
    trash.record("fifo", "/fifo");
    nix::unistd::mkfifo(&trash.path("files/fifo"), nix::sys::stat::Mode::S_IRWXU).unwrap();

    let result = trash.home(&mut Budget::default());
    assert!(!result.incomplete);
    assert_eq!(
        result.unverified,
        HashSet::from(["/linked".into(), "/fifo".into()])
    );
    assert!(result.entries.is_empty());
}

#[test]
fn a_missing_or_redirected_directory_is_incomplete() {
    for name in ["info", "files"] {
        let trash = Trash::new();
        trash.entry("valid", "/old");
        fs::rename(trash.path(name), trash.path("moved")).unwrap();
        assert!(trash.home(&mut Budget::default()).incomplete);
        symlink("moved", trash.path(name)).unwrap();
        let result = trash.home(&mut Budget::default());
        assert!(result.incomplete);
        assert!(result.entries.is_empty());
        let totals = usage(&trash.root, trash.dev, trash.uid, &mut Budget::default());
        assert_eq!(totals.incomplete, name == "files");
        assert_eq!(totals.files, u64::from(name == "info"));
    }
}

#[test]
fn payloads_must_belong_to_the_user() {
    let trash = Trash::new();
    trash.entry("item", "/old");
    let other = trash.uid ^ 1;
    let result = index(
        &trash.root,
        Path::new("/data/Trash"),
        Path::new("/data"),
        false,
        other,
        &mut Budget::default(),
    );
    assert!(!result.incomplete);
    assert_eq!(result.unverified, HashSet::from(["/old".into()]));
    assert!(result.entries.is_empty());
    let totals = usage(&trash.root, trash.dev, other, &mut Budget::default());
    assert!(totals.incomplete);
    assert_eq!(totals.files, 0);
    assert_eq!(totals.bytes, 0);
}

#[test]
fn oversized_directory_prefixes_are_rejected_before_indexing() {
    let trash = Trash::new();
    trash.entry("one", "relative");
    let long = format!("/{}", "x".repeat(libc::PATH_MAX as usize));
    for (location, base) in [(&long[..], "/data"), ("/data/Trash", &long[..])] {
        let result = index(
            &trash.root,
            Path::new(location),
            Path::new(base),
            false,
            trash.uid,
            &mut Budget::default(),
        );
        assert!(result.incomplete);
        assert!(result.entries.is_empty());
    }
}

#[test]
fn an_expired_scan_is_incomplete_for_both_queries() {
    let trash = Trash::new();
    trash.entry("one", "/one");
    let mut budget = Budget {
        deadline: Instant::now(),
        ..Budget::default()
    };
    let result = trash.home(&mut budget);
    assert!(result.incomplete && result.entries.is_empty());
    let totals = usage(&trash.root, trash.dev, trash.uid, &mut budget);
    assert!(totals.incomplete && totals.files == 0);
}

#[test]
fn the_entry_limit_includes_unrelated_names_and_spans_roots() {
    let trash = Trash::new();
    regular(&trash.path("info/other"), b"");
    let mut budget = Budget {
        entries: 1,
        ..Budget::default()
    };
    assert!(!trash.home(&mut budget).incomplete);
    let second = Trash::new();
    second.entry("valid", "/old");
    let result = second.home(&mut budget);
    assert!(result.incomplete);
    assert!(result.entries.is_empty());
}

#[test]
fn the_byte_limit_covers_malformed_records_across_roots() {
    let trash = Trash::new();
    let second = Trash::new();
    second.entry("valid", "/old");
    let mut budget = Budget {
        bytes: RECORD_BYTES + 1,
        ..Budget::default()
    };
    let path = trash.path("info/invalid.trashinfo");
    regular(&path, &vec![b'a'; RECORD_BYTES + 1]);
    assert!(trash.home(&mut budget).incomplete);
    assert_eq!(budget.bytes, RECORD_BYTES + 1);
    regular(&path, &vec![b'a'; RECORD_BYTES]);
    assert!(trash.home(&mut budget).incomplete);
    assert_eq!(budget.bytes, 1);
    let result = second.home(&mut budget);
    assert!(result.incomplete);
    assert!(result.entries.is_empty());
}

#[test]
fn usage_counts_only_direct_regular_files_on_the_selected_volume() {
    let trash = Trash::new();
    regular(&trash.path("files/one"), b"12345");
    mode(&trash.path("files/one"), 0o000);
    regular(&trash.path("files/empty"), b"");
    fs::create_dir(trash.path("files/dir")).unwrap();
    regular(&trash.path("files/dir/nested"), b"ignored");
    symlink("one", trash.path("files/link")).unwrap();
    let count = |dev| usage(&trash.root, dev, trash.uid, &mut Budget::default());
    assert_eq!(
        count(trash.dev),
        Usage {
            files: 2,
            bytes: 5,
            incomplete: false,
        }
    );
    assert_eq!(count(trash.dev ^ 1), Usage::default());
}

#[test]
fn usage_counts_the_logical_length_of_a_sparse_file_for_each_hard_link() {
    let trash = Trash::new();
    let path = trash.path("files/sparse");
    let len = 128 * 1024 + 1;
    fs::File::create(&path).unwrap().set_len(len).unwrap();
    fs::hard_link(&path, trash.path("files/second")).unwrap();
    assert_eq!(
        usage(&trash.root, trash.dev, trash.uid, &mut Budget::default()),
        Usage {
            files: 2,
            bytes: 2 * len,
            incomplete: false,
        }
    );
}

#[test]
fn partial_usage_preserves_verified_files() {
    let trash = Trash::new();
    trash.entry("one", "/one");
    trash.entry("two", "/two");
    let mut budget = Budget {
        entries: 1,
        ..Budget::default()
    };
    let totals = usage(&trash.root, trash.dev, trash.uid, &mut budget);
    assert!(totals.incomplete);
    assert_eq!(totals.files, 1);
    assert_eq!(totals.bytes, 4);
}
