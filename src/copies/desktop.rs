//! bounded lookups for the exact path named on the command line. never search
//! the contents of the trash, enumerate thumbnails or open the original file.

mod access;
mod locations;
mod names;
mod thumbnail;
mod trash;
mod trashinfo;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::TrashUsage as Usage;
use access::Directory;
use locations::Locations;

const MAX_VOLUMES: usize = 64;
const MAX_MATCHES: usize = 4096;
const MAX_PNG_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug)]
struct User {
    uid: u32,
    home: PathBuf,
}

impl User {
    fn invoking() -> Option<Self> {
        Some(Self {
            uid: crate::invocation::sudo_uid()?.as_raw(),
            home: crate::invocation::sudo_home()?,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) root: PathBuf,
    pub(crate) parent: (u64, u64),
    pub(crate) path: PathBuf,
    pub(crate) date: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Matches {
    pub(crate) trash: Vec<Entry>,
    pub(crate) thumbnails: Vec<(PathBuf, (u64, u64))>,
    pub(crate) trash_incomplete: bool,
    pub(crate) thumbnail_incomplete: bool,
}

impl Matches {
    pub(crate) fn unknown() -> Self {
        Self {
            trash_incomplete: true,
            thumbnail_incomplete: true,
            ..Self::default()
        }
    }
}

#[derive(Debug, Default)]
struct Catalog {
    roots: Vec<(PathBuf, trash::Index)>,
    incomplete: bool,
}

impl Catalog {
    fn read(locations: Locations, uid: u32, budget: &mut trash::Budget) -> Self {
        let mut catalog = Self {
            incomplete: locations.incomplete,
            ..Self::default()
        };
        for root in locations.roots {
            if budget.expired() {
                catalog.incomplete = true;
                break;
            }
            let index = trash::index(
                &root.dir,
                &root.location,
                &root.base,
                root.topdir,
                uid,
                budget,
            );
            catalog.roots.push((root.location, index));
        }
        catalog
    }

    fn contains(&self, path: &Path) -> bool {
        self.roots
            .iter()
            .any(|(_, index)| index.entries.contains_key(path))
    }

    fn collect(&self, path: &Path, result: &mut Matches, remaining: &mut usize) {
        result.trash_incomplete |= self.incomplete;
        for (root, index) in &self.roots {
            result.trash_incomplete |= index.incomplete || index.unverified.contains(path);
            if let Some(items) = index.entries.get(path) {
                for item in items {
                    if *remaining == 0 {
                        result.trash_incomplete = true;
                        return;
                    }
                    *remaining -= 1;
                    result.trash.push(Entry {
                        root: root.clone(),
                        parent: index.files,
                        path: item.path.clone(),
                        date: item.date.clone(),
                    });
                }
            }
        }
    }
}

#[derive(Debug)]
struct Thumbnails {
    dirs: Vec<(PathBuf, Directory)>,
    incomplete: bool,
    lookups: usize,
    bytes: usize,
}

impl Thumbnails {
    fn open(user: &User, budget: &trash::Budget) -> Self {
        let mut cache = Self {
            dirs: Vec::new(),
            incomplete: false,
            lookups: 16_384,
            bytes: 32 * 1024 * 1024,
        };
        if budget.expired() {
            cache.incomplete = true;
            return cache;
        }
        let dir = Directory::open(&user.home, user.uid)
            .and_then(|home| home.private_tree(&[".cache", "thumbnails"]));
        let root = match dir {
            Ok(dir) => dir,
            Err(error) => {
                cache.incomplete = error.kind() != io::ErrorKind::NotFound;
                return cache;
            }
        };
        let base = user.home.join(".cache/thumbnails");
        for size in ["normal", "large", "x-large", "xx-large"] {
            match root.child(OsStr::new(size)) {
                Ok(dir) => cache.dirs.push((base.join(size), dir)),
                Err(error) => cache.incomplete |= error.kind() != io::ErrorKind::NotFound,
            }
        }
        cache
    }

    fn collect(&mut self, path: &Path, result: &mut Matches, budget: &trash::Budget) {
        result.thumbnail_incomplete |= self.incomplete;
        if self.dirs.is_empty() {
            return;
        }
        let uri = thumbnail::uri(path);
        let name = thumbnail::filename(&uri);
        for (dir, root) in &self.dirs {
            if self.lookups == 0 || budget.expired() {
                result.thumbnail_incomplete = true;
                return;
            }
            self.lookups -= 1;
            let name = OsStr::new(&name);
            let meta = match root.metadata(name) {
                Ok(meta) => meta,
                Err(error) => {
                    result.thumbnail_incomplete |= error.kind() != io::ErrorKind::NotFound;
                    continue;
                }
            };
            if !meta.is_file() || meta.len() > self.bytes.min(MAX_PNG_BYTES) as u64 {
                result.thumbnail_incomplete = true;
                continue;
            }
            let size = meta.len() as usize;
            self.bytes -= size;
            match root
                .read(name, size)
                .map_err(|_| ())
                .and_then(|png| thumbnail::confirms(&png, &uri))
            {
                Ok(true) => match root.identity() {
                    Ok(parent) => result.thumbnails.push((dir.join(name), parent)),
                    Err(_) => result.thumbnail_incomplete = true,
                },
                Ok(false) => {}
                Err(()) => result.thumbnail_incomplete = true,
            }
        }
    }
}

/// one index per trash location for the whole run, with shared limits.
#[derive(Debug)]
pub(crate) struct Search {
    user: User,
    home: Catalog,
    volumes: HashMap<PathBuf, (u64, Catalog)>,
    records: trash::Budget,
    time_left: Duration,
    remaining: usize,
    thumbnails: Thumbnails,
}

impl Search {
    pub(crate) fn for_user() -> Option<Self> {
        User::invoking().map(Self::new)
    }

    fn new(user: User) -> Self {
        let mut records = trash::Budget::default();
        let home = Catalog::read(Locations::home(&user), user.uid, &mut records);
        let thumbnails = Thumbnails::open(&user, &records);
        Self {
            home,
            volumes: HashMap::new(),
            time_left: records.deadline.saturating_duration_since(Instant::now()),
            records,
            remaining: MAX_MATCHES,
            thumbnails,
            user,
        }
    }

    #[cfg(test)]
    fn find(&mut self, path: &Path, mount: Option<&Path>, directory: bool) -> Matches {
        self.find_named(path, path, &[], mount, directory)
    }

    pub(crate) fn find_named(
        &mut self,
        path: &Path,
        given: &Path,
        repeats: &[PathBuf],
        mount: Option<&Path>,
        directory: bool,
    ) -> Matches {
        // other probes, including a slow git query, do not spend this budget.
        self.records.deadline = Instant::now() + self.time_left;
        let found = self.lookup(path, given, repeats, mount, directory);
        self.time_left = self
            .records
            .deadline
            .saturating_duration_since(Instant::now());
        found
    }

    fn lookup(
        &mut self,
        path: &Path,
        given: &Path,
        repeats: &[PathBuf],
        mount: Option<&Path>,
        directory: bool,
    ) -> Matches {
        let mut names = vec![path];
        let mut second_uris = Vec::new();
        names::add_name(path, given, &mut names, &mut second_uris);
        // after a timeout, only recheck the target's identity for a cached match.
        // no new trash locations, repeat names or thumbnail files are opened.
        if self.records.expired() {
            let volume = mount.and_then(|point| self.volumes.get(point));
            if self.remaining == 0
                || !names.iter().any(|name| {
                    self.home.contains(name)
                        || volume.is_some_and(|(_, index)| index.contains(name))
                })
            {
                return Matches::unknown();
            }
        }
        let Some(identity) = names::identity(path, given, directory) else {
            return Matches::unknown();
        };
        let mut result = Matches::default();
        let mut aliases = Vec::new();
        let mut points = Vec::new();
        if let Some(point) = mount.filter(|point| path.starts_with(point)) {
            points.push(point.to_path_buf());
        } else {
            result.trash_incomplete = true;
        }
        for alias in repeats {
            if self.records.expired() {
                result.trash_incomplete = true;
                result.thumbnail_incomplete = true;
                break;
            }
            if let Some(repeat) = names::repeat(alias, identity, path) {
                names::add_name(path, alias, &mut names, &mut second_uris);
                if repeat.real != path {
                    if let Some(point) = repeat.point.filter(|point| repeat.real.starts_with(point))
                    {
                        if !points.contains(&point) {
                            if points.len() < MAX_VOLUMES {
                                points.push(point);
                            } else {
                                result.trash_incomplete = true;
                            }
                        }
                    } else {
                        result.trash_incomplete = true;
                    }
                    aliases.push(repeat.real);
                }
            } else {
                result.trash_incomplete = true;
                result.thumbnail_incomplete = true;
            }
        }
        if !repeats.is_empty() {
            names.extend(aliases.iter().map(PathBuf::as_path));
            let mut seen = HashSet::new();
            names.retain(|name| seen.insert(*name));
            seen.clear();
            second_uris.retain(|name| seen.insert(*name));
        }
        for name in &names {
            self.home.collect(name, &mut result, &mut self.remaining);
            if self.records.expired() {
                result.thumbnail_incomplete = true;
                result.trash_incomplete = true;
                continue;
            }
            self.thumbnails.collect(name, &mut result, &self.records);
        }
        for name in second_uris {
            if self.records.expired() {
                result.thumbnail_incomplete = true;
                break;
            }
            self.thumbnails.collect(name, &mut result, &self.records);
        }
        for point in points {
            self.volume_matches(&point, identity.0, &names, &mut result);
        }
        // one trash can be bound at several roots. relative paths use each
        // root's own base, but an absolute path can match the same item twice.
        if result.trash.len() > 1 {
            let mut seen = HashSet::new();
            result.trash.retain(|entry| {
                seen.insert((entry.parent, entry.path.file_name().map(OsStr::to_owned)))
            });
        }
        result
    }

    fn volume_matches(&mut self, mount: &Path, dev: u64, names: &[&Path], result: &mut Matches) {
        if !self.volumes.contains_key(mount) {
            if self.volumes.len() >= MAX_VOLUMES || self.records.expired() {
                result.trash_incomplete = true;
                return;
            }
            let locations = Locations::volume(&self.user, mount, dev);
            let catalog = Catalog::read(locations, self.user.uid, &mut self.records);
            self.volumes.insert(mount.to_path_buf(), (dev, catalog));
        }
        match self.volumes.get(mount) {
            Some((seen, catalog)) if *seen == dev => {
                result.trash_incomplete |= self.records.expired();
                for name in names {
                    if name.starts_with(mount) {
                        catalog.collect(name, result, &mut self.remaining);
                    }
                }
            }
            _ => result.trash_incomplete = true,
        }
    }
}

pub(crate) fn usage(mount: Option<&Path>, dev: Option<u64>) -> Usage {
    let Some(user) = User::invoking() else {
        return Usage::default();
    };
    volume_usage(&user, mount, dev)
}

fn volume_usage(user: &User, mount: Option<&Path>, dev: Option<u64>) -> Usage {
    let Some(dev) = dev else {
        return Usage {
            incomplete: true,
            ..Usage::default()
        };
    };
    let mut budget = trash::Budget::default();
    let top = mount.map_or_else(
        || Locations {
            incomplete: true,
            ..Locations::default()
        },
        |point| Locations::volume(user, point, dev),
    );
    let locations = Locations::home(user).unique(top);
    let mut total = Usage {
        incomplete: locations.incomplete,
        ..Usage::default()
    };
    for root in locations.roots {
        if budget.expired() {
            total.incomplete = true;
            break;
        }
        let count = trash::usage(&root.dir, dev, user.uid, &mut budget);
        total.incomplete |= count.incomplete;
        if let Some(bytes) = total.bytes.checked_add(count.bytes) {
            total.bytes = bytes;
            total.files += count.files;
        } else {
            total.incomplete = true;
        }
    }
    total
}
