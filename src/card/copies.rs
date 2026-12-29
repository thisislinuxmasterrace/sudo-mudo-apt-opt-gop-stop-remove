//! the copies of known kinds in the card, in the depth view and in `still there:` after the erase.
//! the card gives each kind one line and at most one action; the depth view gives every copy and every
//! command. a command is printed, never run.

mod desktop;
mod details;
mod entry;
mod findings;

use std::path::{Path, PathBuf};

use super::layout::{Line, label, rows, whole, words};
use super::{COPY_LINES, Card, SHOWN_COPIES, Target};
use crate::assessment::known_copies::{
    self, CloudState, GitCopy, GitScope, KnownCopies, KnownCopy,
};
use crate::assessment::not_checked::CouldNotCheck;
use crate::assessment::target::TargetKind;
use crate::cli::NAME;
use crate::copies::git::Remote;
use crate::copies::sync::Provider;
use crate::explain::shell_word;
use crate::ui::paint::Paint;
use crate::ui::{count, count_grouped, shown};
pub(super) use desktop::Covered;
pub(super) use details::{depth_lines, snapshot_listing};
use entry::{Action, Entry};
pub(super) use findings::findings;

/// the copies block of the card: up to three kinds with one action each, or the line that none
/// was found, naming the detectors that gave a full answer for every target. a repository git gave
/// no answer for is not a copy: its line follows the heading or the line that none was found.
pub(super) fn card_lines(card: &Card<'_>, hint: &str) -> Vec<Line> {
    let entries = card_entries(card);
    let unanswered = git_unanswered(card.targets.iter().map(|target| &target.copies));
    if entries
        .iter()
        .all(|entry| Some(entry) == unanswered.as_ref())
    {
        let ran = detectors_ran(card);
        let text = if ran.is_empty() {
            "no copies of known kinds found".to_owned()
        } else {
            format!("no copies of known kinds found ({})", ran.join(", "))
        };
        let mut lines = vec![Line::text(2, text)];
        lines.extend(entries.iter().flat_map(|entry| entry.lines(4)));
        return lines;
    }
    let mut lines = vec![Line::item(
        2,
        vec![label("copies of known kinds:", Paint::Warn)],
    )];
    // up to three kinds, while they fit in the block with room for `and N more` when it follows.
    // the block is measured in rows at 80 columns; the first kind is always shown.
    let mut shown = 0;
    for (index, entry) in entries.iter().enumerate() {
        let mut entry = entry.clone();
        entry.actions.truncate(1);
        let entry = entry.lines(4);
        let more = usize::from(index + 1 < entries.len());
        let needed = rows(&lines) + rows(&entry) + more;
        if index >= SHOWN_COPIES || (index > 0 && needed > COPY_LINES) {
            break;
        }
        lines.extend(entry);
        shown += 1;
    }
    if entries.len() > shown {
        lines.push(Line::text(
            4,
            format!("and {} more ({hint})", entries.len() - shown),
        ));
    }
    lines
}

/// the detectors that ran for every file and tree target.
fn detectors_ran(card: &Card<'_>) -> Vec<&'static str> {
    let mut looked = card
        .targets
        .iter()
        .filter(|target| matches!(target.kind(), TargetKind::File | TargetKind::Dir));
    let Some(first) = looked.next() else {
        return Vec::new();
    };
    let mut names = first.copies.ran.names();
    for target in looked {
        let ran = target.copies.ran.names();
        names.retain(|name| ran.contains(name));
    }
    names
}

/// trash entries count here. a target inside a trash folder gets a note only in the depth view.
fn card_entries(card: &Card<'_>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut add = |entry: Entry| {
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    };
    for target in &card.targets {
        for copy in &target.copies.copies {
            if let KnownCopy::Git(git) = copy {
                add(git_card(git, target, card.excludes));
            }
        }
    }
    if let Some(entry) = git_unanswered(card.targets.iter().map(|target| &target.copies)) {
        add(entry);
    }
    if let Some(entry) = backups_entry(&card.targets, true) {
        add(entry);
    }
    for entry in desktop::Matches::of(&card.targets).card_entries(card.targets.len() > 1) {
        add(entry);
    }
    for target in &card.targets {
        for copy in &target.copies.copies {
            if let KnownCopy::Sync { root, provider } = copy {
                add(sync_entry(root, *provider));
            }
        }
    }
    // one line per state: a refused placeholder is not downloaded, an offline file may be.
    for state in [
        CloudState::NoLocalData,
        CloudState::MayRecall,
        CloudState::Refused,
    ] {
        let placeholders: u64 = card
            .targets
            .iter()
            .flat_map(|target| &target.copies.copies)
            .map(|copy| match copy {
                KnownCopy::Cloud { count, state: kind } if *kind == state => *count,
                _ => 0,
            })
            .sum();
        if placeholders > 0 {
            add(Entry::new(vec![words(cloud_text(placeholders, state))]));
        }
    }
    let shared: u64 = card
        .targets
        .iter()
        .flat_map(|target| &target.copies.copies)
        .map(|copy| match copy {
            KnownCopy::SharedBlocks { count } => *count,
            _ => 0,
        })
        .sum();
    if shared > 0 {
        add(Entry::new(vec![words(shared_text(shared))]));
    }
    for target in &card.targets {
        for copy in &target.copies.copies {
            if let KnownCopy::Snapshots { tool, count, .. } = copy {
                add(Entry::new(vec![words(snapshots_text(
                    target, tool, *count,
                ))]));
            }
        }
    }
    entries
}

/// the git line of the card: what the repository holds, and the one action for a secret.
fn git_card(git: &GitCopy, target: &Target<'_>, excludes: &[String]) -> Entry {
    let root = shown(&git.root);
    if git.erased_with_target {
        return Entry::new(vec![
            words("git: the repository "),
            whole(root),
            words(" is erased with its history; clones and remotes keep theirs"),
        ]);
    }
    let rotate = Action::text("change exposed passwords or revoke tokens. clones may have a copy");
    match git.scope {
        GitScope::Tree { files } => {
            let here = match files {
                Some(files) => format!(
                    "git: {} here {} tracked or in the history of ",
                    count_grouped(files, "file", "files"),
                    if files == 1 { "is" } else { "are" }
                ),
                None => "git: files here are tracked or in the history of ".to_owned(),
            };
            let mut text = vec![words(here), whole(root)];
            if !excludes.is_empty()
                && known_copies::real_path(target.path, target.kind()) == git.root
                && git.root.join(".git").is_dir()
            {
                text.push(words(", and --exclude keeps its .git"));
            }
            Entry::new(text).with(rotate)
        }
        GitScope::File if staged_only(git) => Entry::new(vec![
            words("git: a staged copy is in the index of "),
            whole(root.clone()),
        ])
        .with(Action::below(
            "unstage it:",
            format!(
                "git -C {} --literal-pathspecs rm --cached -- {}",
                shell_word(&root),
                in_repository(target, git)
            ),
        )),
        GitScope::File => {
            let tracked = git.tracked == Some(true);
            let history = git.in_history == Some(true);
            let (lead, tail) = match (tracked, history, git.remote) {
                (true, true, Remote::Seen) => (
                    "git: tracked, in the history of ",
                    " and on a fetched remote",
                ),
                (true, true, Remote::NotSeen) => (
                    "git: tracked and in the history of ",
                    "; not seen on fetched remotes",
                ),
                (true, true, Remote::Unknown) => ("git: tracked and in the history of ", ""),
                (false, true, Remote::Seen) => {
                    ("git: in the history of ", " and on a fetched remote")
                }
                (false, true, Remote::NotSeen) => {
                    ("git: in the history of ", "; not seen on fetched remotes")
                }
                (false, true, Remote::Unknown) => ("git: in the history of ", ""),
                (_, false, _) => ("git: tracked in the index of ", ""),
            };
            let mut text = vec![words(lead), whole(root)];
            if !tail.is_empty() {
                text.push(words(tail));
            }
            let action = if git.remote == Remote::NotSeen {
                Action::text("if ever pushed or copied, change exposed passwords or revoke tokens")
            } else {
                rotate
            };
            Entry::new(text).with(action)
        }
    }
}

/// in the index but in no commit: unstaging removes the only copy git has.
fn staged_only(git: &GitCopy) -> bool {
    git.staged == Some(true) && git.in_history != Some(true)
}

/// git gave no answer for some repository: the card says so in the copies block, and `not
/// checked:` names it first.
fn git_unanswered<'a>(copies: impl Iterator<Item = &'a KnownCopies>) -> Option<Entry> {
    let mut timed_out = false;
    let mut unavailable = false;
    for known in copies {
        timed_out |= known.could_not_check.contains(&CouldNotCheck::Git);
        unavailable |= known
            .could_not_check
            .contains(&CouldNotCheck::GitUnavailable);
    }
    // not "timed out": the same code covers git output over its limit and repositories past the
    // number a tree may ask about, which never ran out of time.
    let reason = if timed_out {
        "no complete answer in 5 s"
    } else if unavailable {
        "git gave no answer"
    } else {
        return None;
    };
    Some(Entry::new(vec![words(format!(
        "git: could not check ({reason})"
    ))]))
}

/// the path of the target inside the repository, for a git command run at its root.
fn in_repository(target: &Target<'_>, git: &GitCopy) -> String {
    let real = known_copies::real_path(target.path, target.kind());
    let inside = match real.strip_prefix(&git.root) {
        Ok(rest) if rest.as_os_str().is_empty() => PathBuf::from("."),
        Ok(rest) => rest.to_path_buf(),
        // a repository inside the tree: all of it is in question.
        Err(_) if git.root.starts_with(&real) => PathBuf::from("."),
        Err(_) => target
            .path
            .file_name()
            .map_or_else(|| target.path.to_path_buf(), PathBuf::from),
    };
    shell_word(&shown(&inside))
}

/// every editor backup of the run in one line, and one command that erases them: with their files
/// for the card of an erase (`with_targets`), alone for `check`, which keeps the files.
fn backups_entry(targets: &[Target<'_>], with_targets: bool) -> Option<Entry> {
    let mut backups = Vec::new();
    let mut command_paths = Vec::new();
    for target in targets {
        let own: Vec<&Path> = target
            .shown_copies()
            .filter_map(|copy| match copy {
                KnownCopy::EditorBackup { path } => Some(path.as_path()),
                _ => None,
            })
            .collect();
        if own.is_empty() {
            continue;
        }
        if with_targets {
            command_paths.push(shell_word(&shown(target.path)));
        }
        for backup in own {
            command_paths.push(shell_word(&shown(&written_like(target.path, backup))));
            backups.push(backup);
        }
    }
    let (first, rest) = backups.split_first()?;
    let shown_paths = SHOWN_COPIES;
    let mut text = vec![
        words(if rest.is_empty() {
            "editor backup: "
        } else {
            "editor backups: "
        }),
        whole(shown(first)),
    ];
    for backup in rest.iter().take(shown_paths - 1) {
        text.extend([words(", "), whole(shown(backup))]);
    }
    if backups.len() > shown_paths {
        text.push(words(format!(", and {} more", backups.len() - shown_paths)));
    }
    let lead = match (rest.is_empty(), with_targets) {
        (true, true) => "to erase it too:",
        (false, true) => "to erase them too:",
        (true, false) => "to erase it:",
        (false, false) => "to erase them:",
    };
    Some(Entry::new(text).with(Action::below(
        lead,
        format!("{NAME} {}", command_paths.join(" ")),
    )))
}

/// a path written like the target it belongs to: from the current directory when the target was
/// given relative and the path is inside it, otherwise in full.
fn written_like(target: &Path, path: &Path) -> PathBuf {
    if target.is_absolute() {
        return path.to_path_buf();
    }
    let Ok(current) = std::env::current_dir() else {
        return path.to_path_buf();
    };
    match path.strip_prefix(&current) {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.to_path_buf(),
        _ => path.to_path_buf(),
    }
}

fn sync_entry(root: &Path, provider: Provider) -> Entry {
    if provider == Provider::Unknown {
        return Entry::new(vec![
            words("sync: "),
            whole(shown(root)),
            words(" is a sync folder. deletion may reach other devices"),
        ])
        .with(Action::text(
            "check the service for deleted files and earlier versions",
        ));
    }
    let name = provider.name();
    Entry::new(vec![words(format!(
        "sync: deleting here may delete the file in {name} too"
    ))])
    .with(Action::text(format!(
        "check {name} for deleted files and earlier versions"
    )))
}

fn cloud_text(placeholders: u64, state: CloudState) -> String {
    match (state, placeholders) {
        (CloudState::NoLocalData, 1) => {
            "cloud: deleting 1 placeholder may delete the file online".to_owned()
        }
        (CloudState::NoLocalData, n) => format!(
            "cloud: deleting {} placeholders may delete the files online",
            crate::ui::grouped(n)
        ),
        (CloudState::MayRecall, 1) => {
            "cloud: 1 file is offline or recalls on access; it may be downloaded first".to_owned()
        }
        (CloudState::MayRecall, n) => format!(
            "cloud: {} files are offline or recall on access; they may be downloaded first",
            crate::ui::grouped(n)
        ),
        (CloudState::Refused, 1) => {
            "cloud: 1 file is a cloud placeholder, which is not erased; delete it through its service"
                .to_owned()
        }
        (CloudState::Refused, n) => format!(
            "cloud: {} files are cloud placeholders, which are not erased; delete them through their service",
            crate::ui::grouped(n)
        ),
    }
}

/// fiemap names neither the other file nor how much of it matches.
fn shared_text(files: u64) -> String {
    let count = count_grouped(files, "file shares", "files share");
    format!("shared blocks: {count} blocks. other files may keep those bytes")
}

fn snapshots_text(target: &Target<'_>, tool: &str, n: usize) -> String {
    let n = n as u64;
    match tool {
        "btrfs" => format!(
            "snapshots: {} of its subvolume may keep older versions",
            count(n, "btrfs snapshot", "btrfs snapshots")
        ),
        "zfs" => format!(
            "snapshots: {} of its dataset may keep older versions",
            count(n, "zfs snapshot", "zfs snapshots")
        ),
        "vss" => {
            let (it, them) = if target.kind() == TargetKind::File {
                ("the file", "it")
            } else {
                ("these files", "them")
            };
            format!(
                "snapshots: {} has {}. those taken while {it} existed may keep {them}",
                target.report.facts.volume.label(),
                count(n, "shadow copy", "shadow copies")
            )
        }
        _ => format!(
            "snapshots: the volume has {} that may keep old versions",
            count(n, "local snapshot", "local snapshots")
        ),
    }
}

/// `still there:` after the erase: the copies tied to the target and the snapshots. a repository
/// erased with the target and the trash folder containing the target are not listed.
pub(super) fn still_there(target: &Target<'_>) -> Vec<String> {
    let mut items = Vec::new();
    for copy in target.shown_copies() {
        let item = match copy {
            KnownCopy::Git(git) if git.erased_with_target => continue,
            KnownCopy::Git(git) if git.scope == GitScope::File && staged_only(git) => {
                "the git index".to_owned()
            }
            KnownCopy::Git(git) if git.in_history == Some(false) => "the git index".to_owned(),
            KnownCopy::Git(_) => "git history".to_owned(),
            KnownCopy::EditorBackup { path } => format!("{} (editor backup)", shown(path)),
            KnownCopy::Sync { provider, .. } if *provider == Provider::Unknown => {
                "possible sync service copies".to_owned()
            }
            KnownCopy::Sync { provider, .. } => format!("possible {} copies", provider.name()),
            KnownCopy::Cloud { .. } => "possible cloud copies".to_owned(),
            KnownCopy::SharedBlocks { .. } => "possible copies of shared blocks".to_owned(),
            KnownCopy::Snapshots { tool, count: n, .. } => {
                let n = *n as u64;
                match *tool {
                    "vss" => count(n, "shadow copy", "shadow copies"),
                    "tmutil" => count(n, "local snapshot", "local snapshots"),
                    tool => count(n, &format!("{tool} snapshot"), &format!("{tool} snapshots")),
                }
            }
            KnownCopy::Trash { .. }
            | KnownCopy::TrashEntry { .. }
            | KnownCopy::Thumbnail { .. } => {
                continue;
            }
        };
        if !items.contains(&item) {
            items.push(item);
        }
    }
    items.extend(desktop::Matches::of(std::slice::from_ref(target)).still_there());
    items
}
