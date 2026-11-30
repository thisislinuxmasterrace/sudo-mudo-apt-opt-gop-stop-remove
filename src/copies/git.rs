//! optional git detail for explicitly requested explanations, once per command-line target.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

fn query(root: &Path, relative: &Path, args: &[&str]) -> Option<(ExitStatus, Vec<u8>)> {
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .args([
            "--no-pager",
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(["-c", "log.showSignature=false"])
        .args(args)
        .arg("--")
        .arg(relative)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    // git runs as the invoking user, which is root only when root itself invoked sudo: an untrusted
    // repository would otherwise run its configuration with root rights. as that user git applies its own ownership check (`safe.directory`), so a
    // repository owned by someone else gives no fact. without a known user there is no fact either.
    #[cfg(unix)]
    if !crate::invocation::run_as_sudo_user(&mut command) {
        return None;
    }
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
