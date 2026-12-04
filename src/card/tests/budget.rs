//! the line budget of the card: many targets, many copies and several verdicts are counted, so the
//! question still fits in an 80 by 24 terminal.

use super::*;

const MIB: u64 = 1024 * 1024;

#[test]
fn many_targets_are_counted_and_their_verdicts_grouped() {
    let summary = file_summary(10);
    let paths: Vec<PathBuf> = (0..5)
        .map(|index| PathBuf::from(format!("/srv/f{index}")))
        .collect();
    let mut targets: Vec<Target<'_>> = paths
        .iter()
        .map(|path| {
            target(
                path,
                &summary,
                TargetKind::File,
                volume("ext4", Medium::Flash, "/srv"),
                KnownCopies::default(),
            )
        })
        .collect();
    let tmp = PathBuf::from("/tmp/x");
    targets.push(target(
        &tmp,
        &summary,
        TargetKind::File,
        volume("tmpfs", Medium::Unknown, "/tmp"),
        KnownCopies::default(),
    ));
    let card = card(targets);
    let shown = text(&card, Mode::Question, Some(80));
    assert!(
        shown.contains("  /srv/f2  10 bytes\n  and 3 more (? lists them)\n"),
        "{shown}"
    );
    assert!(!shown.contains("/srv/f3"), "{shown}");
    // one verdict line: the worst, with its paths counted and the other verdicts after it.
    assert!(
        shown.contains(
            "  ! overwrite may miss old blocks: ssd (nvme0n1), ext4 (5 paths), and 1 more (?\n    lists them)\n"
        ),
        "{shown}"
    );
    let unwrapped = text(&card, Mode::NoQuestion, None);
    assert!(
        unwrapped.contains("  and 3 more (-v lists them)\n"),
        "{unwrapped}"
    );
    assert!(
        unwrapped.contains(", ext4 (5 paths), and 1 more (-v lists them)\n"),
        "{unwrapped}"
    );
    // under -v the details follow the card, so the hint points there.
    let detailed = text(&card, Mode::Detailed, None);
    assert!(
        detailed.contains("  and 3 more (listed below)\n"),
        "{detailed}"
    );
    assert_eq!(card.question().text, "erase 6 files (60 bytes)? [y/N/?]");
    // the depth view lists every target and every verdict.
    let depth = render(&card.depth(), &output(None));
    for path in &paths {
        assert!(
            depth.contains(&format!("    {}  10 bytes\n", path.display())),
            "{depth}"
        );
    }
    assert!(
        depth.contains(
            "    ! overwrite may miss old copies: tmpfs lives in ram; old pages may be in swap\n"
        ),
        "{depth}"
    );
}

#[test]
fn a_busy_card_stays_within_its_line_budget() {
    let summary = Summary {
        files: 40,
        dirs: 3,
        bytes: 5 * MIB,
        excluded: 2,
        kept_dirs: 1,
        hard_linked: 2,
        unreadable: 1,
        skipped: 1,
        compressed: 4,
        ..Summary::default()
    };
    let busy = KnownCopies {
        copies: vec![
            KnownCopy::Git(GitCopy {
                root: PathBuf::from("/srv/repo"),
                erased_with_target: false,
                tracked: None,
                staged: None,
                in_history: None,
                remote: Remote::Unknown,
                scope: GitScope::Tree { files: Some(12) },
            }),
            KnownCopy::Sync {
                root: PathBuf::from("/srv/repo/Dropbox"),
                provider: Provider::Dropbox,
            },
            KnownCopy::Cloud {
                count: 3,
                state: CloudState::MayRecall,
            },
            KnownCopy::Snapshots {
                tool: "zfs",
                scope: SnapshotScope::Dataset,
                count: 9,
            },
        ],
        could_not_check: vec![CouldNotCheck::Git, CouldNotCheck::ZfsSnapshots],
        ..KnownCopies::default()
    };
    let paths: Vec<PathBuf> = (0..6)
        .map(|index| PathBuf::from(format!("/srv/repo/tree-{index}")))
        .collect();
    let excludes = ["*.pack".to_owned()];
    let mut busy_card = card(
        paths
            .iter()
            .enumerate()
            .map(|(index, path)| {
                let volume = if index % 2 == 0 {
                    volume("ext4", Medium::Flash, "/srv")
                } else if index % 3 == 0 {
                    volume("btrfs", Medium::Flash, "/srv")
                } else {
                    volume("nfs", Medium::Unknown, "/srv")
                };
                target(path, &summary, TargetKind::Dir, volume, busy.clone())
            })
            .collect(),
    );
    busy_card.excludes = &excludes;
    busy_card.log_not_written = true;
    let lines = text(&busy_card, Mode::Question, Some(80));
    // the typed command, a blank line and the question take the rest of 23.
    assert!(
        lines.lines().count() <= 19,
        "{}\n{lines}",
        lines.lines().count()
    );
    assert!(lines.contains("    and 2 more (? lists them)\n"), "{lines}");
    assert!(lines.contains("and 2 more (? lists them)\n"), "{lines}");
    assert_eq!(lines.matches("  ! overwrite").count(), 1, "{lines}");
    assert!(
        lines.contains("  --log is not written in a dry run\n"),
        "{lines}"
    );
    assert_eq!(lines.matches("    · ").count(), FACT_ROWS, "{lines}");
}

#[test]
fn the_worst_verdict_wins_over_a_link_that_touches_no_data() {
    let link = Path::new("/tmp/link");
    let links = Summary {
        links: 1,
        ..Summary::default()
    };
    let link_facts = TargetFacts {
        kind: TargetKind::Link,
        link: Some(PathBuf::from("a.txt")),
        volume: volume("tmpfs", Medium::Unknown, "/tmp"),
    };
    let link_target = Target {
        path: link,
        summary: &links,
        report: TargetReport::from_facts(link, link_facts, &links, Found::default(), Vec::new()),
        copies: KnownCopies::default(),
        erased_here: Vec::new(),
    };
    let file = Path::new("/tmp/a.txt");
    let summary = file_summary(10);
    let card = card(vec![
        link_target,
        target(
            file,
            &summary,
            TargetKind::File,
            volume("tmpfs", Medium::Unknown, "/tmp"),
            KnownCopies::default(),
        ),
    ]);
    let shown = text(&card, Mode::NoQuestion, None);
    assert!(
        shown.contains(
            "  ! overwrite may miss old copies: tmpfs lives in ram; old pages may be in swap (1 path), and 1 more (-v lists them)\n"
        ),
        "{shown}"
    );
    assert!(!shown.contains("removes the link only"), "{shown}");
}

#[test]
fn long_paths_are_counted_by_the_rows_they_wrap_to() {
    let root = "/srv/a-rather-long-directory-name/with-a-project-inside/that-has-a-long-name";
    let file = PathBuf::from(format!("{root}/config/secrets.env"));
    let backups: Vec<KnownCopy> = ["~", ".bak", ".orig", ".swp"]
        .iter()
        .map(|suffix| KnownCopy::EditorBackup {
            path: PathBuf::from(format!("{}{suffix}", file.display())),
        })
        .collect();
    let mut copies = proj_copies();
    if let KnownCopy::Git(git) = &mut copies.copies[0] {
        git.root = PathBuf::from(root);
    }
    copies.copies.splice(1..2, backups);
    copies.copies.push(KnownCopy::Sync {
        root: PathBuf::from(root),
        provider: Provider::Dropbox,
    });
    let summary = file_summary(312);
    let mut card = card(vec![target(
        &file,
        &summary,
        TargetKind::File,
        volume("btrfs", Medium::Flash, "/srv"),
        copies,
    )]);
    let excludes: Vec<String> = (0..6).map(|index| format!("pattern-{index}")).collect();
    card.excludes = &excludes;
    let lines = text(&card, Mode::Question, Some(80));
    let block: Vec<&str> = lines
        .lines()
        .skip_while(|line| !line.contains("copies of known kinds:"))
        .take_while(|line| !line.starts_with("  ! ") && !line.starts_with("  ? "))
        .collect();
    assert!(block.len() <= COPY_LINES, "{}\n{lines}", block.len());
    // the git line wraps around its long root, so the backups do not fit and are counted.
    assert!(block[1].starts_with("    git: tracked"), "{lines}");
    assert!(
        block
            .last()
            .is_some_and(|line| line.starts_with("    and ")),
        "{lines}"
    );
}

#[test]
fn the_exclude_fact_names_three_patterns_and_counts_the_rest() {
    let tree = Path::new("/home/ann/old-project");
    let summary = Summary {
        files: 3,
        dirs: 1,
        excluded: 6,
        ..Summary::default()
    };
    let mut card = card(vec![target(
        tree,
        &summary,
        TargetKind::Dir,
        volume("ext4", Medium::Flash, "/home"),
        KnownCopies::default(),
    )]);
    let excludes: Vec<String> = (0..6).map(|index| format!("p{index}")).collect();
    card.excludes = &excludes;
    let shown = text(&card, Mode::Question, None);
    assert!(
        shown.contains("    · kept by --exclude: p0, p1, p2, and 3 more\n"),
        "{shown}"
    );
    let depth = render(&card.depth(), &output(None));
    assert!(
        depth.contains("kept by --exclude: p0, p1, p2, p3, p4, p5\n"),
        "{depth}"
    );
}
