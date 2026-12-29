use super::*;
use crate::preview::NestedRepository;

#[cfg(unix)]
mod metadata;
mod reparse;

#[test]
fn hidden_placeholder_attributes_never_count_as_a_successful_check() {
    let mut known = KnownCopies::default();
    known.placeholder_check(false);
    assert_eq!(known.could_not_check, [CouldNotCheck::Cloud]);
    assert!(!known.ran.placeholders);
}

#[cfg(target_os = "linux")]
#[test]
fn a_nested_ecryptfs_file_cannot_use_the_lower_roots_btrfs_count() {
    let dir = tempfile::tempdir().unwrap();
    let mut facts = crate::assessment::target::observe(dir.path());
    facts.volume.lower = Some(dir.path().to_path_buf());
    facts.volume.filesystem = Some("btrfs".into());
    facts.kind = TargetKind::File;
    let mut known = KnownCopies::default();
    snapshots::add(&dir.path().join("child/file"), &facts, &mut known);
    assert_eq!(known.could_not_check, [CouldNotCheck::BtrfsSnapshots]);
    assert!(known.copies.is_empty());
}

/// the copies next to the target: the volume's own snapshots are left out, since a time machine
/// snapshot or a shadow copy can appear on the test volume at any time.
fn nearby(known: &KnownCopies) -> Vec<&KnownCopy> {
    known
        .copies
        .iter()
        .filter(|copy| !matches!(copy, KnownCopy::Snapshots { .. }))
        .collect()
}

fn git_copies(known: &KnownCopies) -> Vec<&GitCopy> {
    known
        .copies
        .iter()
        .filter_map(|copy| match copy {
            KnownCopy::Git(git) => Some(git),
            _ => None,
        })
        .collect()
}

#[test]
fn a_file_with_a_backup_and_a_lock_finds_the_backup_and_keeps_the_lock_apart() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("secret.txt");
    std::fs::write(&file, b"x").unwrap();
    std::fs::write(dir.path().join("secret.txt~"), b"older").unwrap();
    std::fs::write(dir.path().join(".secret.txt.swp"), b"").unwrap();
    std::fs::write(dir.path().join(".#secret.txt"), b"ann@host.1:2").unwrap();
    let known = find(&file, TargetKind::File, &Summary::default());
    let root = std::path::absolute(dir.path()).unwrap();
    assert_eq!(
        nearby(&known),
        [&KnownCopy::EditorBackup {
            path: root.join("secret.txt~"),
        }]
    );
    assert!(known.copies.iter().all(KnownCopy::fails));
    assert_eq!(known.open_in_editor, [root.join(".#secret.txt")]);
    assert_eq!(known.found(), Found::default());
    let expected = if cfg!(any(target_os = "macos", windows)) {
        vec!["git", "editor backups", "sync", "placeholders"]
    } else {
        vec!["git", "editor backups", "sync"]
    };
    assert_eq!(known.ran.names(), expected);
}

/// the path the copies pass names a temporary directory by: its links resolved on unix.
fn real(path: &Path) -> PathBuf {
    if cfg!(unix) {
        std::fs::canonicalize(path).unwrap()
    } else {
        std::path::absolute(path).unwrap()
    }
}

#[test]
fn a_work_tree_without_an_answer_from_git_is_no_copy_and_could_not_be_checked() {
    // an empty `.git` is no repository: git fails, so the work tree is there but unasked.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let file = dir.path().join("secret.txt");
    std::fs::write(&file, b"x").unwrap();
    let known = find(&file, TargetKind::File, &Summary::default());
    assert!(git_copies(&known).is_empty(), "{known:?}");
    assert_eq!(known.could_not_check, [CouldNotCheck::GitUnavailable]);
    assert!(!known.ran.git);
}

#[cfg(unix)]
#[test]
fn a_work_tree_reached_through_a_link_or_dot_dot_is_found_at_its_real_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = real(dir.path());
    std::fs::create_dir_all(root.join("repo/.git")).unwrap();
    std::fs::create_dir_all(root.join("repo/sub")).unwrap();
    std::fs::write(root.join("repo/sub/f"), b"x").unwrap();
    std::os::unix::fs::symlink(root.join("repo/sub"), root.join("link")).unwrap();
    let summary = Summary {
        sync_markers: vec![root.join("link/inner")],
        ..Summary::default()
    };
    for (path, kind) in [
        (root.join("link/f"), TargetKind::File),
        (root.join("repo/sub/../sub/f"), TargetKind::File),
        (root.join("link"), TargetKind::Dir),
    ] {
        // the empty `.git` gives no answer, so the work tree shows as a check that could not run.
        let known = find(&path, kind, &summary);
        assert_eq!(
            known.could_not_check,
            [CouldNotCheck::GitUnavailable],
            "{path:?}"
        );
    }
    let resolved = Resolved::of(&root.join("link"), TargetKind::Dir);
    assert_eq!(resolved.real, root.join("repo/sub"));
    assert_eq!(
        resolved.walked(&root.join("link/inner")),
        root.join("repo/sub/inner")
    );
    assert_eq!(resolved.walked(&root.join("link")), root.join("repo/sub"));
    let file = Resolved::of(&root.join("repo/sub/../sub/f"), TargetKind::File);
    assert_eq!(file.real, root.join("repo/sub/f"));
}

#[test]
fn a_work_tree_erased_whole_takes_its_history_and_does_not_fail() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let root = real(dir.path());
    let walked = Summary {
        repositories: vec![NestedRepository {
            root: root.clone(),
            history_erased: true,
        }],
        ..Summary::default()
    };
    let dot_git = root.join(".git");
    let explicit = Summary {
        dirs: 1,
        ..Summary::default()
    };
    for (path, summary) in [(dir.path(), &walked), (dot_git.as_path(), &explicit)] {
        let known = find(path, TargetKind::Dir, summary);
        let git = git_copies(&known);
        assert_eq!(
            git,
            [&GitCopy::erased(
                root.clone(),
                GitScope::Tree { files: None }
            )]
        );
        assert!(!KnownCopy::Git(git[0].clone()).fails());
        assert!(known.ran.git);
        assert!(known.found().git);
    }
    let incomplete = Summary {
        unreadable: 1,
        ..explicit
    };
    for path in [&root, &dot_git] {
        let known = find(path, TargetKind::Dir, &incomplete);
        assert!(git_copies(&known).is_empty());
        assert_eq!(known.could_not_check, [CouldNotCheck::GitUnavailable]);
    }
}

#[test]
fn repositories_inside_a_tree_go_with_it_or_are_asked() {
    let dir = tempfile::tempdir().unwrap();
    let root = real(dir.path());
    let summary = Summary {
        repositories: (0..git::NESTED_QUERIES + 2)
            .map(|index| NestedRepository {
                root: root.join(format!("r{index}")),
                history_erased: index == 0,
            })
            .collect(),
        ..Summary::default()
    };
    let known = find(dir.path(), TargetKind::Dir, &summary);
    // the first goes with the tree; the others keep their history and no git answers for them here.
    assert_eq!(
        git_copies(&known),
        [&GitCopy::erased(
            root.join("r0"),
            GitScope::Tree { files: None }
        )]
    );
    // the asked ones are no repositories git can read, and past the limit of repositories asked
    // the rest could not be checked.
    assert_eq!(
        known.could_not_check,
        [
            CouldNotCheck::GitUnavailable,
            CouldNotCheck::GitRepositoryLimit
        ]
    );
    assert!(!known.ran.git);
}

#[test]
fn a_linked_work_tree_or_submodule_whose_history_is_in_an_erased_git_goes_with_the_tree() {
    let dir = tempfile::tempdir().unwrap();
    let root = real(dir.path());
    let main = root.join("main");
    let worktrees = main.join(".git/worktrees/wt");
    std::fs::create_dir_all(&worktrees).unwrap();
    std::fs::create_dir_all(main.join(".git/modules/sub")).unwrap();
    std::fs::write(worktrees.join("commondir"), b"../..\n").unwrap();
    let elsewhere = root.join("other/.git/worktrees/away");
    std::fs::create_dir_all(&elsewhere).unwrap();
    for (name, pointer) in [
        ("wt", format!("gitdir: {}\n", worktrees.display())),
        ("sub", "gitdir: ../.git/modules/sub\n".to_owned()),
        ("away", format!("gitdir: {}\n", elsewhere.display())),
    ] {
        std::fs::create_dir_all(main.join(name)).unwrap();
        std::fs::write(main.join(name).join(".git"), pointer).unwrap();
    }
    let repository = |root: PathBuf, history_erased| NestedRepository {
        root,
        history_erased,
    };
    let mut summary = Summary {
        repositories: vec![
            repository(main.clone(), true),
            repository(main.join("wt"), false),
            repository(main.join("sub"), false),
        ],
        ..Summary::default()
    };
    let tree = GitScope::Tree { files: None };
    let known = find(&main, TargetKind::Dir, &summary);
    assert_eq!(
        git_copies(&known),
        [
            &GitCopy::erased(main.clone(), tree),
            &GitCopy::erased(main.join("wt"), tree),
            &GitCopy::erased(main.join("sub"), tree),
        ]
    );
    assert!(known.ran.git);
    // a linked work tree of a repository outside the tree keeps its history: git is asked.
    summary
        .repositories
        .push(repository(main.join("away"), false));
    let known = find(&main, TargetKind::Dir, &summary);
    assert_eq!(git_copies(&known).len(), 3);
    assert_eq!(known.could_not_check, [CouldNotCheck::GitUnavailable]);
    // with the main `.git` kept, its linked work tree and submodule keep their history too.
    for repository in &mut summary.repositories {
        repository.history_erased = false;
    }
    let known = find(&main, TargetKind::Dir, &summary);
    assert!(git_copies(&known).is_empty(), "{known:?}");
}

#[test]
fn git_out_of_time_or_over_its_limits_or_without_an_answer_could_not_check() {
    use crate::advisory::Failure;

    for (failure, expected) in [
        (Failure::Timeout, CouldNotCheck::Git),
        (Failure::TooLarge, CouldNotCheck::Git),
        (Failure::Unavailable, CouldNotCheck::GitUnavailable),
    ] {
        let mut known = KnownCopies::default();
        git::unanswered(failure, &mut known);
        git::unanswered(failure, &mut known);
        assert_eq!(known.could_not_check, [expected], "{failure:?}");
    }
}

#[test]
fn a_git_copy_fails_on_the_index_or_the_history_and_never_when_erased() {
    let base = GitCopy {
        root: PathBuf::from("/r"),
        erased_with_target: false,
        tracked: Some(false),
        staged: Some(false),
        in_history: Some(false),
        remote: Remote::NotSeen,
        scope: GitScope::File,
    };
    assert!(!base.fails());
    for copy in [
        GitCopy {
            tracked: Some(true),
            ..base.clone()
        },
        GitCopy {
            staged: Some(true),
            ..base.clone()
        },
        GitCopy {
            in_history: Some(true),
            tracked: None,
            ..base.clone()
        },
        GitCopy {
            scope: GitScope::Tree { files: Some(3) },
            ..base.clone()
        },
    ] {
        assert!(copy.fails(), "{copy:?}");
        assert!(
            !GitCopy {
                erased_with_target: true,
                ..copy
            }
            .fails()
        );
    }
    assert!(
        !GitCopy {
            scope: GitScope::Tree { files: Some(0) },
            ..base
        }
        .fails()
    );
}

#[test]
fn sync_roots_above_and_syncthing_folders_inside_a_tree_are_found_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = real(dir.path());
    let tree = root.join("Dropbox/work");
    std::fs::create_dir_all(tree.join("shared/.stfolder")).unwrap();
    let summary = Summary {
        sync_markers: vec![tree.join("shared"), tree.join("shared")],
        ..Summary::default()
    };
    let known = find(&tree, TargetKind::Dir, &summary);
    assert_eq!(
        nearby(&known),
        [
            &KnownCopy::Sync {
                root: root.join("Dropbox"),
                provider: Provider::Dropbox,
            },
            &KnownCopy::Sync {
                root: tree.join("shared"),
                provider: Provider::Syncthing,
            },
        ]
    );
    assert!(known.found().sync);
    // a tree has no editor backups of its own to look for.
    assert!(!known.ran.editor_backups);
    assert!(known.ran.sync);
}

#[cfg(target_os = "linux")]
#[test]
fn a_snapshot_probe_that_times_out_or_overflows_could_not_check() {
    use crate::advisory::Failure;
    use crate::snapshots::tools::{Count, Tool};

    for failure in [Failure::Timeout, Failure::TooLarge, Failure::Unavailable] {
        for (tool, unanswered) in [
            (Tool::Btrfs, CouldNotCheck::BtrfsSnapshots),
            (Tool::Zfs, CouldNotCheck::ZfsSnapshots),
        ] {
            let mut known = KnownCopies::default();
            add_tool_snapshots(tool, &Err(failure), &mut known);
            assert_eq!(
                known,
                KnownCopies {
                    could_not_check: vec![unanswered],
                    ..KnownCopies::default()
                }
            );
        }
    }
    let mut known = KnownCopies::default();
    add_tool_snapshots(Tool::Btrfs, &Ok(Count::Btrfs(0)), &mut known);
    assert_eq!(known, KnownCopies::default());
    let zfs = Count::Zfs {
        dataset: "tank/home".to_owned(),
        count: 3,
    };
    add_tool_snapshots(Tool::Btrfs, &Ok(Count::Btrfs(2)), &mut known);
    add_tool_snapshots(Tool::Zfs, &Ok(zfs), &mut known);
    assert_eq!(
        known.copies,
        [
            KnownCopy::Snapshots {
                tool: "btrfs",
                scope: SnapshotScope::Subvolume,
                count: 2,
            },
            KnownCopy::Snapshots {
                tool: "zfs",
                scope: SnapshotScope::Dataset,
                count: 3,
            },
        ]
    );
    // snapshots are not tied to the target: they never fail a check by default.
    assert!(known.copies.iter().all(|copy| !copy.fails()));
    assert!(known.could_not_check.is_empty());
}

#[test]
fn shared_blocks_are_a_copy_tied_to_the_target_and_unread_ones_could_not_be_checked() {
    let dir = tempfile::tempdir().unwrap();
    let read = Summary {
        files: 3,
        shared_checked: true,
        shared: 2,
        ..Summary::default()
    };
    let known = find(dir.path(), TargetKind::Dir, &read);
    let shared = known
        .copies
        .iter()
        .find(|copy| matches!(copy, KnownCopy::SharedBlocks { count: 2 }))
        .unwrap();
    assert!(shared.fails());
    assert_eq!(shared.kind(), "shared_blocks");
    assert!(known.ran.shared_blocks);
    assert!(known.ran.names().contains(&"shared blocks"));
    assert!(!known.could_not_check.contains(&CouldNotCheck::SharedBlocks));

    let unread = Summary {
        shared_unknown: 1,
        ..read
    };
    let known = find(dir.path(), TargetKind::Dir, &unread);
    assert!(!known.ran.shared_blocks);
    assert!(known.could_not_check.contains(&CouldNotCheck::SharedBlocks));
    // a filesystem without reflinks is not asked, so the detector does not claim an answer.
    let known = find(dir.path(), TargetKind::Dir, &Summary::default());
    assert!(!known.ran.names().contains(&"shared blocks"));
}

#[test]
fn counted_placeholders_are_a_cloud_copy_and_links_get_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let summary = Summary {
        dirs: 1,
        files: 3,
        placeholders: 2,
        ..Summary::default()
    };
    let known = find(dir.path(), TargetKind::Dir, &summary);
    assert!(
        known
            .copies
            .iter()
            .any(|copy| matches!(copy, KnownCopy::Cloud { count: 2, .. }))
    );
    assert_eq!(
        find(
            dir.path(),
            TargetKind::Link,
            &Summary {
                links: 1,
                ..Summary::default()
            }
        ),
        KnownCopies::default()
    );
    // a placeholder shown as a reparse point is refused: a cloud copy of its own state.
    let refused = Summary {
        refused_placeholders: 1,
        ..summary
    };
    let known = find(dir.path(), TargetKind::Dir, &refused);
    let states: Vec<_> = known
        .copies
        .iter()
        .filter_map(|copy| match copy {
            KnownCopy::Cloud { count, state } => Some((*count, state.code())),
            _ => None,
        })
        .collect();
    assert_eq!(states.last(), Some(&(1, "refused")));
    assert_eq!(states.len(), 2);
}
