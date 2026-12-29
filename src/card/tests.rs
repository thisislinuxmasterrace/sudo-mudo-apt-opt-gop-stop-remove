//! the card from facts made up here: what it says for each kind of finding, its question and the
//! typed name or count. the budget, the copies, the facts and the details have files of their own.

mod budget;
mod copies;
mod depth;
mod desktop;
mod facts;

use super::*;
use crate::assessment::known_copies::{
    CloudState, Detectors, GitCopy, GitScope, KnownCopy, SnapshotScope,
};
use crate::assessment::not_checked::Found;
use crate::assessment::target::{Journal, Os, TargetFacts, TargetVolume};
use crate::copies::git::Remote;
use crate::copies::sync::Provider;
use crate::storage::{Layers, Medium};
use crate::ui::stream::{ColorChoice, Env, Output};
use crate::wipe::facts::JournalMode;

fn output(width: Option<usize>) -> Output {
    let env = Env {
        utf8_locale: true,
        windows_terminal: true,
        ..Env::default()
    };
    // a terminal, so the glyphs are unicode; without a width nothing wraps.
    Output::decide(ColorChoice::Never, &env, true, width)
}

fn volume(filesystem: &str, medium: Medium, mount: &str) -> TargetVolume {
    TargetVolume {
        filesystem: Some(filesystem.to_owned()),
        mount: Some(PathBuf::from(mount)),
        medium,
        journal: if filesystem == "ext4" {
            Journal::Mode(JournalMode::Ordered)
        } else {
            Journal::None
        },
        layers: Some(Layers {
            disk: (medium == Medium::Flash).then(|| "nvme0n1".to_owned()),
            ..Layers::default()
        }),
        ..TargetVolume::unread(Os::Linux)
    }
}

fn file_summary(bytes: u64) -> Summary {
    Summary {
        files: 1,
        bytes,
        ..Summary::default()
    }
}

fn ran_for_a_file() -> Detectors {
    Detectors {
        git: true,
        editor_backups: true,
        sync: true,
        placeholders: false,
        shared_blocks: false,
    }
}

fn target<'a>(
    path: &'a Path,
    summary: &'a Summary,
    kind: TargetKind,
    volume: TargetVolume,
    copies: KnownCopies,
) -> Target<'a> {
    let facts = TargetFacts {
        kind,
        link: None,
        volume,
    };
    let report = TargetReport::from_facts(
        path,
        facts,
        summary,
        copies.found(),
        copies.could_not_check.clone(),
    );
    Target {
        path,
        summary,
        report,
        copies,
        erased_here: Vec::new(),
    }
}

fn card<'a>(targets: Vec<Target<'a>>) -> Card<'a> {
    Card {
        targets,
        excludes: &[],
        log_not_written: false,
    }
}

fn text(card: &Card<'_>, mode: Mode, width: Option<usize>) -> String {
    render(&card.lines(mode), &output(width))
}

#[test]
fn a_file_on_a_rotational_disk_gets_the_neutral_verdict() {
    let path = Path::new("/home/ann/old/taxes-2019.pdf");
    let summary = file_summary(2_202_010);
    let copies = KnownCopies {
        ran: ran_for_a_file(),
        ..KnownCopies::default()
    };
    let card = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Rotational, "/home"),
        copies,
    )]);
    assert_eq!(
        text(&card, Mode::Question, Some(80)),
        "  /home/ann/old/taxes-2019.pdf  2.1 mib\n\
         \n\
         \x20 no copies of known kinds found (git, editor backups, sync)\n\
         \x20 · overwrite writes in place: reported rotational, ext4\n\
         \x20 not checked: earlier versions in free space, backup tools, swap\n"
    );
    let question = card.question();
    assert_eq!(question.text, "erase 1 file (2.1 mib)? [y/N/?]");
    assert_eq!(question.typed, None);
    assert!(!card.anyway());
    assert!(card.still_there().is_empty());
}

fn proj_copies() -> KnownCopies {
    KnownCopies {
        copies: vec![
            KnownCopy::Git(GitCopy {
                root: PathBuf::from("/home/ann/proj"),
                erased_with_target: false,
                tracked: Some(true),
                staged: Some(false),
                in_history: Some(true),
                remote: Remote::Seen,
                scope: GitScope::File,
            }),
            KnownCopy::EditorBackup {
                path: PathBuf::from("/home/ann/proj/.env~"),
            },
            KnownCopy::Snapshots {
                tool: "btrfs",
                scope: SnapshotScope::Subvolume,
                count: 3,
            },
        ],
        ran: ran_for_a_file(),
        ..KnownCopies::default()
    }
}

#[test]
fn copies_tied_to_the_file_come_first_and_the_question_says_anyway() {
    let path = Path::new("/home/ann/proj/.env");
    let summary = file_summary(312);
    let card = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("btrfs", Medium::Flash, "/home"),
        proj_copies(),
    )]);
    let expected = format!(
        "  /home/ann/proj/.env  312 bytes\n\
         \n\
         \x20 copies of known kinds:\n\
         \x20   git: tracked, in the history of /home/ann/proj and on a fetched remote\n\
         \x20     → change exposed passwords or revoke tokens. clones may have a copy\n\
         \x20   editor backup: /home/ann/proj/.env~\n\
         \x20     → to erase it too:\n\
         \x20       {NAME} -- /home/ann/proj/.env '/home/ann/proj/.env~'\n\
         \x20   snapshots: 3 btrfs snapshots of its subvolume may keep older versions\n\
         \x20 ! overwrite will not reach old blocks: btrfs is copy-on-write\n\
         \x20 not checked: other clones and forks, backup tools, swap\n",
        NAME = crate::cli::NAME
    );
    let actual = text(&card, Mode::Question, Some(80));
    // the backup command names the backup from the current directory when it lies inside it.
    if !std::env::current_dir().is_ok_and(|dir| Path::new("/home/ann/proj").starts_with(dir)) {
        assert_eq!(actual, expected);
    }
    assert_eq!(
        card.question().text,
        "erase 1 file (312 bytes) anyway? [y/N/?]"
    );
    assert!(card.anyway());

    // at 50 columns the words wrap two columns past each item and the command stays whole.
    let narrow = text(&card, Mode::Question, Some(50));
    assert!(
        narrow.contains(
            "    git: tracked, in the history of\n      /home/ann/proj and on a fetched remote\n"
        ),
        "{narrow}"
    );
    assert!(
        narrow.contains("  ! overwrite will not reach old blocks: btrfs is\n    copy-on-write\n"),
        "{narrow}"
    );
    assert!(
        narrow
            .lines()
            .all(|line| line.chars().count() < 50 || line.contains(crate::cli::NAME))
    );

    assert_eq!(
        card.still_there(),
        [(
            path.to_path_buf(),
            vec![
                "git history".to_owned(),
                "/home/ann/proj/.env~ (editor backup)".to_owned(),
                "3 btrfs snapshots".to_owned(),
            ]
        )]
    );
}

#[test]
fn a_backup_that_the_run_erases_too_is_not_a_copy_that_stays() {
    let path = Path::new("/home/ann/proj/.env");
    let summary = file_summary(312);
    let mut erased = target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Rotational, "/home"),
        KnownCopies {
            copies: vec![KnownCopy::EditorBackup {
                path: PathBuf::from("/home/ann/proj/.env~"),
            }],
            ran: ran_for_a_file(),
            ..KnownCopies::default()
        },
    );
    erased.erased_here = vec![PathBuf::from("/home/ann/proj/.env~")];
    let card = card(vec![erased]);
    let shown = text(&card, Mode::Question, None);
    assert!(!shown.contains("editor backup:"), "{shown}");
    assert!(shown.contains("no copies of known kinds found"), "{shown}");
    assert!(!card.anyway());
    assert!(card.still_there().is_empty());
    // the json document still lists it: it is a copy, which this run happens to erase.
    assert_eq!(card.targets[0].copies.copies.len(), 1);
}

#[test]
fn a_large_run_asks_for_the_name_or_the_entry_count() {
    let tree = Path::new("/home/ann/backups/2023");
    let summary = Summary {
        files: 1204,
        dirs: 87,
        bytes: 2_469_606_195,
        ..Summary::default()
    };
    let one = card(vec![target(
        tree,
        &summary,
        TargetKind::Dir,
        volume("ext4", Medium::Flash, "/home"),
        KnownCopies::default(),
    )]);
    let question = one.question();
    assert_eq!(
        question.text,
        "erase 1 directory (1,291 entries, 2.3 gib)? type 2023 to confirm [?]:"
    );
    assert_eq!(
        question.typed,
        Some(Typed {
            expected: "2023".to_owned(),
            number: false
        })
    );
    assert!(
        text(&one, Mode::Question, Some(80))
            .starts_with("  /home/ann/backups/2023  1,204 files, 87 directories, 2.3 gib\n")
    );

    // several targets, or a name that cannot be typed everywhere, give the count.
    let small = file_summary(1);
    let two = card(vec![
        target(
            tree,
            &summary,
            TargetKind::Dir,
            volume("ext4", Medium::Flash, "/home"),
            KnownCopies::default(),
        ),
        target(
            Path::new("/home/ann/a"),
            &small,
            TargetKind::File,
            volume("ext4", Medium::Flash, "/home"),
            KnownCopies::default(),
        ),
    ]);
    assert_eq!(
        two.question().text,
        "erase 1 file and 1 directory (1,292 entries, 2.3 gib)? type 1,292 to confirm [?]:"
    );
    let named = card(vec![target(
        Path::new("/home/ann/файлы"),
        &summary,
        TargetKind::Dir,
        volume("ext4", Medium::Flash, "/home"),
        KnownCopies::default(),
    )]);
    assert!(named.question().typed.is_some_and(|typed| typed.number));
    for name in ["2023", "old project", "a.b-c_d"] {
        assert!(typeable(name), "{name}");
    }
    for name in ["", " lead", "trail ", "?", "tab\tname", "naïve"] {
        assert!(!typeable(name), "{name:?}");
    }

    // at the limit the plain question stays.
    let limit = Summary {
        files: 999,
        dirs: 1,
        ..Summary::default()
    };
    let small_tree = card(vec![target(
        tree,
        &limit,
        TargetKind::Dir,
        volume("ext4", Medium::Flash, "/home"),
        KnownCopies::default(),
    )]);
    assert_eq!(small_tree.question().typed, None);
}

#[test]
fn a_tree_whose_every_entry_is_excluded_has_nothing_to_erase() {
    let tree = Path::new("/home/ann/old-project");
    let summary = Summary {
        dirs: 1,
        excluded: 1,
        kept_dirs: 1,
        ..Summary::default()
    };
    let mut excluded = card(vec![target(
        tree,
        &summary,
        TargetKind::Dir,
        volume("ext4", Medium::Flash, "/home"),
        KnownCopies::default(),
    )]);
    let excludes = [".git".to_owned()];
    excluded.excludes = &excludes;
    assert!(excluded.nothing_to_erase());
    assert_eq!(
        render(&excluded.nothing_to_erase_lines(), &output(None)),
        "nothing to erase: every entry under old-project matches --exclude\n"
    );
    assert!(
        text(&excluded, Mode::NoQuestion, None)
            .contains("    · kept by --exclude: .git; old-project itself stays\n")
    );
    let with_a_file = Summary {
        files: 1,
        dirs: 1,
        excluded: 1,
        kept_dirs: 1,
        ..Summary::default()
    };
    let some = card(vec![target(
        tree,
        &with_a_file,
        TargetKind::Dir,
        volume("ext4", Medium::Flash, "/home"),
        KnownCopies::default(),
    )]);
    assert!(!some.nothing_to_erase());
}

#[test]
fn an_erased_repository_and_a_link_say_what_they_are() {
    let tree = Path::new("/home/ann/proj");
    let summary = Summary {
        files: 3,
        dirs: 2,
        bytes: 30,
        ..Summary::default()
    };
    let copies = KnownCopies {
        copies: vec![KnownCopy::Git(GitCopy::erased(
            PathBuf::from("/home/ann/proj"),
            GitScope::Tree { files: None },
        ))],
        ran: Detectors {
            git: true,
            sync: true,
            ..Detectors::default()
        },
        ..KnownCopies::default()
    };
    let link = Path::new("/home/ann/link");
    let none = Summary {
        links: 1,
        ..Summary::default()
    };
    let link_facts = TargetFacts {
        kind: TargetKind::Link,
        link: Some(PathBuf::from("target")),
        volume: TargetVolume::unread(Os::Linux),
    };
    let link_target = Target {
        path: link,
        summary: &none,
        report: TargetReport::from_facts(link, link_facts, &none, Found::default(), Vec::new()),
        copies: KnownCopies::default(),
        erased_here: Vec::new(),
    };
    let card = card(vec![
        target(
            tree,
            &summary,
            TargetKind::Dir,
            volume("ext4", Medium::Rotational, "/home"),
            copies,
        ),
        link_target,
    ]);
    let shown = text(&card, Mode::NoQuestion, None);
    assert!(
        shown.contains(
            "    git: the repository /home/ann/proj is erased with its history; clones and remotes keep theirs\n"
        ),
        "{shown}"
    );
    assert!(shown.contains("  /home/ann/link  link\n"), "{shown}");
    // the link touches no data: the line about the tree's data wins over its neutral line.
    assert!(
        shown.contains(
            "  · overwrite writes in place: reported rotational, ext4 (1 path), and 1 more (-v lists them)\n"
        ),
        "{shown}"
    );
    assert!(!shown.contains("removes the link only"), "{shown}");
    // a repository that goes with the tree is not a copy: no `anyway`, nothing left.
    assert!(!card.anyway());
    assert!(card.still_there().is_empty());
    assert_eq!(
        card.question().text,
        "erase 1 directory and 1 link (6 entries, 30 bytes)? [y/N/?]"
    );
}
