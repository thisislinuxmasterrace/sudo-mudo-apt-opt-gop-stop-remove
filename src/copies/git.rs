//! read-only git queries: the repository engine of the copies pass (`Repository`), with the
//! protections every git command here shares.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

mod paths;
mod repository;

pub(crate) use repository::{Answer, Remote, Repository};

/// a git command in the work tree at `root`, with every protection the queries share: git runs as
/// the invoking user, with no inherited `GIT_*` variables, no system or global configuration, no
/// pager, fsmonitor, signature check, replace refs, lazy fetch, transport or prompt, and pathspecs
/// taken literally. `None` when the invoking user is unknown: the query must not run then.
fn command(root: &Path) -> Option<Command> {
    let mut command = Command::new("git");
    command.current_dir(root);
    // the environment of the caller can point git at another repository, index or object store,
    // or turn on tracing and pathspec magic.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .args([
            "--no-pager",
            "--no-optional-locks",
            "--no-replace-objects",
            "--literal-pathspecs",
        ])
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "log.showSignature=false"])
        .args(["-c", "log.follow=false"])
        .args(["-c", "color.ui=false"])
        // a partial clone fetches missing objects on demand, which `GIT_NO_LAZY_FETCH` stops only
        // in git 2.44 and later. refusing every transport (git 2.12 and later) also stops the fetch
        // before it starts ssh or a command that the repository's configuration names.
        .args(["-c", "protocol.allow=never"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    // a broken `.git` at the root must not make git look for a repository further up, and answer
    // for that one instead. a parent whose name holds the list separator cannot be a ceiling; it
    // is left out and discovery may go up from a broken root.
    if let Some(parent) = root.parent()
        && !parent.as_os_str().is_empty()
        && !parent
            .as_os_str()
            .to_string_lossy()
            .contains(if cfg!(windows) { ';' } else { ':' })
    {
        command.env("GIT_CEILING_DIRECTORIES", parent);
    }
    // git runs as the invoking user, which is root only when root itself invoked sudo: an untrusted
    // repository would otherwise run its configuration with root rights. as that user git applies
    // its own ownership check (`safe.directory`), so a repository owned by someone else gives no
    // fact. without a known user there is no fact either.
    #[cfg(unix)]
    if !crate::invocation::run_as_sudo_user(&mut command) {
        return None;
    }
    Some(command)
}

/// the most a `.git` file or a `commondir` file is read: either holds one path.
const POINTER_LIMIT: u64 = 4096;

/// a complete walk of a git directory can still leave the objects elsewhere.
/// ask git when a shared directory or a link redirects storage.
pub(crate) fn local_history(root: &Path) -> bool {
    let dir = root.join(".git");
    let missing = |err: &std::io::Error| err.kind() == std::io::ErrorKind::NotFound;
    if !matches!(std::fs::symlink_metadata(dir.join("commondir")), Err(err) if missing(&err)) {
        return false;
    }
    match std::fs::symlink_metadata(dir.join("objects")) {
        Ok(meta) => meta.is_dir() && !crate::entry::is_unsupported_reparse(&meta),
        Err(err) => missing(&err),
    }
}

/// where the history of the work tree at `root` lives when its `.git` is a file, as in a linked
/// work tree or a submodule: the directory its `gitdir:` names, or for a linked work tree the
/// common directory named there, with every link resolved. `None` when `.git` is no regular file,
/// or the pointer is not readable or does not resolve. git is not run; only these files are read.
pub(crate) fn history_dir(root: &Path) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    if !std::fs::symlink_metadata(&dot_git).ok()?.is_file() {
        return None;
    }
    let pointer = read_pointer(&dot_git)?;
    let gitdir = root.join(pointer.strip_prefix("gitdir: ")?);
    let pointer = gitdir.join("commondir");
    let common = match std::fs::symlink_metadata(&pointer) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => gitdir,
        Ok(meta) if meta.is_file() => gitdir.join(read_pointer(&pointer)?),
        _ => return None,
    };
    std::fs::canonicalize(common).ok()
}

/// the one line of a small regular file, without its line end. a fifo or a device under that name
/// is never read: the file is opened without blocking and checked once it is open.
fn read_pointer(path: &Path) -> Option<String> {
    use std::io::Read;

    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = options.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(POINTER_LIMIT + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > POINTER_LIMIT {
        return None;
    }
    let line = text.trim_end_matches(['\n', '\r']);
    (!line.is_empty()).then(|| line.to_owned())
}

/// `args`, then `--` and `relative` when one is given.
fn with_args<'a>(
    mut command: Command,
    args: &[&str],
    relative: impl Into<Option<&'a OsStr>>,
) -> Command {
    command.args(args);
    if let Some(relative) = relative.into() {
        command.arg("--").arg(relative);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_git_file_points_at_the_history_of_a_linked_work_tree_or_a_submodule() {
        let dir = tempfile::tempdir().unwrap();
        let main = std::fs::canonicalize(dir.path()).unwrap().join("main");
        let worktrees = main.join(".git/worktrees/wt");
        let modules = main.join(".git/modules/sub");
        for sub in [&worktrees, &modules, &main.join("wt"), &main.join("sub")] {
            std::fs::create_dir_all(sub).unwrap();
        }
        std::fs::write(
            main.join("wt/.git"),
            format!("gitdir: {}\n", worktrees.display()),
        )
        .unwrap();
        std::fs::write(worktrees.join("commondir"), b"../..\n").unwrap();
        std::fs::write(main.join("sub/.git"), b"gitdir: ../.git/modules/sub\n").unwrap();

        assert_eq!(history_dir(&main.join("wt")), Some(main.join(".git")));
        assert_eq!(history_dir(&main.join("sub")), Some(modules));
        // a `.git` directory is the history itself, and a broken pointer resolves to nothing.
        assert_eq!(history_dir(&main), None);
        std::fs::write(main.join("sub/.git"), b"gitdir: ../missing\n").unwrap();
        assert_eq!(history_dir(&main.join("sub")), None);
        std::fs::write(main.join("sub/.git"), b"not a pointer\n").unwrap();
        assert_eq!(history_dir(&main.join("sub")), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_pointer_keeps_spaces_that_distinguish_two_git_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let work = root.join("work");
        let common = root.join("main/.git ");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(root.join("main/.git")).unwrap();
        std::fs::create_dir_all(&common).unwrap();
        std::fs::write(work.join(".git"), b"gitdir: ../main/.git \n").unwrap();
        assert_eq!(history_dir(&work), Some(common));
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_under_a_pointer_name_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let gitdir = std::fs::canonicalize(dir.path()).unwrap().join("gitdir");
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        nix::unistd::mkfifo(&gitdir.join("commondir"), nix::sys::stat::Mode::S_IRWXU).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();

        assert_eq!(history_dir(&wt), None);
    }
}
