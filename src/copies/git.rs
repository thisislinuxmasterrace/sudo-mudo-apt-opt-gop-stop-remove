//! read-only git queries: the repository engine of the copies pass (`Repository`), and the older
//! detail for explicitly requested explanations, once per command-line target (`inspect`).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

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
    let common = match read_pointer(&gitdir.join("commondir")) {
        Some(common) => gitdir.join(common),
        None => gitdir,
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
    file.take(POINTER_LIMIT).read_to_string(&mut text).ok()?;
    let line = text.lines().next()?.trim_end();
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

fn query(root: &Path, relative: &Path, args: &[&str]) -> Option<(ExitStatus, Vec<u8>)> {
    let mut command = with_args(command(root)?, args, relative.as_os_str());
    crate::advisory::output(&mut command)
}

/// what git says about one command-line target.
pub(crate) struct Detail {
    /// the work tree root, absolute.
    pub root: PathBuf,
    /// whether the index tracks the path; `None` when git could not tell.
    pub tracked: Option<bool>,
    /// whether reachable history contains the path; `None` when git could not tell. directories
    /// include their descendants. renames, reflogs and unreachable objects are not looked at.
    pub in_history: Option<bool>,
}

pub(crate) fn inspect(path: &Path) -> Option<Detail> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() && !meta.is_dir() {
        return None;
    }
    let absolute = std::path::absolute(path).ok()?;
    let dir = if meta.is_dir() {
        absolute.as_path()
    } else {
        absolute.parent()?
    };
    let root = super::scan(dir).git?;
    let relative = absolute.strip_prefix(&root).ok()?;
    let relative = if relative.as_os_str().is_empty() {
        Path::new(".")
    } else {
        relative
    };
    let tracked = parse_tracked(query(
        &root,
        relative,
        &["ls-files", "--cached", "--error-unmatch", "-z"],
    ));
    let in_history = parse_history(query(
        &root,
        relative,
        &[
            "log",
            "--all",
            "--full-history",
            "--format=%H",
            "-1",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
        ],
    ));
    Some(Detail {
        root,
        tracked,
        in_history,
    })
}

fn parse_tracked(output: Option<(ExitStatus, Vec<u8>)>) -> Option<bool> {
    match output {
        Some((status, _)) if status.success() => Some(true),
        Some((status, _)) if status.code() == Some(1) => Some(false),
        _ => None,
    }
}

fn parse_history(output: Option<(ExitStatus, Vec<u8>)>) -> Option<bool> {
    match output {
        Some((status, bytes))
            if status.success() && bytes.iter().any(|b| !b.is_ascii_whitespace()) =>
        {
            Some(true)
        }
        Some((status, _)) if status.success() => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn exit_status(code: u8) -> ExitStatus {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            ExitStatus::from_raw(i32::from(code) << 8)
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::ExitStatusExt;
            ExitStatus::from_raw(u32::from(code))
        }
    }

    proptest! {
        #[test]
        fn tracked_uses_only_the_exit_status(
            code in proptest::option::of(prop_oneof![Just(0u8), Just(1u8), 2u8..=255]),
            bytes in proptest::collection::vec(any::<u8>(), 0..256),
        ) {
            let expected = match code {
                Some(0) => Some(true),
                Some(1) => Some(false),
                _ => None,
            };
            prop_assert_eq!(parse_tracked(code.map(|code| (exit_status(code), bytes))), expected);
        }

        #[test]
        fn successful_history_output_reports_whether_it_has_content(
            bytes in prop_oneof![
                proptest::collection::vec(any::<u8>(), 0..256),
                proptest::collection::vec(prop::sample::select(&b" \t\x0c\r\n"[..]), 0..256),
                "[a-f0-9]{40}\\n|[a-f0-9]{64}\\n".prop_map(String::into_bytes),
            ],
            code in proptest::option::of(1u8..=255),
        ) {
            let has_content = bytes.iter().any(|byte| !b" \t\x0c\r\n".contains(byte));
            prop_assert_eq!(parse_history(Some((exit_status(0), bytes.clone()))), Some(has_content));
            prop_assert_eq!(parse_history(code.map(|code| (exit_status(code), bytes))), None);
        }
    }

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
    fn a_fifo_under_a_pointer_name_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let gitdir = std::fs::canonicalize(dir.path()).unwrap().join("gitdir");
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        nix::unistd::mkfifo(&gitdir.join("commondir"), nix::sys::stat::Mode::S_IRWXU).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();

        assert_eq!(history_dir(&wt), Some(gitdir));
    }

    #[test]
    fn missing_or_invalid_git_metadata_stays_unknown() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, b"data").unwrap();
        let detail = inspect(&path).unwrap();
        assert_eq!(detail.tracked, None);
        assert_eq!(detail.in_history, None);
    }
}
