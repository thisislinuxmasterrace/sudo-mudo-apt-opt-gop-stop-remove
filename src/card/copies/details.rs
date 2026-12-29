//! the details list every copy and the commands that can represent its paths exactly.
//! snapshot commands follow the target's own filesystem.

use super::entry::{Action, Entry};
use super::{
    cloud_text, commands, desktop, git_card, shared_text, staged_only, sync_entry, tree_facts,
    written_like,
};
use crate::assessment::known_copies::{GitCopy, GitScope, KnownCopy};
use crate::assessment::target::TargetVolume;
use crate::card::Target;
use crate::card::layout::{Line, glyph, whole, words};
use crate::copies::git::Remote;
use crate::copies::sync::Provider;
use crate::explain::shell_word;
use crate::ui::glyph::Glyph;
use crate::ui::{count, shown};

/// the copies and editor locks of one target in the depth view.
pub(in crate::card) fn depth_lines(target: &Target<'_>, indent: usize) -> Vec<Line> {
    let mut lines = Vec::new();
    for copy in target.shown_copies() {
        let entry = match copy {
            KnownCopy::Git(git) => git_depth(git, target),
            KnownCopy::EditorBackup { path } => {
                let backup = written_like(target.path, path);
                Entry::new(vec![words("editor backup: "), whole(shown(path))]).with(
                    commands::backups("to erase it too:", &[target.path, &backup]),
                )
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
        GitScope::Tree { files } => {
            let mut fact = tree_facts(git, files);
            if files.is_none() {
                fact.push_str("; how many is unknown");
            }
            vec![words(fact)]
        }
        GitScope::File => vec![
            words(format!("tracked: {} ", answer(git.tracked))),
            glyph(Glyph::Fact),
            words(format!(" in history: {} ", answer(git.in_history))),
            glyph(Glyph::Fact),
            words(format!(" on a fetched remote branch: {remote}")),
        ],
    };
    let mut entry = Entry::new(vec![words("git: "), whole(shown(&git.root))]);
    entry.details.push(facts);
    let path = commands::GitPath::of(target, git);
    if staged_only(git) {
        return match path {
            Some(path) => entry.with(Action::inline("unstage it:", path.unstage())),
            None => entry,
        };
    }
    entry = entry.with(Action::text(
        "change exposed passwords or revoke tokens first. forks, clones, ci caches and the hosting service's cached views and pull request refs may keep them",
    ));
    if git.remote == Remote::Seen
        && git.scope == GitScope::File
        && let Some(path) = &path
    {
        entry = entry.with(Action::inline(
            "latest change on fetched branches:",
            path.latest_change(),
        ));
    }
    if let Some(root) = shell_word(&git.root) {
        entry = entry.with(Action::inline(
            "look for other leaks:",
            format!("gitleaks git {root}"),
        ));
    }
    if git.in_history == Some(true)
        && let Some(path) = path
    {
        entry = entry.with(Action::below(
            "dropping it from history is your call; history is never rewritten here. in a fresh clone:",
            path.filter_repo(),
        ));
    }
    entry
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
    let entry = Entry::new(vec![words(text)]);
    match snapshot_listing(tool, volume) {
        Some(command) => entry.with(Action::inline("list them:", command)),
        None => entry,
    }
}

/// the command that lists the snapshots `tool` counted on `volume`.
pub(in crate::card) fn snapshot_listing(tool: &str, volume: &TargetVolume) -> Option<String> {
    let mount = || {
        volume
            .lower
            .as_deref()
            .or(volume.mount.as_deref())
            .and_then(shell_word)
    };
    Some(match tool {
        "btrfs" => format!("sudo btrfs subvolume list -s {}", mount()?),
        "zfs" => "zfs list -t snapshot".to_owned(),
        "vss" => format!(
            "vssadmin list shadows /for={}:",
            volume.drive.filter(char::is_ascii_alphabetic)?
        ),
        _ => format!("diskutil apfs listSnapshots {}", mount()?),
    })
}
