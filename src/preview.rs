//! what an erase would touch, counted before anything is changed.

use std::collections::{HashMap, HashSet};
use std::fs;
#[cfg(unix)]
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use crate::assessment::Assessment;
use crate::erase::{self, MountTable};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryAssessment {
    pub path: PathBuf,
    pub assessment: Assessment,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// each visited entry has its own facts; a directory never supplies facts for its children.
    /// empty when `summarize` was not asked for them.
    pub assessments: Vec<EntryAssessment>,
    /// the root hard-link rule can refuse files otherwise counted by the preview.
    pub coverage_limited: bool,
    pub depth_limited: bool,
    pub files: u64,
    pub dirs: u64,
    pub links: u64,
    pub bytes: u64,
    /// files that also have hard links; the other names lose their content too.
    pub hard_linked: u64,
    /// the part of `hard_linked` whose every name this walk met: their other names are erased
    /// with the tree. per target; `total` leaves it out.
    pub hard_linked_inside: u64,
    /// mount points and other filesystems inside a tree, skipped by the erase.
    pub skipped: u64,
    /// entries matched by `--exclude`. they are not walked, so their contents are not counted.
    pub excluded: u64,
    /// directories that stay because an entry inside them (at any depth) is excluded.
    pub kept_dirs: u64,
    /// targets that are mount points or on another filesystem; the erase refuses them outright.
    pub refused: u64,
    /// entries that could not be inspected; the erase may fail on them as well.
    pub unreadable: u64,
    /// fifos, sockets and device nodes: the erase refuses them and keeps their directory.
    pub other: u64,
    /// regular files that report a cloud or offline placeholder flag, for the warning and the
    /// json `cloud` copy.
    pub placeholders: u64,
    /// regular files with no local data (macos dataless), for the verdict.
    pub dataless: u64,
    /// regular files whose metadata marks them compressed (the ntfs attribute, macos
    /// `UF_COMPRESSED`), for the verdict.
    pub compressed: u64,
    /// the work tree roots inside the tree, its own root included: directories that hold a
    /// `.git`, for the copies pass. per target; `total` leaves them out.
    pub repositories: Vec<NestedRepository>,
    /// directories inside the tree that hold a syncthing `.stfolder` marker. per target.
    pub sync_markers: Vec<PathBuf>,
    /// editor backups inside the tree, found from the directory listings the walk read: only
    /// `check` reports them, since an erase of the tree takes them along. per target.
    pub backups: Vec<PathBuf>,
}

/// a `.git` the walk met inside a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NestedRepository {
    /// the directory that holds the `.git`.
    pub root: PathBuf,
    /// the `.git` is a directory that the erase walks and removes: the repository goes with the
    /// tree. a `.git` file (a linked work tree or a submodule) keeps its history elsewhere, and an
    /// excluded or skipped `.git` stays.
    pub history_erased: bool,
}

#[cfg(unix)]
type DataId = (u64, u64);
#[cfg(windows)]
type DataId = crate::platform::windows::FileId;

/// state shared by the walks of one `summarize` call.
struct Walk<'a> {
    recursive: bool,
    refuse_hard_links: bool,
    /// whether each entry is assessed. only the advice shows the assessments, and they cost dozens
    /// of sysfs lookups per entry.
    assess: bool,
    excludes: &'a [String],
    /// data already counted, so hard links add their size once, also across paths.
    seen: HashSet<DataId>,
    /// per path: the link count of each hard-linked file and how many of its names the walk met.
    names: HashMap<DataId, (u64, u64)>,
    /// read again for each path, as the erase does.
    mounts: MountTable,
}

/// counts each path the way the erase walks it, one summary per path in the same order. symlinks are
/// counted as links and never followed, mount points inside a tree are skipped, entries matching
/// `excludes` are not walked, and a target that is a mount point is refused. `assess` fills
/// `assessments`; the counts are the same without it.
/// the paths must be normalized and validated by the caller (`main::normalize`, `safety::validate_target`).
pub fn summarize(
    paths: &[PathBuf],
    recursive: bool,
    excludes: &[String],
    allow_protected: bool,
    assess: bool,
) -> Vec<Summary> {
    let mut walk = Walk {
        recursive,
        refuse_hard_links: erase::running_as_root() && !allow_protected,
        assess,
        excludes,
        seen: HashSet::new(),
        names: HashMap::new(),
        mounts: MountTable::read(),
    };
    paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            if index > 0 {
                walk.mounts = MountTable::read();
            }
            let mut summary = Summary::default();
            match is_target_boundary(path) {
                Ok(true) => summary.refused += 1,
                Ok(false) => {
                    add(&mut walk, &mut summary, path, Path::new(""));
                }
                Err(_) => summary.unreadable += 1,
            }
            summary.hard_linked_inside = walk
                .names
                .drain()
                .filter(|(_, (links, met))| met >= links)
                .map(|(_, (_, met))| met)
                .sum();
            summary
        })
        .collect()
}

/// adds up the summaries of several paths.
pub fn total(parts: &[Summary]) -> Summary {
    let mut total = Summary::default();
    for part in parts {
        total.coverage_limited |= part.coverage_limited;
        total.depth_limited |= part.depth_limited;
        total.assessments.extend(part.assessments.iter().cloned());
        total.files += part.files;
        total.dirs += part.dirs;
        total.links += part.links;
        total.bytes += part.bytes;
        total.hard_linked += part.hard_linked;
        total.skipped += part.skipped;
        total.excluded += part.excluded;
        total.kept_dirs += part.kept_dirs;
        total.refused += part.refused;
        total.unreadable += part.unreadable;
        total.other += part.other;
        total.placeholders += part.placeholders;
        total.dataless += part.dataless;
        total.compressed += part.compressed;
    }
    total
}

/// the erase checks a target against its parent before touching anything inside it, so the
/// same check is made here. the parent is followed like the erase follows it.
#[cfg(unix)]
pub(crate) fn is_target_boundary(path: &Path) -> io::Result<bool> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let parent_dev = erase::device(&File::open(parent)?.metadata()?);
    erase::is_mount_boundary_in(path, parent_dev, &MountTable::read())
}

/// windows cannot open a directory as a file, and its erase never refuses a target as a mount
/// point, so there is nothing to check here.
#[cfg(not(unix))]
pub(crate) fn is_target_boundary(_path: &Path) -> io::Result<bool> {
    Ok(false)
}

/// `rel` is the path of `path` from its command-line argument, empty for the argument itself.
/// the size of a regular file, for the editor backups of its directory listing.
fn add(walk: &mut Walk<'_>, summary: &mut Summary, path: &Path, rel: &Path) -> Option<u64> {
    if erase::check_depth(rel).is_err() {
        summary.depth_limited = true;
        summary.unreadable += 1;
        return None;
    }
    let (meta, mut assessment) = match inspect(path, walk.assess) {
        Ok(result) => result,
        Err(_) => {
            summary.unreadable += 1;
            return None;
        }
    };
    // the spinner's count grows only here, so a check that hangs shows a count that stays.
    crate::progress::counted();

    // refuse_hard_links is unix-only (root): on windows the link count is not read for it.
    if walk.refuse_hard_links && meta.is_file() && erase::link_count(path, &meta) > 1 {
        summary.coverage_limited = true;
        assessment = assessment.map(|assessment| assessment.unattempted());
    }
    if let Some(assessment) = assessment {
        summary.assessments.push(EntryAssessment {
            path: path.to_path_buf(),
            assessment,
        });
    }
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        summary.links += 1;
    } else if crate::entry::is_unsupported_reparse(&meta) {
        summary.other += 1;
    } else if file_type.is_dir() {
        summary.dirs += 1;
        if walk.recursive && add_children(walk, summary, path, &meta, rel) {
            summary.kept_dirs += 1;
        }
    } else if file_type.is_file() {
        summary.files += 1;
        let flags = crate::storage::placeholder_of(&meta);
        if !flags.is_empty() {
            summary.placeholders += 1;
        }
        if flags.dataless {
            summary.dataless += 1;
        }
        if crate::storage::compressed_in(&meta) {
            summary.compressed += 1;
        }
        let links = erase::link_count(path, &meta);
        if links > 1 {
            summary.hard_linked += 1;
            let id = data_id(path, &meta);
            // a file whose identity cannot be read never counts as having every name inside.
            if let Some(id) = id {
                walk.names.entry(id).or_insert((links, 0)).1 += 1;
            }
            // a file whose identity cannot be read is counted: more than once is safer than never.
            if id.is_none_or(|id| walk.seen.insert(id)) {
                summary.bytes += meta.len();
            }
        } else {
            summary.bytes += meta.len();
        }
        return Some(meta.len());
    } else {
        summary.other += 1;
    }
    None
}

/// the metadata the entry is counted by, and its assessment when `assess` is set. unix counts by
/// `symlink_metadata` either way. windows counts by the metadata of the handle that its facts
/// come from, also when it reads no facts.
fn inspect(path: &Path, assess: bool) -> io::Result<(fs::Metadata, Option<Assessment>)> {
    if !assess {
        return Ok((Assessment::counted_metadata(path)?, None));
    }
    let (meta, assessment) = Assessment::capture(path)?;
    Ok((meta, assess.then_some(assessment)))
}

/// identity of the data behind a file.
#[cfg(unix)]
fn data_id(_path: &Path, meta: &fs::Metadata) -> Option<DataId> {
    use std::os::unix::fs::MetadataExt;

    Some((meta.dev(), meta.ino()))
}

/// volume and file index, read from the entry without following links.
#[cfg(not(unix))]
fn data_id(path: &Path, _meta: &fs::Metadata) -> Option<DataId> {
    crate::platform::windows::file_id(path, false).ok()
}

/// counts the entries of `dir`. returns true when something inside was excluded, at any depth, which
/// means the erase keeps `dir`.
fn add_children(
    walk: &mut Walk<'_>,
    summary: &mut Summary,
    dir: &Path,
    dir_meta: &fs::Metadata,
    rel: &Path,
) -> bool {
    let excluded_before = summary.excluded;
    let parent_dev = erase::device(dir_meta);
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => {
            summary.unreadable += 1;
            return false;
        }
    };

    // the regular files walked here and their sizes, for the editor backups among them.
    let mut files: HashMap<std::ffi::OsString, u64> = HashMap::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                summary.unreadable += 1;
                continue;
            }
        };
        let child = entry.path();
        let name = entry.file_name();
        let child_rel = rel.join(&name);
        let excluded = erase::is_excluded(walk.excludes, &child_rel);
        let walked = !excluded
            && match erase::is_mount_boundary_in(&child, parent_dev, &walk.mounts) {
                Ok(true) => {
                    summary.skipped += 1;
                    false
                }
                Ok(false) => {
                    if let Some(len) = add(walk, summary, &child, &child_rel) {
                        files.insert(name.clone(), len);
                    }
                    true
                }
                Err(_) => {
                    summary.unreadable += 1;
                    false
                }
            };
        if excluded {
            summary.excluded += 1;
        }
        note_marker(summary, dir, &name, entry.file_type().ok(), walked);
    }
    summary.backups.extend(
        crate::copies::backups_in_listing(&files)
            .into_iter()
            .map(|backup| dir.join(backup)),
    );
    summary.excluded > excluded_before
}

/// remembers a `.git` or a syncthing marker among the entries of `dir`, from the type the
/// directory listing gave, so the copies pass needs no walk of its own. links are not followed.
fn note_marker(
    summary: &mut Summary,
    dir: &Path,
    name: &std::ffi::OsStr,
    file_type: Option<fs::FileType>,
    walked: bool,
) {
    if name == ".git" {
        summary.repositories.push(NestedRepository {
            root: dir.to_path_buf(),
            history_erased: walked && file_type.is_some_and(|kind| kind.is_dir()),
        });
    } else if name == crate::copies::STFOLDER && file_type.is_some_and(|kind| kind.is_dir()) {
        summary.sync_markers.push(dir.to_path_buf());
    }
}

impl Summary {
    pub fn incomplete(&self) -> bool {
        self.coverage_limited
            || self.skipped + self.excluded + self.refused + self.unreadable + self.other > 0
    }

    /// entries the erase would remove: files, directories and links. an upper estimate for the strict
    /// confirmation: directories kept because of `--exclude` are counted too.
    pub fn objects(&self) -> u64 {
        self.files + self.dirs + self.links
    }

    /// one line per kind of thing the walk counted, in the 0.3 summary form. the card has its own
    /// lines now; the tests read these to check what the walk counted.
    #[cfg(test)]
    pub fn lines(&self, passes: u32) -> Vec<String> {
        use crate::ui::count;

        let mut first: Vec<String> = [
            (self.files, "file", "files"),
            (self.dirs, "directory", "directories"),
            (self.links, "link", "links"),
        ]
        .into_iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| count(n, one, many))
        .collect();
        if first.is_empty() {
            first.push("nothing to erase".to_owned());
        }
        if self.files > 0 {
            first.push(human_bytes(self.bytes));
        }
        first.push(count(u64::from(passes), "pass", "passes"));
        let mut lines = vec![first.join(", ")];
        if self.hard_linked > 0 {
            lines.push(format!(
                "{}: the other names lose their content too",
                count(self.hard_linked, "hard-linked file", "hard-linked files")
            ));
        }
        if self.skipped > 0 {
            lines.push(format!(
                "{} skipped",
                count(
                    self.skipped,
                    "mount point or other filesystem",
                    "mount points or other filesystems"
                )
            ));
        }
        if self.excluded > 0 {
            lines.push(format!(
                "{} excluded by --exclude",
                count(self.excluded, "entry", "entries")
            ));
        }
        if self.kept_dirs > 0 {
            lines.push(format!(
                "{} kept because of --exclude",
                count(self.kept_dirs, "directory", "directories")
            ));
        }
        if self.refused > 0 {
            lines.push(format!(
                "{} refused: a mount point or another filesystem",
                count(self.refused, "target", "targets")
            ));
        }
        if self.unreadable > 0 {
            lines.push(count(
                self.unreadable,
                "unreadable entry",
                "unreadable entries",
            ));
        }
        if self.depth_limited {
            lines.push(format!(
                "directory nesting exceeds {} levels; deeper entries are kept",
                erase::MAX_DEPTH
            ));
        }
        if self.other > 0 {
            lines.push(format!(
                "{} refused (fifos, sockets, devices, unsupported reparse points)",
                count(self.other, "special entry", "special entries")
            ));
        }
        // excluded entries are left out on purpose, so they alone do not make the human summary incomplete.
        if self.coverage_limited || self.skipped + self.refused + self.unreadable + self.other > 0 {
            lines.push("the entries above were not checked for overwrite risks".to_owned());
        }
        lines
    }
}

pub(crate) fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["b", "kib", "mib", "gib", "tib"];

    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        crate::ui::count(bytes, "byte", "bytes")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests;
