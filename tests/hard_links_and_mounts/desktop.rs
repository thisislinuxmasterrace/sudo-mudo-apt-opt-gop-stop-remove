//! a user trash on a disposable mount. the nested sudo caller is root.

use super::{common::*, mounted};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

struct Volume {
    _mount: mounted::Mounted,
    scratch: tempfile::TempDir,
    top: PathBuf,
    trash: PathBuf,
}

impl Volume {
    fn new() -> Option<Self> {
        let scratch = tempfile::tempdir().unwrap();
        let top = scratch.path().join("volume");
        fs::create_dir(&top).unwrap();
        fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let mount = mounted::mount(
            &["-t", "tmpfs", "-o", "mode=0700,size=8m", "tmpfs"],
            &top,
            "a tmpfs",
        )?;
        let trash = top.join(".Trash-0");
        for dir in [&trash, &trash.join("info"), &trash.join("files")] {
            fs::create_dir(dir).unwrap();
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let info = write_bytes(
            &trash,
            "info/old.trashinfo",
            b"[Trash Info]\nPath=scan%20%231\nDeletionDate=2025-03-17T14:50:00\n",
        );
        fs::set_permissions(info, fs::Permissions::from_mode(0o600)).unwrap();
        Some(Self {
            _mount: mount,
            scratch,
            top,
            trash,
        })
    }

    fn document(&self, args: &[&str], code: i32) -> Value {
        let out = run_in(Some(&self.top), args, "");
        assert_exit(&out, code);
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

#[test]
fn trash_matches_are_filtered_but_never_erased_with_the_original() {
    crate::common::require_sudo!(root);
    let Some(volume) = Volume::new() else { return };
    let original = write_file(&volume.top, "scan #1");
    let payload = write_bytes(&volume.trash, "files/old", b"earlier copy");
    let selected = volume.document(&["check", "--json", "scan #1"], 5);
    assert_eq!(
        selected["fail_on"],
        json!([
            "git",
            "editor_backup",
            "sync",
            "cloud",
            "shared_blocks",
            "trash",
            "thumbnail"
        ])
    );
    let entry = &selected["targets"][0]["copies"][0];
    assert_eq!(
        *entry,
        json!({
            "kind": "trash", "root": volume.trash, "path": payload, "trashed_on": "2025-03-17", "fails": true
        })
    );
    let other = volume.document(&["check", "--json", "--fail-on", "thumbnail", "scan #1"], 0);
    assert_eq!(other["targets"][0]["copies"][0]["fails"], false);
    let preview = volume.document(&["-n", "--json", "scan #1"], 0);
    assert_eq!(preview["targets"][0]["copies"][0], *entry);
    assert_eq!(fs::read(&original).unwrap(), b"sensitive data");
    let log = volume.scratch.path().join("result.jsonl");
    let erase = volume.document(&["-y", "--json", "--log", path_str(&log), "scan #1"], 0);
    assert_eq!(erase["targets"][0]["copies"][0], *entry);
    let text = fs::read_to_string(log).unwrap();
    let logged: Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
    assert_eq!(logged["copies"][0], *entry);
    assert!(!original.exists());
    assert_eq!(fs::read(payload).unwrap(), b"earlier copy");
    assert!(volume.trash.join("info/old.trashinfo").exists());
}

#[test]
fn missing_payloads_are_gaps_only_for_the_recorded_original_and_selected_kind() {
    crate::common::require_sudo!(root);
    let Some(volume) = Volume::new() else { return };
    let original = write_file(&volume.top, "scan #1");
    write_file(&volume.top, "other");
    let missing = volume.document(&["check", "--json", "--fail-on", "trash", "scan #1"], 6);
    assert_eq!(missing["targets"][0]["could_not_check"], json!(["trash"]));
    let other = volume.document(&["check", "--json", "--fail-on", "trash", "other"], 0);
    assert_eq!(other["targets"][0]["could_not_check"], json!([]));
    let filtered = volume.document(&["check", "--json", "--fail-on", "thumbnail", "scan #1"], 0);
    assert_eq!(filtered["targets"][0]["could_not_check"], json!(["trash"]));
    let link = volume.trash.join("files/old");
    symlink(&original, &link).unwrap();
    let linked = volume.document(&["check", "--json", "scan #1"], 6);
    assert_eq!(linked["targets"][0]["copies"], json!([]));
    assert_eq!(fs::read(&original).unwrap(), b"sensitive data");
}

#[test]
fn a_trash_directory_with_excluded_files_stays_in_the_warning() {
    crate::common::require_sudo!(root);
    let Some(volume) = Volume::new() else { return };
    let original = volume.top.join("scan #1");
    fs::create_dir(&original).unwrap();
    write_file(&original, "current");
    let old = volume.trash.join("files/old");
    fs::create_dir(&old).unwrap();
    let kept = write_file(&old, "older.jpg");
    let out = run(
        &[
            "-rn",
            "--exclude",
            "*.jpg",
            path_str(&original),
            path_str(&old),
        ],
        "",
    );
    assert_exit(&out, 0);
    let preview = String::from_utf8_lossy(&out.stdout);
    assert!(preview.contains("trash: an entry"), "{preview}");
    assert_eq!(fs::read(kept).unwrap(), b"sensitive data");
}

#[test]
fn an_exclusion_keeps_only_the_surviving_trash_entries_in_the_result() {
    crate::common::require_sudo!(root);
    for (excluded, survives) in [("keep", false), ("old", true)] {
        let Some(volume) = Volume::new() else { return };
        let original = write_file(&volume.top, "scan #1");
        let files = volume.trash.join("files");
        let old = write_file(&files, "old");
        let sibling = write_file(&files, "keep");
        let out = run(
            &[
                "-ryq",
                "--exclude",
                excluded,
                path_str(&original),
                path_str(&files),
            ],
            "",
        );
        assert_exit(&out, 0);
        let text = String::from_utf8_lossy(&out.stderr);
        assert_eq!(text.contains("(trash entry)"), survives, "{text}");
        assert_eq!(old.exists(), survives);
        assert_ne!(sibling.exists(), survives);
        assert!(!original.exists());
    }
}

#[test]
fn the_preview_checks_the_trash_record_of_a_repeated_alias_in_either_order() {
    crate::common::require_sudo!(root);
    let Some(volume) = Volume::new() else { return };
    let dir = volume.top.join("folder");
    fs::create_dir(&dir).unwrap();
    let original = write_file(&dir, "photo");
    symlink("folder", volume.top.join("link")).unwrap();
    let info = volume.trash.join("info/old.trashinfo");
    fs::write(
        &info,
        b"[Trash Info]\nPath=link/photo\nDeletionDate=2025-03-17T14:50:00\n",
    )
    .unwrap();
    let payload = write_file(&volume.trash, "files/old");
    for (first, second) in [
        ("folder/photo", "link/photo"),
        ("link/photo", "folder/photo"),
    ] {
        let doc = volume.document(&["-n", "--json", first, second], 0);
        let targets = doc["targets"].as_array().unwrap();
        assert_eq!(targets.len(), 1);
        assert!(
            targets[0]["copies"]
                .as_array()
                .unwrap()
                .iter()
                .any(|copy| { copy["kind"] == "trash" && copy["path"] == json!(payload) }),
            "{doc}"
        );
    }
    assert!(original.exists() && payload.exists());
}

#[test]
fn the_preview_checks_the_mount_of_a_repeated_name_in_either_order() {
    crate::common::require_sudo!(root);
    let Some(volume) = Volume::new() else { return };
    let dir = volume.top.join("folder");
    let alias = volume.top.join("alias");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&alias).unwrap();
    let original = write_file(&dir, "photo");
    let Some(_bind) = mounted::mount(&["--bind", path_str(&dir)], &alias, "a bind mount") else {
        return;
    };
    fs::write(
        volume.trash.join("info/old.trashinfo"),
        b"[Trash Info]\nPath=folder/photo\nDeletionDate=2025-03-17T14:50:00\n",
    )
    .unwrap();
    let payload = write_file(&volume.trash, "files/old");
    for (first, second) in [
        ("alias/photo", "folder/photo"),
        ("folder/photo", "alias/photo"),
    ] {
        let doc = volume.document(&["-n", "--json", first, second], 0);
        let targets = doc["targets"].as_array().unwrap();
        assert_eq!(targets.len(), 1);
        assert!(
            targets[0]["copies"]
                .as_array()
                .unwrap()
                .iter()
                .any(|copy| { copy["kind"] == "trash" && copy["path"] == json!(payload) }),
            "{doc}"
        );
    }
    assert!(original.exists() && payload.exists());
}

#[test]
fn the_same_entry_through_a_bind_mount_is_gone_after_erasing_it() {
    crate::common::require_sudo!(root);
    let Some(volume) = Volume::new() else { return };
    let original = write_file(&volume.top, "scan #1");
    let payload = write_file(&volume.trash, "files/old");
    let alias = volume.top.join("alias");
    fs::create_dir(&alias).unwrap();
    let files = volume.trash.join("files");
    let Some(_bind) = mounted::mount(&["--bind", path_str(&files)], &alias, "a bind mount") else {
        return;
    };
    let out = run(
        &["-yq", path_str(&original), path_str(&alias.join("old"))],
        "",
    );
    assert_exit(&out, 0);
    assert!(!payload.exists());
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(!text.contains("trash entry"), "{text}");
}

#[test]
fn a_removed_trash_entry_can_also_be_another_targets_editor_backup() {
    crate::common::require_sudo!(root);
    let Some(volume) = Volume::new() else { return };
    let original = write_file(&volume.top, "scan #1");
    let note = write_file(&volume.trash, "files/notes");
    let backup = write_file(&volume.trash, "files/notes~");
    let alias = volume.top.join("alias");
    symlink(volume.trash.join("files"), &alias).unwrap();
    fs::rename(
        volume.trash.join("info/old.trashinfo"),
        volume.trash.join("info/notes~.trashinfo"),
    )
    .unwrap();
    let out = run(
        &[
            "-yq",
            path_str(&original),
            path_str(&note),
            path_str(&alias.join("notes~")),
        ],
        "",
    );
    assert_exit(&out, 0);
    assert!(!backup.exists());
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        !text.contains("(editor backup)") && !text.contains("(trash entry)"),
        "{text}"
    );
}

#[test]
fn a_second_target_under_a_directory_alias_covers_the_trashed_copy() {
    crate::common::require_sudo!(root);
    let Some(volume) = Volume::new() else { return };
    let original = write_file(&volume.top, "scan #1");
    let payload = write_file(&volume.trash, "files/old");
    let alias = volume.top.join("alias");
    symlink(volume.trash.join("files"), &alias).unwrap();
    let preview = |second: &Path| {
        let out = run(&["-n", path_str(&original), path_str(second)], "");
        assert_exit(&out, 0);
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(!preview(&payload).contains("trash: an entry"));
    assert!(!preview(&alias.join("old")).contains("trash: an entry"));
    assert_eq!(fs::read(&payload).unwrap(), b"sensitive data");
}
