//! the copies block when git could not check, and the editor backups that this run erases too.

use super::*;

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
