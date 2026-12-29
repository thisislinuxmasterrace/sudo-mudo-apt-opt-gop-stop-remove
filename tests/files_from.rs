// --files-from and -0: list parsing (newline, nul, crlf, stdin, empty entries).
// run in the vm only (tests erase files): cargo test --locked --test files_from
mod common;

use std::fs;

use common::*;

#[test]
fn files_from_reads_one_path_per_line_and_adds_the_positional_ones() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let lists = tempfile::tempdir().unwrap();
    let spaced = write_file(dir.path(), "a b.txt");
    let plain = write_file(dir.path(), "c.txt");
    let extra = write_file(dir.path(), "d.txt");
    let list = write_bytes(
        lists.path(),
        "list.txt",
        format!("{}\n\n{}\n", path_str(&spaced), path_str(&plain)).as_bytes(),
    );

    let out = run(
        &["-f", "--files-from", path_str(&list), path_str(&extra)],
        "",
    );

    assert_exit(&out, 0);
    assert!(!spaced.exists());
    assert!(!plain.exists());
    assert!(!extra.exists());
    assert!(String::from_utf8_lossy(&out.stderr).contains("note: 2 paths read from"));
}

#[test]
fn files_from_dash_reads_the_list_from_stdin() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(
        &["-f", "--files-from", "-"],
        &format!("{}\n", path_str(&file)),
    );

    assert_exit(&out, 0);
    assert!(!file.exists());
    assert!(String::from_utf8_lossy(&out.stderr).contains("note: 1 path read from stdin"));
}

#[test]
fn null_separated_list_erases_each_path() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let lists = tempfile::tempdir().unwrap();
    let spaced = write_file(dir.path(), "a b.txt");
    let plain = write_file(dir.path(), "c.txt");
    let list = write_bytes(
        lists.path(),
        "list.bin",
        format!("{}\0{}\0", path_str(&spaced), path_str(&plain)).as_bytes(),
    );

    let out = run(&["-f", "-0", "--files-from", path_str(&list)], "");

    assert_exit(&out, 0);
    assert!(!spaced.exists());
    assert!(!plain.exists());
}

#[test]
fn crlf_list_erases_each_path_and_skips_blank_lines() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let lists = tempfile::tempdir().unwrap();
    let first = write_file(dir.path(), "a.txt");
    let second = write_file(dir.path(), "b.txt");
    let list = write_bytes(
        lists.path(),
        "list.txt",
        format!("{}\r\n\r\n{}\r\n", path_str(&first), path_str(&second)).as_bytes(),
    );

    let out = run(&["-f", "--files-from", path_str(&list)], "");

    assert_exit(&out, 0);
    assert!(!first.exists());
    assert!(!second.exists());
    assert!(String::from_utf8_lossy(&out.stderr).contains("note: 2 paths read from"));
}

#[test]
fn list_without_a_final_line_break_still_loses_a_trailing_cr() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let lists = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let list = write_bytes(
        lists.path(),
        "list.txt",
        format!("{}\r", path_str(&file)).as_bytes(),
    );

    let out = run(&["-f", "--files-from", path_str(&list)], "");

    assert_exit(&out, 0);
    assert!(!file.exists());
}

/// one `\r` is dropped at the end of every line, with or without a final line break, so a name that
/// ends in `\r` is reachable only with -0.
#[cfg(unix)]
#[test]
fn newline_list_selects_the_name_without_its_final_cr() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let lists = tempfile::tempdir().unwrap();
    let plain = write_file(dir.path(), "report");
    let odd = write_file(dir.path(), "report\r");
    let selected = |bytes: &[u8], extra: &[&str]| {
        let list = write_bytes(lists.path(), "list.bin", bytes);
        let mut args = vec!["--dry-run", "--json", "--files-from", path_str(&list)];
        args.extend(extra);
        let out = run(&args, "");
        assert_exit(&out, 0);
        let document: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let paths: Vec<_> = document["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|target| target["path"].clone())
            .collect();
        serde_json::Value::from(paths)
    };

    // the bytes of the name `report\r`, as the last line and as a terminated line.
    for list in [path_str(&odd).to_owned(), format!("{}\n", path_str(&odd))] {
        assert_eq!(
            selected(list.as_bytes(), &[]),
            serde_json::json!([path_str(&plain)])
        );
    }
    assert_eq!(
        selected(format!("{}\0", path_str(&odd)).as_bytes(), &["-0"]),
        serde_json::json!([path_str(&odd)])
    );
    assert!(plain.exists() && odd.exists());
}

#[cfg(unix)]
#[test]
fn null_separated_list_keeps_a_cr_at_the_end_of_a_name() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let lists = tempfile::tempdir().unwrap();
    let plain = write_file(dir.path(), "x.txt");
    let odd = write_file(dir.path(), "x.txt\r");
    let list = write_bytes(
        lists.path(),
        "list.bin",
        format!("{}\0", path_str(&odd)).as_bytes(),
    );

    let out = run(&["-f", "-0", "--files-from", path_str(&list)], "");

    assert_exit(&out, 0);
    assert!(!odd.exists());
    assert!(plain.exists());
}

#[test]
fn empty_files_from_erases_nothing_and_exits_with_one() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let lists = tempfile::tempdir().unwrap();
    let keep = write_file(dir.path(), "keep.txt");
    let blank = write_bytes(lists.path(), "blank.txt", b"\n\n");
    let empty = write_bytes(lists.path(), "empty.txt", b"");

    for list in [&blank, &empty] {
        let out = run(&["-f", "--files-from", path_str(list)], "");

        assert_exit(&out, 1);
        assert!(String::from_utf8_lossy(&out.stderr).contains("no paths were given"));
        assert!(keep.exists());
    }
}

#[test]
fn unreadable_files_from_is_an_error_before_anything_is_erased() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let keep = write_file(dir.path(), "keep.txt");
    let missing = dir.path().join("no-such-list.txt");

    let out = run(
        &["-f", "--files-from", path_str(&missing), path_str(&keep)],
        "",
    );

    assert_exit(&out, 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("no-such-list.txt"));
    assert!(keep.exists());
}

#[test]
fn null_without_files_from_is_an_argument_error() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["-0", "-f", path_str(&file)], "");

    assert_exit(&out, 2);
    assert!(file.exists());
}

#[test]
fn files_from_with_free_space_is_an_argument_error() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();

    let out = run(
        &["free-space", "--files-from", "-", path_str(dir.path())],
        "",
    );

    assert_exit(&out, 2);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn null_separated_list_keeps_a_newline_inside_a_name() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let lists = tempfile::tempdir().unwrap();
    let odd = write_file(dir.path(), "x\ny.txt");
    let list = write_bytes(
        lists.path(),
        "list.bin",
        format!("{}\0", path_str(&odd)).as_bytes(),
    );

    let out = run(&["-f", "-0", "--files-from", path_str(&list)], "");

    assert_exit(&out, 0);
    assert!(!odd.exists());
}

/// a list from `find dir` names the directory before its entries: they are erased with it, counted
/// once, and the run succeeds instead of failing on names the walk already removed.
#[cfg(unix)]
#[test]
fn a_find_list_erases_the_entries_with_their_directory() {
    crate::common::require_sudo!();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("dir");
    fs::create_dir_all(dir.join("sub")).unwrap();
    let a = write_file(&dir, "a.txt");
    let b = write_file(&dir.join("sub"), "b.txt");
    let list: String = [&dir, &dir.join("sub"), &b, &a]
        .iter()
        .map(|path| format!("{}\0", path_str(path)))
        .collect();

    let dry = run(&["-n", "-r", "-0", "--files-from", "-"], &list);
    assert_exit(&dry, 0);
    let card = String::from_utf8_lossy(&dry.stdout);
    assert_eq!(card.matches(path_str(&dir)).count(), 1, "{card}");
    assert!(
        String::from_utf8_lossy(&dry.stderr).contains(&format!(
            "note: {} and 2 more paths are inside other targets and are erased with them",
            path_str(&dir.join("sub"))
        )),
        "{}",
        String::from_utf8_lossy(&dry.stderr)
    );

    let out = run(&["-y", "-r", "-0", "--files-from", "-"], &list);
    assert_exit(&out, 0);
    assert!(!dir.exists());
    assert!(root.path().exists());
}

#[test]
fn files_from_dash_without_force_is_an_argument_error() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["--files-from", "-"], &format!("{}\n", path_str(&file)));

    assert_exit(&out, 2);
    assert!(file.exists());
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs -y or -n"));
}

#[cfg(unix)]
#[test]
fn a_find_list_keeps_explicit_targets_excluded_from_the_outer_walk() {
    crate::common::require_sudo!();
    for reversed in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("dir");
        let sub = dir.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let file = write_file(&sub, "named.txt");
        let other = write_file(&sub, "keep.txt");
        let mut paths = [path_str(&dir), path_str(&sub), path_str(&file)];
        if reversed {
            paths.reverse();
        }
        let list = paths.join("\n");
        let args = ["-r", "--exclude", "sub/*.txt", "--files-from", "-"];
        let dry = run(&[&["-n", "--json"][..], &args].concat(), &list);
        assert_exit(&dry, 0);
        let json: serde_json::Value = serde_json::from_slice(&dry.stdout).unwrap();
        let targets = json["targets"].as_array().unwrap();
        assert_eq!(targets.len(), 2);
        assert!(targets.iter().any(|t| t["path"] == path_str(&file)));
        assert!(file.exists() && other.exists());

        let out = run(&[&["-y"][..], &args].concat(), &list);
        assert_exit(&out, 0);
        assert!(!file.exists());
        assert!(other.exists());
    }
}
