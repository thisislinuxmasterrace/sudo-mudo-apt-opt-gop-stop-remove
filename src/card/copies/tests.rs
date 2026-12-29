//! copy advice from known index, history and mount facts, without running any of the tools.

use super::*;
use crate::assessment::report::TargetReport;
use crate::assessment::target::{Os, TargetFacts, TargetVolume};
use crate::card::layout::render;
use crate::preview::Summary;
use crate::ui::stream::{ColorChoice, Env, Output};

fn text(lines: &[Line]) -> String {
    let output = Output::decide(ColorChoice::Never, &Env::default(), false, None);
    render(lines, &output)
}

fn index_entry(root: &Path) -> GitCopy {
    GitCopy {
        root: root.into(),
        erased_with_target: false,
        tracked: Some(true),
        staged: None,
        in_history: None,
        remote: Remote::Unknown,
        scope: GitScope::File,
    }
}

fn target<'a>(path: &'a Path, summary: &'a Summary, git: &GitCopy) -> Target<'a> {
    let facts = TargetFacts {
        kind: match git.scope {
            GitScope::File => TargetKind::File,
            GitScope::Tree { .. } => TargetKind::Dir,
        },
        link: None,
        volume: TargetVolume::unread(Os::Linux),
    };
    let copies = KnownCopies {
        copies: vec![KnownCopy::Git(git.clone())],
        ..KnownCopies::default()
    };
    Target {
        path,
        summary,
        report: TargetReport::from_facts(path, facts, summary, copies.found(), Vec::new()),
        copies,
        erased_here: Vec::new(),
    }
}

#[test]
fn index_entries_do_not_prove_a_staged_copy_or_a_commit() {
    let summary = Summary::default();
    let mut git = index_entry(Path::new("/project"));
    for history in [None, Some(false)] {
        git.in_history = history;
        git.staged = history;
        for scope in [GitScope::File, GitScope::Tree { files: None }] {
            git.scope = scope;
            let file = target(Path::new("/project/key"), &summary, &git);
            assert_eq!(still_there(&file), ["the git index"]);
            let card = text(&git_card(&git, &file, &[]).lines(0));
            assert!(card.contains("tracked in the index of /project"), "{card}");
            let depth = text(&depth_lines(&file, 0));
            for output in [card, depth] {
                for claim in [
                    "staged copy",
                    "unstage it",
                    "filter-repo",
                    "in the history of",
                ] {
                    assert!(!output.contains(claim), "{output}");
                }
            }
        }
    }
}

#[test]
fn git_commands_do_not_guess_which_alias_matched() {
    let summary = Summary::default();
    let git = index_entry(Path::new("/project"));
    let mut file = target(Path::new("/project/file"), &summary, &git);
    file.copies.ambiguous_git_path = true;
    assert!(commands::GitPath::of(&file, &git).is_none());
}

#[test]
fn a_repository_limit_is_not_a_timeout() {
    let copies = KnownCopies {
        could_not_check: vec![CouldNotCheck::GitRepositoryLimit],
        ..KnownCopies::default()
    };
    let entry = git_unanswered(std::iter::once(&copies)).unwrap();
    assert_eq!(
        text(&entry.lines(0)),
        "git: could not check (nested repository limit reached)\n"
    );
}

#[test]
fn keeping_part_of_git_does_not_claim_to_keep_the_whole_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(root.join(".git")).unwrap();
    let mut git = index_entry(&root);
    git.scope = GitScope::Tree { files: Some(1) };
    let summary = Summary::default();
    let tree = target(&root, &summary, &git);
    for (pattern, kept) in [(".git", true), (".git/objects", false), (".git/*", false)] {
        let entry = git_card(&git, &tree, &[pattern.to_owned()]);
        let card = text(&entry.lines(0));
        assert_eq!(card.contains("--exclude keeps its .git"), kept, "{card}");
    }
}

#[cfg(unix)]
#[test]
fn git_commands_keep_the_root_and_literal_path_separate() {
    let summary = Summary::default();
    let root = "/ann's  work";
    let git = index_entry(Path::new(root));
    let name = r"-path 'with' $(printf changed) \n *";
    let file = git.root.join(name);
    let target = target(&file, &summary, &git);
    let path = commands::GitPath::of(&target, &git).unwrap();
    let recorded = |line: String| {
        let out = std::process::Command::new("/bin/sh")
            .env_clear()
            .env("PATH", "/nonexistent")
            .args(["-c", &format!(r"printf '%s\0' {line}")])
            .output()
            .unwrap();
        assert!(out.status.success(), "{line}");
        out.stdout
    };
    assert_eq!(
        recorded(path.unstage()),
        format!("git\0-C\0{root}\0--literal-pathspecs\0rm\0--cached\0--\0{name}\0").as_bytes()
    );
    assert_eq!(
        recorded(path.latest_change()),
        format!(
            "git\0-C\0{root}\0--literal-pathspecs\0log\0--remotes\0--oneline\0-1\0--\0{name}\0"
        )
        .as_bytes()
    );
    assert_eq!(
        recorded(path.filter_repo()),
        format!("git\0filter-repo\0--path={name}\0--invert-paths\0").as_bytes()
    );
}

#[cfg(unix)]
#[test]
fn no_git_command_guesses_an_unsafe_or_unrelated_path() {
    let summary = Summary::default();
    for (root, path) in [
        ("/project", "/project/key\nfile"),
        ("/bad\nroot", "/bad\nroot/key"),
        ("/project", "/another/key"),
        ("/project", "/project"),
        ("/project", "/project/.git"),
        ("/project", "/project/../key"),
    ] {
        let mut git = index_entry(Path::new(root));
        git.in_history = Some(false);
        git.staged = Some(true);
        let file = target(Path::new(path), &summary, &git);
        let card = text(&git_card(&git, &file, &[]).lines(0));
        assert!(card.contains("staged in the index"), "{card}");
        assert!(!card.contains("git -C"), "{card}");
        assert!(!text(&depth_lines(&file, 0)).contains("git -C"));

        git.in_history = Some(true);
        git.staged = Some(false);
        git.remote = Remote::Seen;
        let file = target(Path::new(path), &summary, &git);
        let depth = text(&depth_lines(&file, 0));
        assert!(!depth.contains("git -C"), "{depth}");
        assert!(!depth.contains("filter-repo"), "{depth}");
        if root.contains('\n') {
            assert!(!depth.contains("gitleaks"), "{depth}");
        }
    }
}

#[test]
fn snapshot_commands_need_a_literal_mount_or_a_drive_letter() {
    use crate::card::depth::{disk_report, trim_after};
    use crate::explain::Trim;

    let mut volume = TargetVolume::unread(Os::Linux);
    for mount in [None, Some(PathBuf::from("/two\nlines"))] {
        volume.mount = mount;
        assert_eq!(snapshot_listing("btrfs", &volume), None);
        assert_eq!(snapshot_listing("tmutil", &volume), None);
        assert_eq!(snapshot_listing("vss", &volume), None);
        assert_eq!(
            snapshot_listing("zfs", &volume).as_deref(),
            Some("zfs list -t snapshot")
        );
        assert!(trim_after("the fill", &volume, Some(Trim::Plain)).is_empty());
        volume.os = Os::Macos;
        assert!(disk_report(&volume, Path::new("/file")).is_empty());
        volume.os = Os::Linux;
    }
    volume.mount = Some("/home".into());
    volume.lower = Some("/unsafe\tmount".into());
    assert_eq!(snapshot_listing("btrfs", &volume), None);
    volume.drive = Some('D');
    assert_eq!(
        snapshot_listing("vss", &volume).as_deref(),
        Some("vssadmin list shadows /for=D:")
    );
}
