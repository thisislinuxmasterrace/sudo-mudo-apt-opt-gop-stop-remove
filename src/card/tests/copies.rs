//! incomplete copy checks and the editor backups that this run erases too.

use super::*;

#[test]
fn warnings_do_not_promise_that_a_synced_copy_survives() {
    let summary = Summary {
        files: 1,
        placeholders: 1,
        ..Summary::default()
    };
    let copies = KnownCopies {
        copies: vec![
            KnownCopy::Sync {
                root: PathBuf::from("Dropbox"),
                provider: Provider::Dropbox,
            },
            KnownCopy::Cloud {
                count: 1,
                state: CloudState::NoLocalData,
            },
        ],
        ..KnownCopies::default()
    };
    let card = card(vec![target(
        Path::new("Dropbox/photo"),
        &summary,
        TargetKind::File,
        TargetVolume::unread(Os::Macos),
        copies,
    )]);
    let lines = text(&card, Mode::Question, Some(80));
    assert!(lines.contains("may delete the file online"), "{lines}");
    assert!(
        lines.contains("deleted files and earlier versions"),
        "{lines}"
    );
    assert_eq!(
        card.still_there()[0].1,
        ["possible dropbox copies", "possible cloud copies"]
    );
}

fn windows_check<'a>(path: &'a Path, summary: &'a Summary, kind: TargetKind) -> Card<'a> {
    let facts = TargetFacts {
        kind,
        link: None,
        volume: TargetVolume::unread(Os::Windows),
    };
    let copies = known_copies::Pass::default().find(path, &facts, summary);
    card(vec![target(path, summary, kind, facts.volume, copies)]).for_check()
}

#[test]
fn a_missing_windows_directory_does_not_restore_backups_from_the_walk() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("gone");
    let summary = Summary {
        dirs: 1,
        files: 2,
        backups: vec![path.join("notes~")],
        ..Summary::default()
    };
    let card = windows_check(&path, &summary, TargetKind::Dir);
    let target = &card.targets[0];
    assert!(target.copies.copies.is_empty());
    assert!(!target.copies.ran.editor_backups);
    let gaps = target.report.could_not_check_codes();
    assert!(gaps.contains(&"path_copies"));
    let gap = Ending::NotFullyChecked(vec![
        "git, editor backups and sync folders (path could not be checked)".to_owned(),
    ]);
    for kind in ["git", "editor_backup", "sync"] {
        assert_eq!(card.check(&[kind]).ending(), gap);
    }
    assert_eq!(card.check(&["git", "sync"]).ending(), gap);
    assert_eq!(card.check(&["shared_blocks"]).ending(), Ending::NoneFound);
}

#[test]
fn a_refused_windows_placeholder_counts_even_when_path_checks_were_skipped() {
    let summary = Summary {
        other: 1,
        refused_placeholders: 1,
        ..Summary::default()
    };
    let card = windows_check(Path::new("notes"), &summary, TargetKind::File);
    assert!(matches!(
        card.check(&["git"]).ending(),
        Ending::NotFullyChecked(_)
    ));
    assert_eq!(card.check(&["git", "cloud"]).ending(), Ending::Found(1));
}

#[test]
fn path_checks_do_not_change_the_cloud_or_snapshot_results() {
    let summary = Summary {
        other: 1,
        ..Summary::default()
    };
    let check = |could_not_check| {
        card(vec![target(
            Path::new("notes"),
            &summary,
            TargetKind::File,
            TargetVolume::unread(Os::Windows),
            KnownCopies {
                could_not_check,
                ..KnownCopies::default()
            },
        )])
        .for_check()
    };
    let path_only = check(vec![CouldNotCheck::PathCopies]);
    let all = check(vec![
        CouldNotCheck::PathCopies,
        CouldNotCheck::Cloud,
        CouldNotCheck::ShadowCopies,
    ]);
    for (kind, gap) in [
        ("cloud", CouldNotCheck::Cloud),
        ("snapshots", CouldNotCheck::ShadowCopies),
    ] {
        assert_eq!(path_only.check(&[kind]).ending(), Ending::NoneFound);
        assert_eq!(
            all.check(&[kind]).ending(),
            Ending::NotFullyChecked(vec![gap.text().to_owned()])
        );
    }
}

#[test]
fn a_failed_placeholder_probe_only_affects_checks_for_cloud_copies() {
    let summary = file_summary(12);
    let copies = KnownCopies {
        could_not_check: vec![CouldNotCheck::Cloud],
        ..KnownCopies::default()
    };
    let card = card(vec![target(
        Path::new("notes.txt"),
        &summary,
        TargetKind::File,
        volume("ntfs", Medium::Unknown, "/"),
        copies,
    )]);
    assert_eq!(
        card.check(&["cloud"]).ending(),
        Ending::NotFullyChecked(vec![CouldNotCheck::Cloud.text().to_owned()])
    );
    assert_eq!(card.check(&["git"]).ending(), Ending::NoneFound);
}

#[test]
fn git_that_could_not_check_is_no_copy_and_gets_no_heading() {
    let path = Path::new("/home/ann/proj/notes.txt");
    let summary = file_summary(12);
    let copies = KnownCopies {
        ran: Detectors {
            git: false,
            ..ran_for_a_file()
        },
        could_not_check: vec![CouldNotCheck::GitUnavailable],
        ..KnownCopies::default()
    };
    let card = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Rotational, "/home"),
        copies,
    )]);
    let shown = text(&card, Mode::Question, None);
    assert!(!shown.contains("copies of known kinds:"), "{shown}");
    assert!(
        shown.contains(
            "  no copies of known kinds found (editor backups, sync)\n    git: could not check (git gave no answer)\n"
        ),
        "{shown}"
    );
    assert!(!card.anyway());

    // next to a copy that was found, the line goes under the heading.
    let mut found = proj_copies();
    found.could_not_check = vec![CouldNotCheck::Git];
    let card_with_copies = super::card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Rotational, "/home"),
        found,
    )]);
    let shown = text(&card_with_copies, Mode::Question, None);
    assert!(shown.contains("  copies of known kinds:\n"), "{shown}");
    assert!(
        shown.contains("    git: could not check (no complete answer in 5 s)\n"),
        "{shown}"
    );
    assert!(!shown.contains("no copies of known kinds found"), "{shown}");
}

#[test]
fn a_backup_kept_by_exclude_inside_a_tree_target_still_stays() {
    let tree = PathBuf::from("/home/ann/proj");
    let erased = [(tree.clone(), true)];
    let backup = tree.join("notes.txt~");
    let nested = tree.join("drafts/notes.txt~");
    assert!(erased_by_run(&backup, &erased, &[]));
    assert!(!erased_by_run(&backup, &erased, &["*~".to_owned()]));
    // a directory above the backup that is excluded keeps it too.
    assert!(!erased_by_run(&nested, &erased, &["drafts".to_owned()]));
    assert!(erased_by_run(&nested, &erased, &["other".to_owned()]));
    // a file target is erased as named: no pattern applies to it, and nothing is inside it.
    let file = [(backup.clone(), false)];
    assert!(erased_by_run(&backup, &file, &["*~".to_owned()]));
    assert!(!erased_by_run(
        &nested,
        &[(tree.join("drafts"), false)],
        &[]
    ));
    // a backup outside every target stays.
    assert!(!erased_by_run(
        Path::new("/home/ann/notes.txt~"),
        &erased,
        &[]
    ));
}
