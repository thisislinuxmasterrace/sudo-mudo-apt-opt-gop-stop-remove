//! the name the bar shows: the entry being written, relative to its command-line target, and the
//! file an interrupt left partly overwritten.

use std::path::Path;

use super::{Activity, Job, Live};

impl Live {
    fn job(&mut self) -> Option<&mut Job> {
        match &mut self.activity {
            Activity::Working(job) => Some(job),
            _ => None,
        }
    }

    pub(super) fn target(&mut self, path: &Path) {
        if let Some(job) = self.job() {
            job.target = path.to_path_buf();
            job.name = None;
        }
    }

    pub(super) fn file(&mut self, path: &Path) {
        if let Some(job) = self.job() {
            job.name = Some(relative(path, &job.target));
        }
    }

    /// an entry is done, whatever its result: the bar stops naming it, so a later interrupt does
    /// not name a file that was already erased, kept or failed. an entry stopped by a signal never
    /// comes here, so its name stays for the `interrupted:` line.
    pub(super) fn entry_done(&mut self) {
        if let Some(job) = self.job() {
            job.name = None;
        }
    }

    pub(super) fn current_file(&self) -> Option<String> {
        match &self.activity {
            Activity::Working(job) => job.name.clone(),
            _ => None,
        }
    }
}

fn relative(path: &Path, target: &Path) -> String {
    let inside = path
        .strip_prefix(target)
        .ok()
        .filter(|rest| !rest.as_os_str().is_empty());
    let name = inside
        .or_else(|| path.file_name().map(Path::new))
        .unwrap_or(path);
    crate::ui::shown(name)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use super::super::screen::{Pace, Screen, Steps};
    use super::super::{Show, Work};
    use super::*;

    #[test]
    fn names_are_shown_relative_to_their_target() {
        let target = Path::new("/home/ann/backups/2023");
        assert_eq!(
            relative(Path::new("/home/ann/backups/2023/blobs/7f3a.pack"), target),
            "blobs/7f3a.pack"
        );
        assert_eq!(
            relative(Path::new("old/taxes.pdf"), Path::new("old/taxes.pdf")),
            "taxes.pdf"
        );
        assert_eq!(relative(Path::new("/elsewhere/a\nb"), target), "a\\nb");
    }

    #[test]
    fn a_finished_entry_is_no_longer_the_current_file() {
        let started = Instant::now();
        // a local copy of the live state: the global one is shared with every erase test.
        let mut live = Live {
            screen: Screen::new(),
            activity: Activity::Working(Box::new(Job {
                work: Work::Erase,
                total: Some(1),
                started,
                show: Show::Nothing,
                pace: Pace::new(started),
                steps: Steps::new(),
                target: PathBuf::new(),
                name: None,
            })),
            stopped: false,
            told: false,
            paused: false,
            verbose: false,
        };
        live.target(Path::new("/t"));
        live.file(Path::new("/t/a/denied.bin"));
        assert_eq!(live.current_file().as_deref(), Some("a/denied.bin"));
        // a failed, refused or kept entry forgets the name as an erased one does.
        live.entry_done();
        assert_eq!(live.current_file(), None);
        live.file(Path::new("/t/b.bin"));
        live.target(Path::new("/u"));
        assert_eq!(live.current_file(), None);
    }
}
