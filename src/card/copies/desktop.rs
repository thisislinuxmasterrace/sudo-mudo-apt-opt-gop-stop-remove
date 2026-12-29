//! desktop records identify a path. the contents at that path may have changed.

use super::{Entry, KnownCopy, Target, count_grouped, shown, whole, words};
use std::collections::HashSet;
use std::path::Path;

/// a trash entry can itself be a directory. a partial walk might keep files
/// inside it even if the entry's own name matches no exclusion.
#[derive(Default)]
pub(in crate::card) struct Covered<'a> {
    files: HashSet<&'a Path>,
    trees: HashSet<&'a Path>,
}

impl<'a> Covered<'a> {
    pub(in crate::card) fn new(
        targets: &[Target<'_>],
        real: impl Iterator<Item = &'a Path>,
    ) -> Self {
        use crate::assessment::target::TargetKind;

        let mut covered = Self::default();
        if !has_desktop_copies(targets) {
            return covered;
        }
        for (target, path) in targets.iter().zip(real) {
            if target.summary.incomplete() || target.summary.depth_limited {
                continue;
            }
            #[cfg(target_os = "linux")]
            if target.summary.contains_protected {
                continue;
            }
            match target.kind() {
                TargetKind::File => covered.files.insert(path),
                TargetKind::Dir => covered.trees.insert(path),
                _ => continue,
            };
        }
        covered
    }

    pub(in crate::card) fn contains(&self, path: &Path) -> bool {
        self.files.contains(path)
            || (!self.trees.is_empty() && path.ancestors().any(|dir| self.trees.contains(dir)))
    }
}

fn has_desktop_copies(targets: &[Target<'_>]) -> bool {
    targets
        .iter()
        .flat_map(|target| &target.copies.copies)
        .any(|copy| {
            matches!(
                copy,
                KnownCopy::TrashEntry { .. } | KnownCopy::Thumbnail { .. }
            )
        })
}

impl super::Card<'_> {
    /// a failed restore can leave a copy under a hidden name. the error
    /// identifies it and the preview only knows its original path.
    pub(crate) fn leftovers_label(&self, failed: bool) -> &'static str {
        if failed && has_desktop_copies(&self.targets) {
            "copies to check (original paths):"
        } else {
            "still there:"
        }
    }
}

#[cfg(unix)]
impl super::Card<'_> {
    pub(crate) fn watch_copies(
        &self,
        selected: &[crate::erase::Selected],
    ) -> crate::erase::Removals {
        let mut watched = crate::erase::Removals::default();
        for (index, target) in self.targets.iter().enumerate() {
            // each editor backup is a sibling of the named file. use the
            // retained parent even if its alias is gone after confirmation.
            let mut editor_parent = None;
            for copy in &target.copies.copies {
                match copy {
                    KnownCopy::TrashEntry { parent, path, .. }
                    | KnownCopy::Thumbnail { parent, path } => watched.watch(*parent, path),
                    KnownCopy::EditorBackup { path } => {
                        let parent = editor_parent.get_or_insert_with(|| {
                            selected
                                .get(index)
                                .and_then(|entry| entry.parent_identity().ok())
                        });
                        if let Some(id) = *parent {
                            watched.watch(id, path);
                        }
                    }
                    _ => {}
                }
            }
        }
        watched
    }

    /// the preview had to be conservative for incomplete walks. the result
    /// knows which names the erase actually removed, even in a partial tree.
    pub(crate) fn after_erase(mut self, removals: &crate::erase::Removals) -> Self {
        if removals.is_empty() {
            return self;
        }
        for target in &mut self.targets {
            target.erased_here = target
                .copies
                .copies
                .iter()
                .filter_map(super::super::copy_path)
                .filter(|path| removals.removed(path) == Some(true))
                .cloned()
                .collect();
            target.erased_here.sort_unstable();
        }
        self
    }
}

fn trashed_on(date: Option<&str>) -> String {
    date.map(|date| format!(", trashed on {}", crate::ui::shown_str(date)))
        .unwrap_or_default()
}

pub(super) fn trash(path: &Path, date: Option<&str>) -> Entry {
    Entry::new(vec![
        words("trash: an entry for this path at "),
        whole(shown(path)),
        words(trashed_on(date)),
    ])
}

pub(super) fn thumbnail(path: &Path) -> Entry {
    Entry::new(vec![
        words("thumbnail: a cached preview for this path at "),
        whole(shown(path)),
    ])
}

/// a repeated target can point to the same entry more than once.
#[derive(Default)]
pub(super) struct Matches<'a> {
    trash: HashSet<&'a Path>,
    date: Option<&'a str>,
    thumbnails: HashSet<&'a Path>,
}

impl<'a> Matches<'a> {
    pub(super) fn of(targets: &'a [Target<'_>]) -> Self {
        let mut found = Self::default();
        for copy in targets.iter().flat_map(Target::shown_copies) {
            match copy {
                KnownCopy::TrashEntry { path, date, .. } => {
                    if found.trash.insert(path) {
                        found.date = date.as_deref();
                    }
                }
                KnownCopy::Thumbnail { path, .. } => {
                    found.thumbnails.insert(path);
                }
                _ => {}
            }
        }
        found
    }

    pub(super) fn card_entries(&self, several: bool) -> Vec<Entry> {
        let (one, many) = if several {
            ("one of these paths", "these paths")
        } else {
            ("this path", "this path")
        };
        let mut entries = Vec::new();
        let mut add = |line: String| entries.push(Entry::new(vec![words(line)]));
        match self.trash.len() {
            0 => {}
            1 => add(format!(
                "trash: an entry for {one}{}",
                trashed_on(self.date)
            )),
            n => add(format!(
                "trash: {} entries for {many}",
                crate::ui::grouped(n as u64)
            )),
        }
        match self.thumbnails.len() {
            0 => {}
            1 => add(format!("thumbnail: a cached preview for {one}")),
            n => add(format!(
                "thumbnails: {} cached previews for {many}",
                crate::ui::grouped(n as u64)
            )),
        }
        entries
    }

    pub(super) fn still_there(&self) -> impl Iterator<Item = String> {
        let item = |paths: &HashSet<&Path>, one: &str, many: &str| {
            let first = paths.iter().next()?;
            Some(if paths.len() == 1 {
                format!("{} ({one})", shown(first))
            } else {
                count_grouped(paths.len() as u64, one, many)
            })
        };
        [
            item(&self.trash, "trash entry", "trash entries"),
            item(&self.thumbnails, "thumbnail", "thumbnails"),
        ]
        .into_iter()
        .flatten()
    }
}
