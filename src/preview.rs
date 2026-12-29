//! what an erase would touch, counted before anything is changed.

use std::collections::{HashMap, HashSet};
use std::fs;
#[cfg(unix)]
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use crate::assessment::Assessment;
use crate::erase::{self, MountTable};

mod summary;

pub use summary::{EntryAssessment, NestedRepository, Summary, total};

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
    /// the current path is on a filesystem whose shared blocks are read (`storage::shared`).
    shared: bool,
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
    summarize_paths(paths, recursive, excludes, allow_protected, assess, false)
}

/// counts each path the way `check` looks at it: always recursive, with no hard-link refusal, and
/// a target that is a mount point is walked too, since nothing is erased.
pub fn summarize_for_check(paths: &[PathBuf], excludes: &[String]) -> Vec<Summary> {
    summarize_paths(paths, true, excludes, true, false, true)
}

fn summarize_paths(
    paths: &[PathBuf],
    recursive: bool,
    excludes: &[String],
    allow_protected: bool,
    assess: bool,
    walk_mount_points: bool,
) -> Vec<Summary> {
    let mut walk = Walk {
        recursive,
        refuse_hard_links: erase::running_as_root() && !allow_protected,
        assess,
        excludes,
        seen: HashSet::new(),
        names: HashMap::new(),
        mounts: MountTable::read(),
        shared: false,
    };
    paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            if index > 0 {
                walk.mounts = MountTable::read();
            }
            // the walk never leaves the target's filesystem, so one look decides for all of it.
            #[cfg(target_os = "linux")]
            {
                walk.shared = crate::storage::shared::checked_at(path);
            }
            let mut summary = Summary {
                shared_checked: walk.shared,
                ..Summary::default()
            };
            match is_target_boundary_in(path, &walk.mounts) {
                Ok(true) if !walk_mount_points => summary.refused += 1,
                Ok(_) => {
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

/// the erase checks a target against its parent before touching anything inside it, so the
/// same check is made here. the parent is followed like the erase follows it.
#[cfg(unix)]
pub(crate) fn is_target_boundary(path: &Path) -> io::Result<bool> {
    is_target_boundary_in(path, &MountTable::read())
}

/// `is_target_boundary` with a mount table already read for this target.
#[cfg(unix)]
fn is_target_boundary_in(path: &Path, mounts: &MountTable) -> io::Result<bool> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let parent_dev = erase::device(&File::open(parent)?.metadata()?);
    erase::is_mount_boundary_in(path, parent_dev, mounts)
}

#[cfg(not(unix))]
fn is_target_boundary_in(path: &Path, _mounts: &MountTable) -> io::Result<bool> {
    is_target_boundary(path)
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
        // windows shows this process a cloud placeholder as the reparse point it is: the erase
        // refuses it, and its flags still make it a cloud copy.
        if !crate::storage::placeholder_of(&meta).is_empty() {
            summary.refused_placeholders += 1;
        }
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
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_ENCRYPTED;

            if meta.file_attributes() & FILE_ATTRIBUTE_ENCRYPTED != 0 {
                summary.efs += 1;
            }
        }
        let links = erase::link_count(path, &meta);
        if links > 1 {
            summary.hard_linked += 1;
            let id = data_id(path, &meta);
            if walk.count_link(summary, id, links, meta.len()) {
                add_shared(walk, summary, path, &meta);
            }
        } else {
            summary.bytes += meta.len();
            add_shared(walk, summary, path, &meta);
        }
        return Some(meta.len());
    } else {
        summary.other += 1;
    }
    None
}

impl Walk<'_> {
    /// bytes count once per run, but every target needs its own shared-block answer. without
    /// an identity, count the name without assuming we saw every other link.
    fn count_link(
        &mut self,
        summary: &mut Summary,
        id: Option<DataId>,
        links: u64,
        len: u64,
    ) -> bool {
        if id.is_none_or(|id| self.seen.insert(id)) {
            summary.bytes += len;
        }
        id.is_none_or(|id| {
            let (_, met) = self.names.entry(id).or_insert((links, 0));
            *met += 1;
            *met == 1
        })
    }
}

/// counts a regular file that shares blocks with another file, once per file.
#[cfg(target_os = "linux")]
fn add_shared(walk: &Walk<'_>, summary: &mut Summary, path: &Path, meta: &fs::Metadata) {
    if !walk.shared {
        return;
    }
    match crate::storage::shared::shares_blocks(path, meta) {
        Some(true) => summary.shared += 1,
        Some(false) => {}
        None => summary.shared_unknown += 1,
    }
}

#[cfg(not(target_os = "linux"))]
fn add_shared(_walk: &Walk<'_>, _summary: &mut Summary, _path: &Path, _meta: &fs::Metadata) {}

/// the metadata the entry is counted by, and its assessment when `assess` is set. unix counts by
/// `symlink_metadata` either way. windows counts by the metadata of the handle that its facts
/// come from, also when it reads no facts.
fn inspect(path: &Path, assess: bool) -> io::Result<(fs::Metadata, Option<Assessment>)> {
    if !assess {
        return Ok((crate::entry::counted_metadata(path)?, None));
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
    // resolved once for the whole directory: each entry that is no link resolves under it.
    let real_dir = if cfg!(windows) {
        None
    } else {
        fs::canonicalize(dir).ok()
    };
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
            && match erase::is_mount_boundary_under(
                &child,
                parent_dev,
                real_dir.as_deref(),
                &walk.mounts,
            ) {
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
