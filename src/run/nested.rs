//! targets that another target erases anyway, such as the entries that `find dir` lists after
//! `dir`: they are left out, so the card counts their entries once and their own erase does not
//! fail on a name that the walk already removed. folding never widens what is erased: it drops only
//! a target that another target reaches.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::PathBuf;

use crate::erase::Selected;
use crate::ui::shown;

/// the targets left after folding, and what was folded into which target.
pub(super) struct Folded {
    pub(super) paths: Vec<PathBuf>,
    pub(super) selected: Vec<Selected>,
    /// keep the original descriptors live even when the parent will process the entry.
    pub(super) guards: Vec<Selected>,
    /// the same entry as an earlier target, under another spelling: (folded, kept).
    pub(super) repeats: Vec<(PathBuf, PathBuf)>,
    /// inside a directory target whose walk reaches it: (folded, kept).
    pub(super) inside: Vec<(PathBuf, PathBuf)>,
}

#[derive(Clone, Copy)]
enum Fold {
    Repeat(usize),
    Inside(usize),
}

/// folds the repeats and the entries inside directory targets. an entry inside goes to the farthest
/// directory target whose walk does not leave it out by `excludes`; with none, it stays its own
/// target, since a path named on the command line is never excluded.
pub(super) fn fold(paths: Vec<PathBuf>, selected: Vec<Selected>, excludes: &[String]) -> Folded {
    let mut into: Vec<Option<Fold>> = vec![None; paths.len()];
    // a list from `find` can hold many thousands of paths, so each lookup is a map, not a scan. an
    // entry whose key cannot be read is never folded.
    let mut first: HashMap<_, usize> = HashMap::new();
    for (index, entry) in selected.iter().enumerate() {
        if let Ok(key) = entry.entry_key() {
            match first.entry(key) {
                Entry::Occupied(earlier) => into[index] = Some(Fold::Repeat(*earlier.get())),
                Entry::Vacant(slot) => {
                    slot.insert(index);
                }
            }
        }
    }
    let mut directories: HashMap<(u64, u64), usize> = HashMap::new();
    for (index, entry) in selected.iter().enumerate() {
        if into[index].is_none()
            && let Some(identity) = entry.directory_identity()
        {
            directories.entry(identity).or_insert(index);
        }
    }
    // a folded directory no longer has a walk of its own. decide on each parent first, since
    // an exclusion relative to the retained ancestor can differ from one relative to the parent.
    let mut order: Vec<_> = (0..selected.len()).collect();
    order.sort_unstable_by_key(|&index| selected[index].real().as_os_str().len());
    // entries of one directory share the directory targets above them, farthest first.
    let mut by_parent: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for index in order {
        let entry = &selected[index];
        if into[index].is_some() || directories.is_empty() {
            continue;
        }
        let Ok(parent) = entry.parent_identity() else {
            continue;
        };
        let above = by_parent.entry(parent).or_insert_with(|| {
            entry
                .directories_above()
                .iter()
                .rev()
                .filter_map(|dir| directories.get(dir).copied())
                .collect()
        });
        into[index] = above
            .iter()
            .copied()
            .find(|&dir| into[dir].is_none() && reaches(&selected[dir], entry, excludes))
            .map(Fold::Inside);
    }
    let mut folded = Folded {
        paths: Vec::new(),
        selected: Vec::new(),
        guards: Vec::new(),
        repeats: Vec::new(),
        inside: Vec::new(),
    };
    for (index, (path, entry)) in paths.iter().zip(selected).enumerate() {
        match into[index] {
            None => {
                folded.paths.push(path.clone());
                folded.selected.push(entry);
            }
            Some(Fold::Repeat(kept)) => folded.repeats.push((path.clone(), paths[kept].clone())),
            Some(Fold::Inside(kept)) => {
                folded.inside.push((path.clone(), paths[kept].clone()));
                folded.guards.push(entry);
            }
        }
    }
    folded
}

/// whether the walk of `dir` comes down to `entry`: no step on the way, the entry included, matches
/// an `--exclude` pattern, which compares the path below the walk's argument like this. a path that
/// cannot be told apart this way is not reached.
fn reaches(dir: &Selected, entry: &Selected, excludes: &[String]) -> bool {
    let Ok(below) = entry.real().strip_prefix(dir.real()) else {
        return false;
    };
    if below.as_os_str().is_empty() {
        return false;
    }
    if excludes.is_empty() {
        return true;
    }
    !below
        .ancestors()
        .filter(|step| !step.as_os_str().is_empty())
        .any(|step| crate::erase::is_excluded(excludes, step))
}

impl Folded {
    /// one note per kind of fold, naming the first one.
    pub(super) fn print_notes(&self) {
        if let Some((path, kept)) = self.repeats.first() {
            match self.repeats.len() {
                1 => crate::ui::message!(
                    warning,
                    "note: {} names the same entry as {}, which is erased once",
                    shown(path),
                    shown(kept)
                ),
                count => crate::ui::message!(
                    warning,
                    "note: {} and {} more paths name targets given before them, which are erased once",
                    shown(path),
                    count - 1
                ),
            }
        }
        if let Some((path, kept)) = self.inside.first() {
            match self.inside.len() {
                1 => crate::ui::message!(
                    warning,
                    "note: {} is inside {} and is erased with it",
                    shown(path),
                    shown(kept)
                ),
                count => crate::ui::message!(
                    warning,
                    "note: {} and {} more paths are inside other targets and are erased with them",
                    shown(path),
                    count - 1
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn folded(paths: &[PathBuf], excludes: &[&str]) -> Folded {
        let selected = paths
            .iter()
            .map(|path| Selected::open(path).unwrap())
            .collect();
        let excludes: Vec<String> = excludes.iter().map(|&pattern| pattern.into()).collect();
        fold(paths.to_vec(), selected, &excludes)
    }

    fn tree() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("dir");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.txt"), b"a").unwrap();
        fs::write(dir.join("sub/b.txt"), b"b").unwrap();
        (root, dir)
    }

    #[test]
    fn entries_listed_after_their_directory_are_folded_into_it() {
        let (_root, dir) = tree();
        let paths = [
            dir.clone(),
            dir.join("a.txt"),
            dir.join("sub"),
            dir.join("sub/b.txt"),
        ];
        let folded = folded(&paths, &[]);
        assert_eq!(folded.paths, std::slice::from_ref(&dir));
        assert_eq!(folded.selected.len(), 1);
        assert!(folded.repeats.is_empty());
        assert_eq!(
            folded.inside,
            [
                (dir.join("a.txt"), dir.clone()),
                (dir.join("sub"), dir.clone()),
                (dir.join("sub/b.txt"), dir.clone()),
            ]
        );
    }

    #[test]
    fn the_order_does_not_matter_and_the_farthest_directory_takes_them() {
        let (_root, dir) = tree();
        let paths = [dir.join("sub/b.txt"), dir.join("sub"), dir.clone()];
        let folded = folded(&paths, &[]);
        assert_eq!(folded.paths, std::slice::from_ref(&dir));
        assert!(folded.inside.iter().all(|(_, kept)| kept == &dir));
    }

    #[test]
    fn another_spelling_of_a_target_is_folded_as_a_repeat() {
        let (_root, dir) = tree();
        let paths = [dir.join("a.txt"), dir.join("sub/../a.txt")];
        let folded = folded(&paths, &["*.txt"]);
        assert_eq!(folded.paths, [dir.join("a.txt")]);
        assert_eq!(
            folded.repeats,
            [(dir.join("sub/../a.txt"), dir.join("a.txt"))]
        );
    }

    #[test]
    fn two_names_of_one_file_stay_two_targets() {
        let (_root, dir) = tree();
        fs::hard_link(dir.join("a.txt"), dir.join("sub/other.txt")).unwrap();
        let paths = [dir.join("a.txt"), dir.join("sub/other.txt")];
        let folded = folded(&paths, &[]);
        assert_eq!(folded.paths, paths);
        assert!(folded.repeats.is_empty() && folded.inside.is_empty());
    }

    #[test]
    fn an_entry_the_walk_would_exclude_stays_its_own_target() {
        let (_root, dir) = tree();
        let paths = [dir.clone(), dir.join("a.txt"), dir.join("sub/b.txt")];
        // the name of the entry itself, and a directory on the way to it.
        assert_eq!(folded(&paths, &["a.txt", "sub"]).paths, paths);
        assert_eq!(
            folded(&paths, &["sub/*"]).paths,
            [dir.clone(), dir.join("sub/b.txt")]
        );
        // a pattern that matches nothing on the way folds them as without --exclude.
        assert_eq!(folded(&paths, &["*.log"]).paths, std::slice::from_ref(&dir));
    }

    #[test]
    fn an_excluded_directory_named_as_a_target_takes_the_entries_below_it() {
        let (_root, dir) = tree();
        let paths = [dir.clone(), dir.join("sub"), dir.join("sub/b.txt")];
        let folded = folded(&paths, &["sub"]);
        assert_eq!(folded.paths, [dir.clone(), dir.join("sub")]);
        assert_eq!(folded.inside, [(dir.join("sub/b.txt"), dir.join("sub"))]);
    }

    #[test]
    fn a_folded_directory_cannot_take_a_target_its_parent_excludes() {
        let (_root, dir) = tree();
        let file = dir.join("sub/b.txt");
        let mut paths = [dir.clone(), dir.join("sub"), file.clone()];
        for expected in [[&dir, &file], [&file, &dir]] {
            let result = folded(&paths, &["sub/b.txt"]);
            assert_eq!(result.paths, expected.map(Clone::clone));
            assert_eq!(result.inside, [(dir.join("sub"), dir.clone())]);
            paths.reverse();
        }
    }

    #[test]
    fn only_targets_within_the_retained_walk_depth_are_folded() {
        let (_root, dir) = tree();
        let mut last = dir.clone();
        for _ in 0..crate::erase::MAX_DEPTH {
            last.push("d");
        }
        fs::create_dir_all(&last).unwrap();
        let deeper = last.join("file");
        fs::write(&deeper, b"data").unwrap();
        let paths = [deeper.clone(), last.clone(), dir.clone()];
        let result = folded(&paths, &[]);
        assert_eq!(result.paths, [deeper, dir.clone()]);
        assert_eq!(result.inside, [(last, dir)]);
    }

    #[test]
    fn siblings_and_a_file_target_hold_nothing() {
        let (root, dir) = tree();
        let other = root.path().join("other");
        fs::create_dir(&other).unwrap();
        let paths = [dir.join("a.txt"), other.clone(), dir.join("sub")];
        let folded = folded(&paths, &[]);
        assert_eq!(folded.paths, paths);
    }

    #[test]
    fn a_link_in_the_parent_still_finds_the_directory() {
        let (root, dir) = tree();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let paths = [dir.clone(), link.join("a.txt")];
        let folded = folded(&paths, &[]);
        assert_eq!(folded.paths, std::slice::from_ref(&dir));
        assert_eq!(folded.inside, [(link.join("a.txt"), dir)]);
        assert!(Path::new(&link).exists());
    }
}
