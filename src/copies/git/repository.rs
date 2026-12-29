//! the repository engine: what one work tree's index and history hold for a file or a tree under
//! it. listings are streamed with byte and time limits, and every query of a repository shares one
//! time budget, so many targets in one large repository cannot add up. renames,
//! unreachable objects and the contents of merge commits are not looked at.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::paths::{HISTORY, INDEX, PathSet, REMOTE, STAGED, Scope};
use crate::advisory::{self, Failure};

/// the time every query of one repository may take together.
pub(crate) const BUDGET: Duration = Duration::from_secs(5);
/// the bytes one listing may stream; a listing this long would not finish in the budget anyway.
const STREAM_LIMIT: u64 = 256 * 1024 * 1024;
/// the memory the distinct paths of one tree may take.
const PATHS_LIMIT: usize = 32 * 1024 * 1024;
/// a query that prints a flag has nothing long to say.
const SHORT_LIMIT: u64 = 64 * 1024;

/// whether a fetched remote branch has the path: as of the last fetch, never asked online.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Remote {
    Seen,
    NotSeen,
    /// the query did not finish, or the history it depends on is not known.
    Unknown,
}

impl Remote {
    /// the json `copies[].remote`.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Seen => "seen",
            Self::NotSeen => "not_seen",
            Self::Unknown => "unknown",
        }
    }
}

/// what git knows about a file or a tree. a value is `None` when git could not tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Answer {
    /// the index holds the path, or a path under the tree.
    pub(crate) tracked: bool,
    /// a commit reachable from any ref changed the path, or a path under the tree. a shallow
    /// clone can only say yes.
    pub(crate) in_history: Option<bool>,
    /// a staged addition at a path absent from history, excluding intent-to-add entries.
    pub(crate) staged: Option<bool>,
    pub(crate) remote: Remote,
    /// trees only: the distinct paths under the tree that are tracked or in the history.
    pub(crate) files: Option<u64>,
    /// why a later query gave no answer, when one did not.
    pub(crate) stopped: Option<Failure>,
}

impl Answer {
    /// whether this is a copy: anything in the index or the history.
    pub(crate) fn is_copy(&self) -> bool {
        self.tracked || self.in_history == Some(true) || self.files.is_some_and(|files| files > 0)
    }
}

/// one work tree, opened once per run.
#[derive(Debug)]
pub(crate) struct Repository {
    root: PathBuf,
    deadline: Instant,
    shallow: bool,
}

impl Repository {
    /// opens the work tree at `root` with the whole budget. a missing git, an unknown invoking
    /// user, a directory that is not a work tree of a repository that user may read, or a git
    /// that fails is `Unavailable`.
    /// opens the work tree with its own budget, cut short by `run_deadline`, the end of the time
    /// that every repository of the run shares. a run already past it gets a timeout at once.
    pub(crate) fn open_until(root: &Path, run_deadline: Instant) -> Result<Self, Failure> {
        let now = Instant::now();
        if now >= run_deadline {
            return Err(Failure::Timeout);
        }
        Self::open_with(root, (now + BUDGET).min(run_deadline) - now)
    }

    pub(crate) fn open_with(root: &Path, budget: Duration) -> Result<Self, Failure> {
        let deadline = Instant::now() + budget;
        let mut out = Vec::new();
        let command = super::command(root).ok_or(Failure::Unavailable)?;
        run(
            super::with_args(command, &["rev-parse", "--is-shallow-repository"], None),
            deadline,
            SHORT_LIMIT,
            |bytes| {
                out.extend_from_slice(bytes);
                true
            },
        )?;
        let shallow = parse_shallow(&out).ok_or(Failure::Unavailable)?;
        Ok(Self {
            root: root.to_path_buf(),
            deadline,
            shallow,
        })
    }

    /// a shallow clone lacks the older history: a path found nowhere may still be in it.
    pub(crate) fn is_shallow(&self) -> bool {
        self.shallow
    }

    /// one file, at `relative` from the root: whether the index has it, whether a commit has it,
    /// and whether a fetched remote branch has it.
    pub(crate) fn file(&self, relative: &Path) -> Result<Answer, Failure> {
        self.inspect(relative, Scope::file(relative))
    }

    /// a tree, at `relative` from the root (`.` for the whole work tree): the same, and how many
    /// distinct paths under it the index or the history has.
    pub(crate) fn tree(&self, relative: &Path) -> Result<Answer, Failure> {
        self.inspect(relative, Scope::tree(relative))
    }

    fn inspect(&self, relative: &Path, scope: Scope) -> Result<Answer, Failure> {
        let mut set = PathSet::new(PATHS_LIMIT, scope);
        let index = self.list(&["ls-files", "-z", "--cached"], relative, &mut set, INDEX);
        let mut answer = Answer {
            tracked: set.seen(INDEX),
            in_history: None,
            staged: None,
            remote: Remote::Unknown,
            files: None,
            stopped: None,
        };
        if let Err(failure) = index {
            // an index listing cut by its limits still showed tracked paths.
            return if answer.tracked && failure != Failure::Unavailable {
                answer.stopped = Some(failure);
                Ok(answer)
            } else {
                Err(failure)
            };
        }
        // the reflogs keep amended or reset commits and older stash entries.
        if let Err(failure) = self.log(&["--all", "--reflog"], relative, &mut set, HISTORY) {
            answer.in_history = set.seen(HISTORY).then_some(true);
            answer.stopped = Some(failure);
            return Ok(answer);
        }
        answer.in_history = self.history(set.seen(HISTORY));
        // a shallow history may miss paths, so neither the count nor "only in the index" is known.
        if !self.shallow {
            if set.is_tree() {
                answer.files = Some(set.len());
            }
            match self.staged(relative, &mut set) {
                Ok(staged) => answer.staged = Some(staged),
                Err(failure) => {
                    answer.stopped = Some(failure);
                    return Ok(answer);
                }
            }
        } else if !set.is_tree() && set.seen(HISTORY) {
            answer.staged = Some(false);
        }
        answer.remote = self.remote(answer.in_history, relative, &mut set, &mut answer.stopped);
        Ok(answer)
    }

    /// an index entry alone can be a promise to add the file later. only query the cached
    /// diff when at least one tracked path has never appeared in the history.
    fn staged(&self, relative: &Path, set: &mut PathSet) -> Result<bool, Failure> {
        if !set.any_only(INDEX) {
            return Ok(false);
        }
        let args = [
            "diff",
            "--cached",
            "--ita-invisible-in-index",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--diff-filter=A",
            "--name-only",
            "-z",
        ];
        self.list(&args, relative, set, STAGED)?;
        Ok(set.any_only(INDEX | STAGED))
    }

    /// what a history search that found `found` says, given the depth of the clone.
    fn history(&self, found: bool) -> Option<bool> {
        if found || !self.shallow {
            Some(found)
        } else {
            None
        }
    }

    /// remote branches are part of the history: a path that no commit has is on none of them.
    fn remote(
        &self,
        in_history: Option<bool>,
        relative: &Path,
        set: &mut PathSet,
        stopped: &mut Option<Failure>,
    ) -> Remote {
        match in_history {
            Some(false) => Remote::NotSeen,
            None => Remote::Unknown,
            Some(true) => match self.log(&["--remotes"], relative, set, REMOTE) {
                Ok(()) if set.seen(REMOTE) => Remote::Seen,
                Ok(()) => Remote::NotSeen,
                Err(failure) => {
                    *stopped = Some(failure);
                    Remote::Unknown
                }
            },
        }
    }

    fn log(
        &self,
        refs: &[&str],
        relative: &Path,
        set: &mut PathSet,
        flag: u8,
    ) -> Result<(), Failure> {
        let mut args = history_args(refs);
        // only a tree count needs every change. for a yes or no, the latest change
        // usually suffices. if it changed a different kind of path, look further back.
        if flag == REMOTE || !set.is_tree() {
            args.push("-1");
            let listed = self.list(&args, relative, set, flag)?;
            if !listed || set.seen(flag) {
                return Ok(());
            }
            args.pop();
        }
        self.list(&args, relative, set, flag)?;
        Ok(())
    }

    /// streams nul-separated names into `set`. true if git emitted anything before filtering.
    fn list(
        &self,
        args: &[&str],
        relative: &Path,
        set: &mut PathSet,
        flag: u8,
    ) -> Result<bool, Failure> {
        let command = super::command(&self.root).ok_or(Failure::Unavailable)?;
        let mut listed = false;
        run(
            super::with_args(command, args, relative.as_os_str()),
            self.deadline,
            STREAM_LIMIT,
            |bytes| {
                listed = true;
                set.feed(bytes, flag)
            },
        )?;
        if set.complete() {
            Ok(listed)
        } else {
            Err(Failure::Unavailable)
        }
    }
}

/// a git log that never runs a configured diff or text conversion and never follows renames. the
/// full history is walked: by default a path-limited log follows only the parent a merge is the
/// same as, and so misses a side branch that added the path and removed it again before the merge.
fn history_args<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let mut all = vec![
        "log",
        "--full-history",
        "--no-merges",
        "--root",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        "-z",
        "--format=",
        "--name-only",
    ];
    all.extend_from_slice(args);
    all
}

/// a query that finished, failed or ran out of time; a failing git is no answer.
fn run(
    mut command: std::process::Command,
    deadline: Instant,
    limit: u64,
    sink: impl FnMut(&[u8]) -> bool,
) -> Result<(), Failure> {
    let status = advisory::stream(&mut command, deadline, limit, sink)?;
    if status.success() {
        Ok(())
    } else {
        Err(Failure::Unavailable)
    }
}

/// `git rev-parse --is-shallow-repository` prints `true` or `false`; a git too old for the option
/// prints the option back.
fn parse_shallow(out: &[u8]) -> Option<bool> {
    match out.trim_ascii() {
        b"true" => Some(true),
        b"false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_past_its_shared_time_asks_no_more_repositories() {
        let dir = tempfile::tempdir().unwrap();
        let spent = Instant::now();
        assert_eq!(
            Repository::open_until(dir.path(), spent).unwrap_err(),
            Failure::Timeout
        );
    }

    #[test]
    fn the_shallow_flag_is_true_false_or_no_answer() {
        assert_eq!(parse_shallow(b"true\n"), Some(true));
        assert_eq!(parse_shallow(b"false\n"), Some(false));
        assert_eq!(parse_shallow(b"--is-shallow-repository\n"), None);
        assert_eq!(parse_shallow(b""), None);
    }

    fn repository(shallow: bool) -> Repository {
        Repository {
            root: PathBuf::from("/nowhere"),
            deadline: Instant::now(),
            shallow,
        }
    }

    #[test]
    fn a_shallow_clone_can_only_say_that_history_has_the_path() {
        assert_eq!(repository(false).history(false), Some(false));
        assert_eq!(repository(false).history(true), Some(true));
        assert_eq!(repository(true).history(true), Some(true));
        assert_eq!(repository(true).history(false), None);
    }

    #[test]
    fn remote_branches_are_asked_only_for_a_path_in_the_history() {
        let mut stopped = None;
        let repository = repository(false);
        let mut set = PathSet::new(PATHS_LIMIT, Scope::file(Path::new("a")));
        assert_eq!(
            repository.remote(Some(false), Path::new("a"), &mut set, &mut stopped),
            Remote::NotSeen
        );
        assert_eq!(
            repository.remote(None, Path::new("a"), &mut set, &mut stopped),
            Remote::Unknown
        );
        assert_eq!(stopped, None);
        // this repository cannot be asked (no invoking user, or its budget is spent): a query
        // without an answer is unknown, never "not seen".
        assert_eq!(
            repository.remote(Some(true), Path::new("a"), &mut set, &mut stopped),
            Remote::Unknown
        );
        assert!(stopped.is_some());
    }

    #[test]
    fn a_copy_is_anything_in_the_index_or_the_history() {
        let none = Answer {
            tracked: false,
            in_history: Some(false),
            staged: Some(false),
            remote: Remote::NotSeen,
            files: Some(0),
            stopped: None,
        };
        assert!(!none.is_copy());
        assert!(
            Answer {
                tracked: true,
                ..none
            }
            .is_copy()
        );
        assert!(
            Answer {
                in_history: Some(true),
                ..none
            }
            .is_copy()
        );
        assert!(
            !Answer {
                in_history: None,
                ..none
            }
            .is_copy()
        );
        let codes = [Remote::Seen, Remote::NotSeen, Remote::Unknown].map(Remote::code);
        assert_eq!(codes, ["seen", "not_seen", "unknown"]);
    }
}
