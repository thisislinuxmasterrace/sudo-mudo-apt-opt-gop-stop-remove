use super::*;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

struct Desktop {
    temp: tempfile::TempDir,
    uid: u32,
}

fn mkdir(path: &Path) {
    fs::create_dir(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn write(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

impl Desktop {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        fs::set_permissions(base, fs::Permissions::from_mode(0o700)).unwrap();
        for part in [
            "home",
            "home/.local",
            "home/.local/share",
            "home/.cache",
            "volume",
        ] {
            mkdir(&base.join(part));
        }
        let uid = nix::unistd::geteuid().as_raw();
        Self { temp, uid }
    }

    fn home(&self) -> PathBuf {
        self.temp.path().join("home")
    }

    fn user(&self) -> User {
        User {
            uid: self.uid,
            home: self.home(),
        }
    }

    fn top(&self) -> PathBuf {
        self.temp.path().join("volume")
    }

    fn target(&self) -> PathBuf {
        let path = self.top().join("scan #1");
        write(&path, b"current file");
        path
    }

    fn trash(&self, root: &Path, original: &str) {
        mkdir(root);
        mkdir(&root.join("info"));
        mkdir(&root.join("files"));
        write(&root.join("files/old"), b"previous file");
        write(
            &root.join("info/old.trashinfo"),
            format!("[Trash Info]\nPath={original}\nDeletionDate=2025-03-17T14:50:00\n").as_bytes(),
        );
    }

    fn cached(&self, path: &Path, size: &str) -> PathBuf {
        let cache = self.home().join(".cache/thumbnails");
        if !cache.exists() {
            mkdir(&cache);
        }
        let dir = cache.join(size);
        mkdir(&dir);
        let uri = thumbnail::uri(path);
        let file = dir.join(thumbnail::filename(&uri));
        write(&file, &thumbnail::test_png(&uri));
        file
    }

    fn search(&self) -> Search {
        Search::new(self.user())
    }

    fn find(&self, path: &Path) -> Matches {
        self.search().find(path, Some(&self.top()), false)
    }

    fn usage(&self) -> Usage {
        let dev = self.top().metadata().unwrap().dev();
        volume_usage(&self.user(), Some(&self.top()), Some(dev))
    }
}

#[test]
fn the_home_and_both_volume_trashes_match_only_the_exact_path() {
    let desk = Desktop::new();
    let path = desk.target();
    let home = desk.home().join(".local/share/Trash");
    desk.trash(&home, &path.to_string_lossy().replace(" #", "%20%23"));
    let shared = desk.top().join(".Trash");
    mkdir(&shared);
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
    let uid = shared.join(desk.uid.to_string());
    let personal = desk.top().join(format!(".Trash-{}", desk.uid));
    for root in [&uid, &personal] {
        desk.trash(root, "scan%20%231");
    }
    let mut search = desk.search();
    let found = search.find(&path, Some(&desk.top()), false);
    assert!(!found.trash_incomplete && !found.thumbnail_incomplete);
    assert_eq!(found.trash.len(), 3);
    for (entry, root) in found.trash.iter().zip([home, uid, personal]) {
        assert_eq!(entry.root, root);
        assert_eq!(entry.path, root.join("files/old"));
        assert_eq!(entry.date.as_deref(), Some("2025-03-17"));
        assert_eq!(fs::read(&entry.path).unwrap(), b"previous file");
    }
    assert_eq!(fs::read(&path).unwrap(), b"current file");
    let other = desk.top().join("other");
    mkdir(&other);
    let same_name = other.join("scan #1");
    write(&same_name, b"unrelated");
    assert_eq!(
        search.find(&same_name, Some(&desk.top()), false),
        Matches::default()
    );
    assert_eq!(
        search.find(&other, Some(&desk.top()), true),
        Matches::default()
    );
    assert_eq!(
        desk.usage(),
        Usage {
            files: 3,
            bytes: 39,
            incomplete: false
        }
    );
}

#[test]
fn the_same_trash_can_have_a_different_base_for_relative_names() {
    let desk = Desktop::new();
    let path = desk.target();
    let top = desk.top();
    let dev = top.metadata().unwrap().dev();
    let root = top.join(format!(".Trash-{}", desk.uid));
    for name in [
        "scan%20%231".to_owned(),
        path.to_string_lossy().replace(" #", "%20%23"),
    ] {
        if root.exists() {
            fs::write(
                root.join("info/old.trashinfo"),
                format!("[Trash Info]\nPath={name}\n"),
            )
            .unwrap();
        } else {
            desk.trash(&root, &name);
        }
        let mut search = desk.search();
        // model the same directory also bound as the user's home trash.
        let mut home = Locations::volume(&desk.user(), &top, dev);
        assert_eq!(home.roots.len(), 1);
        home.roots[0].base = desk.home().join(".local/share");
        let alias = home.roots[0].base.join("Trash");
        home.roots[0].location = alias.clone();
        home.roots[0].topdir = false;
        search.home = Catalog::read(home, desk.uid, &mut search.records);
        let found = search.find(&path, Some(&top), false);
        assert_eq!(found.trash.len(), 1);
        let expected = if name.starts_with('/') { &alias } else { &root };
        assert_eq!(found.trash[0].path, expected.join("files/old"));
        assert!(!found.trash_incomplete);
    }
}

#[test]
fn a_thumbnail_needs_an_exact_uri_in_a_named_cache_size() {
    let desk = Desktop::new();
    let path = desk.target();
    let normal = desk.cached(&path, "normal");
    let large = desk.cached(&path, "large");
    let x_large = desk.cached(&path, "x-large");
    let xx_large = desk.cached(&path, "xx-large");
    desk.cached(&path, "fail");
    let matches = desk.find(&path);
    assert!(!matches.thumbnail_incomplete);
    assert_eq!(
        matches
            .thumbnails
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>(),
        [normal.clone(), large.clone(), x_large, xx_large]
    );
    write(&normal, &thumbnail::test_png(b"file:///different"));
    let mismatched = desk.find(&path);
    assert!(
        !mismatched
            .thumbnails
            .iter()
            .any(|(path, _)| path == &normal)
    );
    assert_eq!(mismatched.thumbnails.len(), 3);
    write(&large, b"no readable uri");
    let partial = desk.find(&path);
    assert!(partial.thumbnail_incomplete);
    assert_eq!(partial.thumbnails.len(), 2);
    assert_eq!(fs::read(&path).unwrap(), b"current file");
}

#[test]
fn missing_caches_are_silent_but_unsafe_ones_are_incomplete() {
    let desk = Desktop::new();
    let file = desk.target();
    assert_eq!(desk.find(&file), Matches::default());
    assert_eq!(desk.usage(), Usage::default());
    symlink(desk.home(), desk.home().join(".cache/thumbnails")).unwrap();
    let shared = desk.top().join(".Trash");
    mkdir(&shared);
    desk.trash(&shared.join(desk.uid.to_string()), "scan%20%231");
    assert_eq!(desk.find(&file), Matches::unknown());
    assert_eq!(
        desk.usage(),
        Usage {
            incomplete: true,
            ..Usage::default()
        }
    );
    let personal = desk.top().join(format!(".Trash-{}", desk.uid));
    desk.trash(&personal, "scan%20%231");
    let partial = desk.find(&file);
    assert_eq!(partial.trash.len(), 1);
    assert!(partial.trash_incomplete && partial.thumbnail_incomplete);
    assert_eq!(
        desk.usage(),
        Usage {
            files: 1,
            bytes: 13,
            incomplete: true
        }
    );
}

#[test]
fn an_unresolved_parent_or_final_link_cannot_select_a_different_thumbnail() {
    let desk = Desktop::new();
    let file = desk.target();
    desk.cached(&file, "normal");
    let link = desk.top().join("alias");
    symlink(&file, &link).unwrap();
    assert_eq!(desk.find(&link), Matches::unknown());
    let subdir = desk.home().join("nested");
    mkdir(&subdir);
    symlink(&subdir, desk.top().join("dir")).unwrap();
    write(&desk.home().join("scan #1"), b"another file");
    let ambiguous = desk.top().join("dir/../scan #1");
    assert_eq!(desk.find(&ambiguous), Matches::unknown());
    assert!(
        desk.find(&fs::canonicalize(ambiguous).unwrap())
            .thumbnails
            .is_empty()
    );
}

#[test]
fn both_names_of_a_file_are_checked_only_after_verifying_the_entry() {
    let desk = Desktop::new();
    let path = desk.target();
    let link = desk.home().join("pictures");
    symlink(desk.top(), &link).unwrap();
    let named = link.join("scan #1");
    let cached = desk.cached(&named, "normal");
    let real = desk.cached(&path, "large");
    let home = desk.home().join(".local/share/Trash");
    desk.trash(&home, &named.to_string_lossy());
    let mut search = desk.search();
    let found = search.find_named(&path, &named, &[], Some(&desk.top()), false);
    let mut double = std::ffi::OsString::from("/");
    double.push(named.as_os_str());
    let second = search.find_named(&path, Path::new(&double), &[], Some(&desk.top()), false);
    assert_eq!(second, found);
    let with_repeats = search.find_named(
        &path,
        &path,
        &[named.clone(), path.clone(), named.clone()],
        Some(&desk.top()),
        false,
    );
    assert_eq!(with_repeats, found);
    assert_eq!(
        found
            .thumbnails
            .into_iter()
            .map(|(path, _)| path)
            .collect::<Vec<_>>(),
        [real, cached]
    );
    assert_eq!(found.trash.len(), 1);
    let other = desk.home().join("different");
    write(&other, b"unrelated");
    assert_eq!(
        search.find_named(&path, &other, &[], Some(&desk.top()), false),
        Matches::unknown()
    );
    assert_eq!(
        search.find_named(&desk.top(), &link, &[], Some(&desk.top()), true),
        Matches::unknown()
    );
}

#[test]
fn a_double_leading_slash_gets_its_own_thumbnail_key_but_one_trash_match() {
    let desk = Desktop::new();
    let path = desk.target();
    let mut given = std::ffi::OsString::from("/");
    given.push(path.as_os_str());
    let given = PathBuf::from(given);
    let cached = desk.cached(&given, "normal");
    desk.trash(
        &desk.home().join(".local/share/Trash"),
        &path.to_string_lossy().replace(" #", "%20%23"),
    );
    let lexical = std::path::absolute(crate::paths::normalize(&given)).unwrap();
    assert_eq!(lexical.as_os_str(), given.as_os_str());
    let found = desk
        .search()
        .find_named(&path, &lexical, &[], Some(&desk.top()), false);
    assert_eq!(found.thumbnails.len(), 1);
    assert_eq!(found.thumbnails[0].0, cached);
    assert_eq!(found.trash.len(), 1);
}

#[test]
fn a_shared_time_limit_stops_new_queries_without_waiting_on_another_path() {
    let desk = Desktop::new();
    let path = desk.target();
    desk.cached(&path, "normal");
    let mut search = desk.search();
    search.time_left = Duration::ZERO;
    assert_eq!(
        search.find(&path, Some(&desk.top()), false),
        Matches::unknown()
    );
    assert!(search.volumes.is_empty());
}

#[test]
fn an_expired_search_keeps_verified_home_and_volume_trash_matches() {
    let desk = Desktop::new();
    let path = desk.target();
    let home = desk.home().join(".local/share/Trash");
    let volume = desk.top().join(format!(".Trash-{}", desk.uid));
    desk.trash(&home, &path.to_string_lossy().replace(" #", "%20%23"));
    desk.trash(&volume, "scan%20%231");
    desk.cached(&path, "normal");
    let mut search = desk.search();
    let other = desk.top().join("other");
    write(&other, b"other");
    assert_eq!(
        search.find(&other, Some(&desk.top()), false),
        Matches::default()
    );
    search.time_left = Duration::ZERO;
    let lookups = search.thumbnails.lookups;
    let found = search.find(&path, Some(&desk.top()), false);
    assert!(found.trash_incomplete && found.thumbnail_incomplete);
    assert_eq!(found.trash.len(), 2);
    assert_eq!(found.trash[0].root, home);
    assert_eq!(found.trash[1].root, volume);
    assert!(found.thumbnails.is_empty());
    assert_eq!(search.thumbnails.lookups, lookups);
    assert_eq!(search.remaining, MAX_MATCHES - 2);
}

#[test]
fn exhausted_budgets_leave_confirmed_matches_and_gaps() {
    let desk = Desktop::new();
    let file = desk.target();
    desk.cached(&file, "normal");
    desk.cached(&file, "large");
    let root = desk.home().join(".local/share/Trash");
    desk.trash(&root, &file.to_string_lossy());
    let mut search = desk.search();
    search.remaining = 1;
    search.thumbnails.lookups = 1;
    let first = search.find(&file, Some(&desk.top()), false);
    assert_eq!(first.thumbnails.len(), 1);
    assert_eq!(first.trash.len(), 1);
    assert!(first.thumbnail_incomplete && !first.trash_incomplete);
    assert_eq!(
        search.find(&file, Some(&desk.top()), false),
        Matches::unknown()
    );
    let mut search = desk.search();
    search.thumbnails.bytes = 3;
    let unknown = search.find(&file, None, false);
    assert!(unknown.thumbnails.is_empty() && unknown.thumbnail_incomplete);
    assert!(unknown.trash_incomplete);
    assert_eq!(unknown.trash.len(), 1);
}
