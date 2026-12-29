use super::*;
use crate::assessment::target::TargetVolume;

fn windows_target(kind: TargetKind) -> TargetFacts {
    TargetFacts {
        kind,
        link: None,
        volume: TargetVolume::unread(Os::Windows),
    }
}

#[test]
fn missing_windows_metadata_leaves_the_path_checks_unanswered() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("gone");
    for kind in [TargetKind::File, TargetKind::Dir, TargetKind::Other] {
        let known = Pass::default().find(&missing, &windows_target(kind), &Summary::default());
        assert!(known.copies.is_empty());
        assert!(!known.ran.git && !known.ran.sync && !known.ran.editor_backups);
        assert!(known.could_not_check.contains(&CouldNotCheck::PathCopies));
    }
}

#[test]
fn a_windows_link_is_still_outside_the_copy_checks() {
    let known = Pass::default().find(
        Path::new("link"),
        &windows_target(TargetKind::Link),
        &Summary::default(),
    );
    assert_eq!(known, KnownCopies::default());
}

#[test]
fn a_refused_target_keeps_only_its_placeholder_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Dropbox");
    let file = root.join("notes");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(&file, b"notes").unwrap();
    std::fs::write(root.join("notes~"), b"copy").unwrap();
    std::fs::write(root.join(".#notes"), b"ann@host.1:2").unwrap();
    let refused = Summary {
        other: 1,
        refused_placeholders: 1,
        ..Summary::default()
    };
    for (path, kind) in [(&file, TargetKind::File), (&root, TargetKind::Dir)] {
        let mut known = Pass::default().find(path, &windows_target(kind), &refused);
        assert_eq!(
            known.copies,
            [KnownCopy::Cloud {
                count: 1,
                state: CloudState::Refused,
            }]
        );
        assert!(known.open_in_editor.is_empty());
        assert!(!known.ran.git && !known.ran.sync && !known.ran.editor_backups);
        known.placeholder_check(false);
        assert_eq!(
            known.could_not_check,
            [CouldNotCheck::PathCopies, CouldNotCheck::Cloud]
        );
    }
}

#[test]
fn a_skipped_windows_volume_still_has_no_snapshot_answer() {
    let refused = Summary {
        other: 1,
        ..Summary::default()
    };
    for details in [true, false] {
        let known = KnownCopies::unprobed(&refused, details);
        assert!(known.copies.is_empty());
        assert_eq!(
            known.could_not_check.contains(&CouldNotCheck::ShadowCopies),
            details
        );
    }
}

#[test]
fn an_unread_volume_and_a_refused_child_do_not_hide_the_parent_folders_copies() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Dropbox");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    let tree = Summary {
        dirs: 1,
        other: 1,
        repositories: vec![NestedRepository {
            root: root.clone(),
            history_erased: true,
        }],
        ..Summary::default()
    };
    let known = Pass::default().find(&root, &windows_target(TargetKind::Dir), &tree);
    assert!(known.found().git && known.found().sync);
}
