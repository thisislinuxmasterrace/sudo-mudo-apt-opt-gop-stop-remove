use super::*;
use crate::card::{Card, Ending};

#[test]
fn a_folded_alias_inside_a_repository_is_checked_in_either_order() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let inside = repo.join("file");
    let outside = dir.path().join("file");
    std::fs::write(&inside, b"data").unwrap();
    // model the two resolved paths of an already folded bind mount without mounting one.
    std::fs::hard_link(&inside, &outside).unwrap();
    for (kept, alias) in [(&inside, &outside), (&outside, &inside)] {
        let paths = [kept.clone()];
        let summaries = [Summary {
            files: 1,
            ..Summary::default()
        }];
        let repeats = vec![(alias.clone(), kept.clone()), (alias.clone(), kept.clone())];
        let card = Card::build(&paths, &summaries, &[], false, repeats).for_check();
        // the empty .git cannot answer. missing this name would give a clean result.
        let copies = &card.targets[0].copies;
        assert_eq!(copies.ambiguous_git_path, kept == &outside);
        assert_eq!(copies.could_not_check, [CouldNotCheck::GitUnavailable]);
        assert!(!copies.ran.git);
        assert!(matches!(
            card.check(&["git"]).ending(),
            Ending::NotFullyChecked(_)
        ));
    }
}

#[test]
fn a_target_lost_after_the_walk_leaves_a_metadata_gap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file");
    std::fs::write(&path, b"data").unwrap();
    let meta = std::fs::symlink_metadata(&path).unwrap();
    assert!(meta.is_file());
    let summaries = [Summary {
        files: 1,
        bytes: meta.len(),
        ..Summary::default()
    }];
    std::fs::rename(&path, dir.path().join("moved")).unwrap();
    let paths = [path];
    let card = Card::build(&paths, &summaries, &[], false, vec![]).for_check();
    let target = &card.targets[0];
    // macos already read the placeholder flags during the walk, before the move.
    assert_eq!(
        target.copies.ran,
        Detectors {
            placeholders: cfg!(target_os = "macos"),
            ..Detectors::default()
        }
    );
    assert_eq!(target.report.could_not_check_codes(), ["target_metadata"]);
    for kind in [
        "git",
        "sync",
        "editor_backup",
        "trash",
        "thumbnail",
        "cloud",
        "shared_blocks",
        "snapshots",
    ] {
        assert!(matches!(
            card.check(&[kind]).ending(),
            Ending::NotFullyChecked(_)
        ));
    }
}

#[test]
fn a_link_replacing_a_walked_file_cannot_give_a_clean_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("link");
    std::os::unix::fs::symlink("missing", &path).unwrap();
    let summary = Summary {
        files: 1,
        ..Summary::default()
    };
    let copies = find(&path, TargetKind::Link, &summary);
    assert_eq!(copies.could_not_check, [CouldNotCheck::TargetMetadata]);
}

#[test]
fn a_lost_target_keeps_the_walks_positive_findings() {
    let dir = tempfile::tempdir().unwrap();
    let paths = [dir.path().join("missing")];
    let summaries = [Summary {
        files: 1,
        shared: 1,
        ..Summary::default()
    }];
    let card = Card::build(&paths, &summaries, &[], false, vec![]).for_check();
    assert_eq!(card.check(&["shared_blocks"]).ending(), Ending::Found(1));
    assert_eq!(
        card.targets[0].copies.could_not_check,
        [CouldNotCheck::TargetMetadata]
    );
}
