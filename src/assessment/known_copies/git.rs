//! the git part of the copies pass: which repositories hold a target's data, which go with it, and
//! what their index and history say. each repository is opened once per run and keeps one time
//! budget for all the targets in it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{GitCopy, GitScope, KnownCopies, KnownCopy, Resolved};
use crate::advisory::Failure;
use crate::assessment::not_checked::CouldNotCheck;
use crate::assessment::target::TargetKind;
use crate::copies::git::{Answer, Repository};
use crate::preview::Summary;

/// how many repositories inside one tree that keep their history (a linked work tree, a submodule,
/// an excluded `.git`) are asked; more is a check that could not run.
pub(super) const NESTED_QUERIES: usize = 4;

/// the time every repository of a run shares, on top of each one's own budget, so many work trees
/// cannot add up to minutes before the card.
const RUN_BUDGET: Duration = Duration::from_secs(15);

/// the state of one run's copies pass.
#[derive(Debug, Default)]
pub(super) struct Pass {
    repositories: HashMap<PathBuf, Result<Repository, Failure>>,
    /// set when the first repository is opened.
    run_deadline: Option<Instant>,
}

impl Pass {
    /// the git copies of a target whose nearest work tree root is `above`.
    pub(super) fn add_git(
        &mut self,
        resolved: &Resolved,
        kind: TargetKind,
        above: Option<&Path>,
        summary: &Summary,
        known: &mut KnownCopies,
    ) {
        let target = resolved.real.as_path();
        let tree = GitScope::Tree { files: None };
        // a named `.git` has no parent listing in this walk. its own summary must cover it.
        if kind == TargetKind::Dir
            && target.file_name().is_some_and(|name| name == ".git")
            && let Some(root) = target.parent()
        {
            let erased = covered(summary) && crate::copies::git::local_history(root);
            known.ran.git = self.work_tree(root, erased, known);
            return;
        }
        let nested = nested(summary, resolved);
        let mut ran = true;
        if let Some(root) = above {
            let relative = target.strip_prefix(root).unwrap_or(Path::new(""));
            if kind == TargetKind::File {
                ran &= self.ask(root, relative, GitScope::File, known);
            } else if relative.as_os_str().is_empty() {
                // the existence of `.git` alone says nothing about what the walk covered.
                let erased = nested
                    .iter()
                    .any(|(nested, erased)| nested == root && *erased);
                ran &= self.work_tree(root, erased, known);
            } else {
                ran &= self.ask(root, relative, tree, known);
            }
        }
        let mut asked = 0;
        for (root, erased) in nested
            .iter()
            .filter(|(nested, _)| Some(nested.as_path()) != above)
        {
            if !*erased && asked == NESTED_QUERIES {
                ran = false;
                known.could_not(CouldNotCheck::GitRepositoryLimit);
                continue;
            }
            asked += usize::from(!*erased);
            ran &= self.work_tree(root, *erased, known);
        }
        known.ran.git = ran;
    }

    fn work_tree(&mut self, root: &Path, erased: bool, known: &mut KnownCopies) -> bool {
        let scope = GitScope::Tree { files: None };
        if !erased {
            return self.ask(root, Path::new("."), scope, known);
        }
        known
            .copies
            .push(KnownCopy::Git(GitCopy::erased(root.to_path_buf(), scope)));
        true
    }

    /// bind mounts can give the same entry different work tree paths. the retained walk
    /// already covered repositories inside the entry, so only check enclosing work trees.
    #[cfg(unix)]
    pub(super) fn add_aliases(
        &mut self,
        target: &Resolved,
        kind: TargetKind,
        aliases: &[PathBuf],
        known: &mut KnownCopies,
    ) {
        use std::os::unix::fs::MetadataExt;

        let identity = |path: &Path| {
            let meta = std::fs::symlink_metadata(path).ok()?;
            let matches = match kind {
                TargetKind::File => meta.is_file(),
                TargetKind::Dir => meta.is_dir(),
                _ => false,
            };
            matches.then(|| (meta.dev(), meta.ino()))
        };
        let original = identity(&target.real);
        let mut seen = std::collections::HashSet::new();
        for path in aliases {
            let alias = Resolved::of(path, kind);
            if !target.verified
                || !alias.verified
                || original.is_none()
                || identity(path) != original
                || (alias.real != *path && identity(&alias.real) != original)
            {
                known.could_not(CouldNotCheck::TargetMetadata);
                known.ran.git = false;
                continue;
            }
            if alias.real == target.real || !seen.insert(alias.real.clone()) {
                continue;
            }
            let Some(parent) = alias.real.parent() else {
                continue;
            };
            let dir = if kind == TargetKind::Dir {
                alias.real.as_path()
            } else {
                parent
            };
            let Some(root) = crate::copies::ancestry(dir).git else {
                continue;
            };
            let Ok(relative) = alias.real.strip_prefix(&root) else {
                continue;
            };
            if relative.as_os_str().is_empty() {
                continue;
            }
            known.ambiguous_git_path = true;
            let scope = if kind == TargetKind::Dir {
                GitScope::Tree { files: None }
            } else {
                GitScope::File
            };
            known.ran.git &= self.ask(&root, relative, scope, known);
        }
    }

    /// asks the repository at `root` about `relative`, and adds a copy when git has it. true when
    /// the answer is complete.
    fn ask(
        &mut self,
        root: &Path,
        relative: &Path,
        scope: GitScope,
        known: &mut KnownCopies,
    ) -> bool {
        let repository = match self
            .repositories
            .entry(root.to_path_buf())
            .or_insert_with(|| {
                let run_deadline = *self
                    .run_deadline
                    .get_or_insert_with(|| Instant::now() + RUN_BUDGET);
                Repository::open_until(root, run_deadline)
            }) {
            Ok(repository) => repository,
            Err(failure) => {
                unanswered(*failure, known);
                return false;
            }
        };
        let answer = match scope {
            GitScope::File => repository.file(relative),
            GitScope::Tree { .. } => repository.tree(relative),
        };
        let shallow = repository.is_shallow();
        if shallow {
            known.could_not(CouldNotCheck::GitHistoryShallow);
        }
        match answer {
            Ok(answer) => {
                if let Some(failure) = answer.stopped {
                    unanswered(failure, known);
                }
                if answer.is_copy() {
                    let finding = KnownCopy::Git(copy(root.to_path_buf(), &answer, scope));
                    if !known.copies.contains(&finding) {
                        known.copies.push(finding);
                    }
                }
                answer.stopped.is_none() && !shallow
            }
            Err(failure) => {
                unanswered(failure, known);
                false
            }
        }
    }
}

fn covered(summary: &Summary) -> bool {
    #[cfg(target_os = "linux")]
    if summary.contains_protected {
        return false;
    }
    summary.dirs > 0 && !summary.incomplete() && !summary.depth_limited
}

/// the repositories the walk met inside a tree, at the target's resolved path, and whether each
/// goes with the tree. a `.git` file whose history lives inside a `.git` directory that the erase
/// removes, as for a linked work tree of a repository in the tree or a submodule kept in its
/// `.git/modules`, goes with it too.
fn nested(summary: &Summary, resolved: &Resolved) -> Vec<(PathBuf, bool)> {
    let roots: Vec<(PathBuf, bool)> = summary
        .repositories
        .iter()
        .map(|repository| {
            let root = resolved.walked(&repository.root);
            let erased = repository.history_erased && crate::copies::git::local_history(&root);
            (root, erased)
        })
        .collect();
    let erased: Vec<PathBuf> = roots
        .iter()
        .filter(|(_, erased)| *erased)
        .filter_map(|(root, _)| std::fs::canonicalize(root.join(".git")).ok())
        .collect();
    if erased.is_empty() {
        return roots;
    }
    roots
        .into_iter()
        .map(|(root, history_erased)| {
            let erased = history_erased
                || crate::copies::git::history_dir(&root)
                    .is_some_and(|history| erased.iter().any(|dir| history.starts_with(dir)));
            (root, erased)
        })
        .collect()
}

fn copy(root: PathBuf, answer: &Answer, scope: GitScope) -> GitCopy {
    GitCopy {
        root,
        erased_with_target: false,
        tracked: Some(answer.tracked),
        staged: answer.staged,
        in_history: answer.in_history,
        remote: answer.remote,
        scope: match scope {
            GitScope::File => GitScope::File,
            GitScope::Tree { .. } => GitScope::Tree {
                files: answer.files,
            },
        },
    }
}

/// git that ran out of time or printed more than its limits could not check. a missing or failing
/// git, or a work tree whose repository the invoking user may not read, gave no answer for a
/// repository that is there: that is a check apart, so it is never read as none found.
pub(super) fn unanswered(failure: Failure, known: &mut KnownCopies) {
    known.could_not(match failure {
        Failure::Unavailable => CouldNotCheck::GitUnavailable,
        Failure::Timeout | Failure::TooLarge => CouldNotCheck::Git,
    });
}
