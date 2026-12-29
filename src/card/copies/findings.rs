//! the copies of one target as `check` lists them under its path: the card's texts, one line per
//! copy or kind of copy, each marked with whether it counts for the exit code.

use super::{
    Entry, Target, backups_entry, cloud_text, desktop, git_card, git_unanswered, shared_text,
    snapshots_text, sync_entry,
};
use crate::assessment::known_copies::KnownCopy;
use crate::card::layout::{Line, Span, whole, words};
use crate::ui::shown;

/// one line of `check` under a target: the copy's text, the same with its actions at the indent
/// asked for, and whether it counts for the exit code.
pub(in crate::card) struct Finding {
    pub(in crate::card) text: Vec<Span>,
    pub(in crate::card) with_actions: Vec<Line>,
    pub(in crate::card) fails: bool,
    /// a copy tied to the target itself. snapshots of the volume, a repository an erase would take
    /// with it and the line that git gave no answer are not.
    pub(in crate::card) tied: bool,
}

fn add(entries: &mut Vec<(Entry, bool, bool)>, entry: Entry, counts: bool, tied: bool) {
    match entries.iter_mut().find(|(known, _, _)| *known == entry) {
        Some((_, counted, was_tied)) => {
            *counted |= counts;
            *was_tied |= tied;
        }
        None => entries.push((entry, counts, tied)),
    }
}

/// the copies of one target in the card's order. `fails` says which copies count.
pub(in crate::card) fn findings(
    target: &Target<'_>,
    excludes: &[String],
    fails: &dyn Fn(&KnownCopy) -> bool,
    indent: usize,
) -> Vec<Finding> {
    let mut entries: Vec<(Entry, bool, bool)> = Vec::new();
    let copies = &target.copies.copies;
    for copy in copies {
        if let KnownCopy::Git(git) = copy {
            // nothing is erased here: the line says what an erase of the target would take.
            let entry = if git.erased_with_target {
                Entry::new(vec![
                    words("git: the repository "),
                    whole(shown(&git.root)),
                    words(
                        " is part of this path; erasing it takes the history, clones and remotes keep theirs",
                    ),
                ])
            } else {
                git_card(git, target, excludes)
            };
            add(&mut entries, entry, fails(copy), copy.fails());
        }
    }
    if let Some(entry) = git_unanswered(std::iter::once(&target.copies)) {
        add(&mut entries, entry, false, false);
    }
    if let Some(entry) = backups_entry(std::slice::from_ref(target), false) {
        let counts = copies
            .iter()
            .any(|copy| matches!(copy, KnownCopy::EditorBackup { .. }) && fails(copy));
        add(&mut entries, entry, counts, true);
    }
    // each desktop record names a distinct file. comparing every pair of rendered paths
    // would make a large trash directory quadratic and merge names that escape alike.
    let mut rest = Vec::new();
    for copy in copies {
        let entry = match copy {
            KnownCopy::TrashEntry { path, date, .. } => {
                entries.push((desktop::trash(path, date.as_deref()), fails(copy), true));
                continue;
            }
            KnownCopy::Thumbnail { path, .. } => {
                entries.push((desktop::thumbnail(path), fails(copy), true));
                continue;
            }
            KnownCopy::Sync { root, provider } => sync_entry(root, *provider),
            KnownCopy::Cloud { count, state } => {
                Entry::new(vec![words(cloud_text(*count, *state))])
            }
            KnownCopy::SharedBlocks { count } => Entry::new(vec![words(shared_text(*count))]),
            KnownCopy::Snapshots { tool, count, .. } => {
                Entry::new(vec![words(snapshots_text(target, tool, *count))])
            }
            KnownCopy::Git(_) | KnownCopy::EditorBackup { .. } | KnownCopy::Trash { .. } => {
                continue;
            }
        };
        add(&mut rest, entry, fails(copy), copy.fails());
    }
    entries
        .into_iter()
        .chain(rest)
        .map(|(entry, counts, tied)| Finding {
            with_actions: entry.lines(indent),
            text: entry.text,
            fails: counts,
            tied,
        })
        .collect()
}
