//! build suggestions from paths, before any escaping for display.

use std::path::{Component, Path};

use super::{Action, GitCopy, Target, known_copies};
use crate::cli::NAME;
use crate::explain::shell_word;

/// a partial command would silently leave out some of the files it claims to erase.
pub(super) fn backups(lead: &str, paths: &[impl AsRef<Path>]) -> Action {
    let mut command = format!("{NAME} --");
    for path in paths {
        let Some(word) = shell_word(path.as_ref()) else {
            return Action::text("a path cannot be shown safely in a command");
        };
        command.push(' ');
        command.push_str(&word);
    }
    Action::below(lead, command)
}

/// the same literal path in each command about one repository.
pub(super) struct GitPath {
    root: String,
    file: String,
    separator: &'static str,
}

impl GitPath {
    pub(super) fn of(target: &Target<'_>, git: &GitCopy) -> Option<Self> {
        if target.copies.ambiguous_git_path {
            return None;
        }
        let root = shell_word(&git.root)?;
        let real = known_copies::real_path(target.path, target.kind());
        let base = &git.root;
        // real_path adds a drive to a rooted windows path. compare like spellings.
        #[cfg(windows)]
        let base = std::path::absolute(base).ok()?;
        // a whole repository has no relative path to filter. never guess a basename
        // if the target is no longer under the same root.
        let path = real.strip_prefix(base).ok()?;
        if path == Path::new(".git")
            || !path
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return None;
        }
        // git uses forward slashes even on windows. a backslash is data on unix.
        #[cfg(windows)]
        let path = &std::path::PathBuf::from(path.to_str()?.replace('\\', "/"));
        let file = shell_word(path)?;
        // --path takes an option value. bind a leading dash to the option itself.
        let separator = if path.as_os_str().as_encoded_bytes().starts_with(b"-") {
            "="
        } else {
            " "
        };
        Some(Self {
            root,
            file,
            separator,
        })
    }

    pub(super) fn unstage(&self) -> String {
        format!(
            "git -C {} --literal-pathspecs rm --cached -- {}",
            self.root, self.file
        )
    }

    pub(super) fn latest_change(&self) -> String {
        format!(
            "git -C {} --literal-pathspecs log --remotes --oneline -1 -- {}",
            self.root, self.file
        )
    }

    pub(super) fn filter_repo(&self) -> String {
        format!(
            "git filter-repo --path{}{} --invert-paths",
            self.separator, self.file
        )
    }
}
