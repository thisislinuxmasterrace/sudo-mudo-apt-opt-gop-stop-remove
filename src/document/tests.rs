use super::*;
use crate::assessment::known_copies::{CloudState, GitCopy, GitScope, KnownCopies, KnownCopy};
use crate::assessment::report::TargetReport;
use crate::assessment::target::{Journal, Os, TargetFacts, TargetKind, TargetVolume};
use crate::copies::git::Remote;
use crate::preview::Summary;
use crate::storage::{Layers, Medium};
use crate::wipe::facts::JournalMode;
use target::push_copy;

fn args(list: &[&str]) -> Vec<OsString> {
    std::iter::once("mudo")
        .chain(list.iter().copied())
        .map(OsString::from)
        .collect()
}

#[test]
fn json_is_found_anywhere_before_the_end_of_options() {
    assert!(asked(args(&["apt", "--json", "opt"])));
    assert!(asked(args(&[
        "apt", "opt", "gop", "stop", "remove", "x", "--json"
    ])));
    assert!(!asked(args(&[
        "apt", "opt", "gop", "stop", "remove", "--", "--json"
    ])));
    assert!(!asked(args(&["--jsonx", "--json=1"])));
    // the program name itself is never an argument.
    assert!(!asked(vec![OsString::from("--json")]));
}

#[test]
fn the_outcome_follows_the_exit_code() {
    let outcome =
        |code, dry_run, interrupted| Outcome::of(code, Mode::Erase, dry_run, interrupted).as_str();
    assert_eq!(outcome(0, true, false), "previewed");
    assert_eq!(outcome(0, false, false), "done");
    assert_eq!(outcome(1, true, false), "refused");
    assert_eq!(outcome(2, false, false), "usage_error");
    assert_eq!(outcome(3, false, false), "declined");
    assert_eq!(outcome(4, false, false), "incomplete");
    assert_eq!(outcome(4, false, true), "interrupted");
    let check = |code| Outcome::of(code, Mode::Check, false, false).as_str();
    assert_eq!(check(0), "none_found");
    assert_eq!(check(5), "found");
    assert_eq!(check(6), "not_fully_checked");
    assert_eq!(check(1), "refused");
    assert_eq!(check(2), "usage_error");
}

#[test]
fn the_exit_code_is_read_back_from_exit_code_values() {
    for code in [0, 1, 2, 3, 4, 5, 6] {
        assert_eq!(number(ExitCode::from(code)), code);
    }
}

#[test]
fn a_refusal_is_one_line_with_empty_targets_and_null_totals() {
    let document = Document {
        mode: Mode::Erase,
        errors: vec![ErrorRecord {
            code: Code::ProtectedPath,
            path: Some(PathBuf::from("/etc")),
            message: "/etc: refusing to erase a protected system path".to_owned(),
            help: None,
        }],
        ..Document::EMPTY
    };
    assert_eq!(
        document.render(1),
        format!(
            "{{\"schema_version\":2,\"tool_version\":\"{}\",\"mode\":\"erase\",\"dry_run\":false,\"outcome\":\"refused\",\"exit_code\":1,\"targets\":[],\"totals\":null,\"errors\":[{{\"code\":\"protected_path\",\"path\":\"/etc\",\"message\":\"/etc: refusing to erase a protected system path\",\"help\":null}}]}}",
            env!("CARGO_PKG_VERSION")
        )
    );
}

#[test]
fn an_error_before_the_mode_has_no_path_and_keeps_its_help() {
    let document = Document {
        errors: vec![ErrorRecord {
            code: Code::WrongWords,
            path: None,
            message: "all five words are required, in this order".to_owned(),
            help: Some("sudo mudo apt opt gop stop remove --help".to_owned()),
        }],
        ..Document::EMPTY
    };
    let text = document.render(2);
    assert!(text.contains("\"mode\":\"none\""), "{text}");
    assert!(text.contains("\"outcome\":\"usage_error\""), "{text}");
    assert!(
        text.contains(
            "{\"code\":\"wrong_words\",\"path\":null,\"message\":\"all five words are required, in this order\",\"help\":\"sudo mudo apt opt gop stop remove --help\"}"
        ),
        "{text}"
    );
}

fn rotational_dir() -> TargetFacts {
    TargetFacts {
        kind: TargetKind::Dir,
        link: None,
        volume: TargetVolume {
            filesystem: Some("ext4".to_owned()),
            mount: Some(PathBuf::from("/srv")),
            medium: Medium::Rotational,
            journal: Journal::Mode(JournalMode::Ordered),
            layers: Some(Layers::default()),
            ..TargetVolume::unread(Os::Linux)
        },
    }
}

#[test]
fn a_target_has_every_field_of_the_schema_in_order() {
    let summary = Summary {
        files: 3,
        dirs: 1,
        bytes: 30,
        excluded: 1,
        ..Summary::default()
    };
    let known = KnownCopies {
        copies: vec![
            KnownCopy::Git(GitCopy {
                root: PathBuf::from("/srv"),
                erased_with_target: false,
                tracked: Some(true),
                staged: Some(false),
                in_history: None,
                remote: Remote::Unknown,
                scope: GitScope::Tree { files: Some(37) },
            }),
            KnownCopy::Cloud {
                count: 2,
                state: CloudState::MayRecall,
            },
        ],
        ..KnownCopies::default()
    };
    let report = TargetReport::from_facts(
        Path::new("/srv/keys"),
        rotational_dir(),
        &summary,
        known.found(),
        Vec::new(),
    );
    let mut out = String::new();
    let mut target = Target::erase(&report, &summary, &known);
    target.write(&mut out);
    let fields = [
        "{\"path\":\"/srv/keys\",\"kind\":\"dir\"",
        ",\"counts\":{\"files\":3,\"dirs\":1,\"links\":0,\"other\":0,\"bytes\":30}",
        ",\"coverage\":{\"complete\":false,\"excluded\":1,\"kept_dirs\":0,\"skipped_mounts\":0,\"refused\":0,\"unreadable\":0,\"special\":0,\"depth_limited\":false}",
        ",\"hard_linked\":0",
        ",\"verdict\":{\"level\":\"in_place\",\"causes\":[\"rotational\"]}",
        ",\"facts\":{\"filesystem\":\"ext4\",\"mount\":\"/srv\",\"medium\":\"rotational\",\"compression\":\"unknown\",\"encryption\":\"not_checked\",\"protection\":null,",
        "\"journal\":\"ordered\",\"lvm\":false,\"key\":null}",
        ",\"copies\":[{\"kind\":\"git\",\"root\":\"/srv\",\"tracked\":true,\"staged\":false,\"in_history\":null,\"erased_with_target\":false,\"files\":37,\"remote\":\"unknown\",\"fails\":true},{\"kind\":\"cloud\",\"count\":2,\"state\":\"may_recall\",\"fails\":true}]",
        ",\"not_checked\":[\"excluded_entries\",\"git_clones_and_forks\",\"earlier_versions_in_free_space\",\"backup_tools\",\"swap\"]",
        ",\"could_not_check\":[],\"result\":null}",
    ];
    let mut rest = out.as_str();
    for field in fields {
        let at = rest
            .find(field)
            .unwrap_or_else(|| panic!("{field} missing in {out}"));
        rest = &rest[at + field.len()..];
    }
    assert!(rest.is_empty(), "{out}");

    target.result = Some(TargetResult::Erase(RunResult {
        erased: 3,
        removed: 1,
        read_back: Some((3, 0)),
        ..RunResult::default()
    }));
    out.clear();
    target.write(&mut out);
    assert!(
        out.ends_with(&format!(
            ",\"result\":{{\"erased\":3,\"removed\":1,\"kept\":0,\"failed\":0,\"names_at_reboot\":0,\"read_back\":{{\"match\":3,\"mismatch\":0,\"cache_dropped\":{}}}}}}}",
            cfg!(target_os = "linux")
        )),
        "{out}"
    );
}

#[test]
fn devices_and_free_space_have_their_own_simple_targets() {
    let mut out = String::new();
    Target::device(Path::new("/dev/sdx"), false, 4096).write(&mut out);
    assert_eq!(
        out,
        "{\"path\":\"/dev/sdx\",\"kind\":\"device\",\"counts\":{\"bytes\":4096},\"result\":null}"
    );
    out.clear();
    let mut free = Target::free_space(Path::new("/home"), None, None, &[]);
    free.result = Some(TargetResult::FreeSpace { written: 7 });
    free.write(&mut out);
    assert_eq!(
        out,
        "{\"path\":\"/home\",\"kind\":\"free_space\",\"free_bytes\":null,\"result\":{\"written\":7}}"
    );
}

#[test]
fn free_space_keeps_logical_lengths_and_every_unanswered_probe() {
    use crate::assessment::not_checked::CouldNotCheck as Gap;
    let mut out = String::new();
    let partial = crate::copies::TrashUsage {
        files: 2,
        bytes: 42,
        incomplete: true,
    };
    Target::free_space(
        Path::new("folder"),
        Some(25),
        Some(&partial),
        &[Gap::BtrfsSnapshots, Gap::Trash],
    )
    .write(&mut out);
    let target: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(target["free_bytes"], 25);
    assert_eq!(
        target["trash"],
        serde_json::json!({"files":2,"logical_bytes":42,"incomplete":true})
    );
    assert_eq!(
        target["could_not_check"],
        serde_json::json!(["btrfs_snapshots", "trash"])
    );
}

#[test]
fn desktop_metadata_identifies_entries_separately_from_being_inside_the_trash() {
    let root = PathBuf::from("trash");
    let copies = [
        KnownCopy::Trash { root: root.clone() },
        KnownCopy::TrashEntry {
            parent: (0, 1),
            root,
            path: PathBuf::from("old"),
            date: None,
        },
        KnownCopy::Thumbnail {
            parent: (0, 1),
            path: PathBuf::from("ab.png"),
        },
    ];
    let expected = [
        serde_json::json!({"kind":"trash","root":"trash","fails":false}),
        serde_json::json!({"kind":"trash","root":"trash","path":"old","trashed_on":null,"fails":true}),
        serde_json::json!({"kind":"thumbnail","path":"ab.png","fails":true}),
    ];
    for (copy, expected) in copies.iter().zip(expected) {
        let mut out = String::new();
        push_copy(&mut out, copy);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&out).unwrap(),
            expected
        );
    }
}

#[cfg(unix)]
#[test]
fn paths_that_are_not_utf8_keep_their_bytes_everywhere() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let odd = Path::new(OsStr::from_bytes(b"/a\xffb"));
    let document = Document {
        errors: vec![ErrorRecord {
            code: Code::NotFound,
            path: Some(odd.to_path_buf()),
            message: "x".to_owned(),
            help: None,
        }],
        ..Document::EMPTY
    };
    assert!(
        document
            .render(1)
            .contains("\"path\":\"/a\u{fffd}b\",\"path_bytes\":\"2f61ff62\"")
    );
    let known = KnownCopies {
        copies: vec![KnownCopy::Sync {
            root: odd.to_path_buf(),
            provider: crate::copies::sync::Provider::Syncthing,
        }],
        ..KnownCopies::default()
    };
    let report = TargetReport::from_facts(
        odd,
        rotational_dir(),
        &Summary::default(),
        crate::assessment::not_checked::Found::default(),
        Vec::new(),
    );
    let mut out = String::new();
    Target::erase(&report, &Summary::default(), &known).write(&mut out);
    assert!(out.starts_with("{\"path\":\"/a\u{fffd}b\",\"path_bytes\":\"2f61ff62\""));
    assert!(out.contains(
        "\"root\":\"/a\u{fffd}b\",\"root_bytes\":\"2f61ff62\",\"provider\":\"syncthing\""
    ));
}

#[test]
fn a_git_copy_of_a_file_has_no_files_count_and_an_erased_repository_says_little() {
    let mut out = String::new();
    push_copy(
        &mut out,
        &KnownCopy::Git(GitCopy {
            root: PathBuf::from("/home/ann/proj"),
            erased_with_target: false,
            tracked: Some(true),
            staged: Some(false),
            in_history: Some(true),
            remote: Remote::Seen,
            scope: GitScope::File,
        }),
    );
    assert_eq!(
        out,
        "{\"kind\":\"git\",\"root\":\"/home/ann/proj\",\"tracked\":true,\"staged\":false,\"in_history\":true,\"erased_with_target\":false,\"remote\":\"seen\",\"fails\":true}"
    );
    out.clear();
    push_copy(
        &mut out,
        &KnownCopy::Git(GitCopy::erased(
            PathBuf::from("/home/ann/proj"),
            GitScope::Tree { files: None },
        )),
    );
    assert_eq!(
        out,
        "{\"kind\":\"git\",\"root\":\"/home/ann/proj\",\"tracked\":null,\"staged\":null,\"in_history\":null,\"erased_with_target\":true,\"files\":null,\"remote\":\"unknown\",\"fails\":false}"
    );
}
