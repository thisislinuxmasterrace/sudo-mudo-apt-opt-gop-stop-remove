//! the copies of one target as `check` lists them under its path: the card's texts, one line per
//! copy or kind of copy, each marked with whether it counts for the exit code.

use super::{
    Entry, Target, backups_entry, cloud_text, git_card, git_unanswered, snapshots_text, sync_entry,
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
    /// false for the line that git gave no answer, which is not a copy.
    pub(in crate::card) copy: bool,
}

/// the copies of one target in the card's order: git, a git that gave no answer, editor backups,
/// sync, cloud, snapshots. the trash is only in the json document. `fails` says which copies
/// count.
pub(in crate::card) fn findings(
    target: &Target<'_>,
    excludes: &[String],
    fails: &dyn Fn(&KnownCopy) -> bool,
    indent: usize,
) -> Vec<Finding> {
    let mut entries: Vec<(Entry, bool)> = Vec::new();
    let mut add = |entry: Entry, counts: bool| match entries.iter_mut().find(|(e, _)| *e == entry) {
        Some((_, counted)) => *counted |= counts,
        None => entries.push((entry, counts)),
    };
    let unanswered = git_unanswered(std::iter::once(&target.copies));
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
            add(entry, fails(copy));
        }
    }
    if let Some(entry) = &unanswered {
        add(entry.clone(), false);
    }
    if let Some(entry) = backups_entry(std::slice::from_ref(target)) {
        let counts = copies
            .iter()
            .any(|copy| matches!(copy, KnownCopy::EditorBackup { .. }) && fails(copy));
        add(entry, counts);
    }
    for copy in copies {
        let entry = match copy {
            KnownCopy::Sync { root, provider } => sync_entry(root, *provider),
            KnownCopy::Cloud { count, state } => {
                Entry::new(vec![words(cloud_text(*count, *state))])
            }
            KnownCopy::Snapshots { tool, count, .. } => {
                Entry::new(vec![words(snapshots_text(target, tool, *count))])
            }
            KnownCopy::Git(_) | KnownCopy::EditorBackup { .. } | KnownCopy::Trash { .. } => {
                continue;
            }
        };
        add(entry, fails(copy));
    }
    entries
        .into_iter()
        .map(|(entry, counts)| Finding {
            copy: Some(&entry) != unanswered.as_ref(),
            with_actions: entry.lines(indent),
            text: entry.text,
            fails: counts,
        })
        .collect()
}
