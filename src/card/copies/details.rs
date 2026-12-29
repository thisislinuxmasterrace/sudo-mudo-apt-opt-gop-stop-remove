//! the copies of one target in the details of `-v` and `?`: every copy, with every action and its
//! exact command. the snapshot commands follow the target's own filesystem.

use super::entry::{Action, Entry};
use super::{
    cloud_text, desktop, git_card, in_repository, shared_text, staged_only, sync_entry,
    written_like,
};
use crate::assessment::known_copies::{GitCopy, GitScope, KnownCopy};
use crate::assessment::target::TargetVolume;
use crate::card::Target;
use crate::card::layout::{Line, glyph, whole, words};
use crate::cli::NAME;
use crate::copies::git::Remote;
use crate::copies::sync::Provider;
use crate::explain::shell_word;
use crate::ui::glyph::Glyph;
use crate::ui::{count, count_grouped, shown};

/// the copies of one target in the depth view: every copy, with every action and command.
pub(in crate::card) fn depth_lines(target: &Target<'_>, indent: usize) -> Vec<Line> {
    let mut lines = Vec::new();
    for copy in target.shown_copies() {
        let entry = match copy {
            KnownCopy::Git(git) => git_depth(git, target),
            KnownCopy::EditorBackup { path } => {
                Entry::new(vec![words("editor backup: "), whole(shown(path))]).with(Action::below(
                    "to erase it too:",
                    format!(
                        "{NAME} {} {}",
                        shell_word(&shown(target.path)),
                        shell_word(&shown(&written_like(target.path, path)))
                    ),
                ))
            }
            KnownCopy::Sync { root, provider } => {
                let mut entry = sync_entry(root, *provider);
                if *provider != Provider::Unknown {
                    entry.text = vec![
                        words("sync: "),
                        whole(shown(root)),
                        words(format!(
                            " ({}). deletion may reach other devices",
                            provider.name()
                        )),
                    ];
                }
                entry
            }
            KnownCopy::Trash { root } => Entry::new(vec![
                words("trash: inside the trash folder "),
                whole(shown(root)),
                words("; other trash folders may hold more copies"),
            ]),
            KnownCopy::TrashEntry { path, date, .. } => desktop::trash(path, date.as_deref()),
            KnownCopy::Thumbnail { path, .. } => desktop::thumbnail(path),
            KnownCopy::Cloud { count, state } => {
                Entry::new(vec![words(cloud_text(*count, *state))])
            }
            KnownCopy::SharedBlocks { count } => Entry::new(vec![words(shared_text(*count))]),
            KnownCopy::Snapshots { tool, count, .. } => snapshots_depth(target, tool, *count),
        };
        lines.extend(entry.lines(indent));
    }
    for lock in &target.copies.open_in_editor {
        lines.push(Line::item(
            indent,
            vec![
                words("open in an editor: "),
                whole(shown(lock)),
                words(" is an editor's lock; save and close the file first"),
            ],
        ));
    }
    lines
}

/// a repository in the depth view: its answers, then what to do, in order: rotate a secret,
/// find where it went, look for other leaks, and only then, as the reader's own call, history.
fn git_depth(git: &GitCopy, target: &Target<'_>) -> Entry {
    if git.erased_with_target {
        return git_card(git, target, &[]);
    }
    let root = shown(&git.root);
    let inside = in_repository(target, git);
    let answer = |value: Option<bool>| match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    let remote = match git.remote {
        Remote::Seen => "yes",
        Remote::NotSeen => "no",
        Remote::Unknown => "unknown",
    };
    let facts = match git.scope {
        GitScope::Tree { files: Some(files) } => vec![words(format!(
            "{} here {} tracked or in the history",
            count_grouped(files, "file", "files"),
            if files == 1 { "is" } else { "are" }
        ))],
        GitScope::Tree { files: None } => vec![words(
            "files here are tracked or in the history; how many is unknown",
        )],
        GitScope::File => vec![
            words(format!("tracked: {} ", answer(git.tracked))),
            glyph(Glyph::Fact),
            words(format!(" in history: {} ", answer(git.in_history))),
            glyph(Glyph::Fact),
            words(format!(" on a fetched remote branch: {remote}")),
        ],
    };
    let mut entry = Entry::new(vec![words("git: "), whole(root.clone())]);
    entry.details.push(facts);
    if staged_only(git) {
        return entry.with(Action::inline(
            "unstage it:",
            format!(
                "git -C {} --literal-pathspecs rm --cached -- {inside}",
                shell_word(&root)
            ),
        ));
    }
    entry = entry.with(Action::text(
        "change exposed passwords or revoke tokens first. forks, clones, ci caches and the hosting service's cached views and pull request refs may keep them",
    ));
    if git.remote == Remote::Seen && git.scope == GitScope::File {
        entry = entry.with(Action::inline(
            "latest change on fetched branches:",
            format!(
                "git -C {} --literal-pathspecs log --remotes --oneline -1 -- {inside}",
                shell_word(&root)
            ),
        ));
    }
    entry = entry.with(Action::inline(
        "look for other leaks:",
        format!("gitleaks git {}", shell_word(&root)),
    ));
    entry.with(Action::below(
        "dropping it from history is your call; history is never rewritten here. in a fresh clone:",
        format!("git filter-repo --path {inside} --invert-paths"),
    ))
}

/// the snapshots of the target's subvolume, dataset or volume, with the command that lists them.
fn snapshots_depth(target: &Target<'_>, tool: &str, n: usize) -> Entry {
    let volume = &target.report.facts.volume;
    let at = volume
        .lower
        .as_deref()
        .or(volume.mount.as_deref())
        .map(|mount| format!(" at {}", shown(mount)))
        .unwrap_or_default();
    let n64 = n as u64;
    let text = match tool {
        "btrfs" => format!(
            "snapshots: {} of the btrfs subvolume{at}",
            count(n64, "direct snapshot", "direct snapshots")
        ),
        "zfs" => format!(
            "snapshots: {} of the zfs dataset{at}",
            count(n64, "snapshot", "snapshots")
        ),
        "vss" => format!(
            "snapshots: {} has {}",
            volume.label(),
            count(n64, "shadow copy", "shadow copies")
        ),
        _ => format!(
            "snapshots: the volume{at} has {}",
            count(n64, "local snapshot", "local snapshots")
        ),
    };
    Entry::new(vec![words(text)]).with(Action::inline("list them:", snapshot_listing(tool, volume)))
}

/// the command that lists the snapshots `tool` counted on `volume`.
pub(in crate::card) fn snapshot_listing(tool: &str, volume: &TargetVolume) -> String {
    let mount = || {
        volume
            .lower
            .as_ref()
            .or(volume.mount.as_ref())
            .map_or_else(|| "<mount>".to_owned(), |mount| shell_word(&shown(mount)))
    };
    match tool {
        "btrfs" => format!("sudo btrfs subvolume list -s {}", mount()),
        "zfs" => "zfs list -t snapshot".to_owned(),
        "vss" => format!(
            "vssadmin list shadows /for={}:",
            volume
                .drive
                .map_or_else(|| "<letter>".to_owned(), String::from)
        ),
        _ => format!("diskutil apfs listSnapshots {}", mount()),
    }
}
