// --read-back after the pass of random data.
// run in the vm only (tests erase files): cargo test --locked --test verify
mod common;

use std::fs;

use common::*;

#[test]
fn verbose_names_the_one_random_pass() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let dry = run(&["-n", path_str(&file)], "");
    assert_exit(&dry, 0);
    // one pass is the only kind of erase, so the card does not count passes.
    let card = String::from_utf8_lossy(&dry.stdout);
    assert!(!card.contains("pass"), "{card}");
    assert_eq!(fs::read(&file).unwrap(), b"sensitive data");

    let out = run(&["--read-back", "-v", "-y", path_str(&file)], "");
    assert_exit(&out, 0);
    let text = String::from_utf8_lossy(&out.stderr);
    // the pass line comes before the write, the entry's line once it is erased.
    let pass = text.find("  pass 1/1: random\n");
    let erased = text.find(&format!("erased {} (14 bytes)\n", file.display()));
    assert!(pass.is_some() && pass < erased, "{text}");
    assert!(!text.contains("pass 2"), "{text}");
    assert!(!file.exists());
}

#[test]
fn read_back_erases_the_file_and_claims_nothing_about_old_copies() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["--read-back", "-y", path_str(&file)], "");

    assert_exit(&out, 0);
    assert!(!file.exists());
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("  not checked: "), "{text}");
    assert!(!text.contains("verified"), "{text}");
}

#[test]
fn read_back_erases_a_tree() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("nested")).unwrap();
    write_file(&tree, "a.txt");
    write_file(&tree.join("nested"), "b.txt");

    let out = run(&["-r", "--read-back", "-y", path_str(&tree)], "");

    assert_exit(&out, 0);
    assert!(!tree.exists());
}

#[test]
fn read_back_over_several_chunks_erases_the_file() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.bin");
    fs::write(&file, vec![0xAB; 2_500_000]).unwrap();

    let out = run(&["--read-back", "-y", path_str(&file)], "");

    assert_exit(&out, 0);
    assert!(!file.exists());
}

#[test]
fn read_back_dry_run_prints_no_note_and_keeps_the_file() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["--read-back", "--dry-run", path_str(&file)], "");

    assert_exit(&out, 0);
    assert!(!String::from_utf8_lossy(&out.stderr).contains("--read-back checks the new contents"));
    assert!(file.exists());
}

#[test]
fn read_back_with_free_space_is_an_argument_error() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();

    let out = run(&["free-space", path_str(dir.path()), "--read-back"], "");

    assert_exit(&out, 2);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

// /dev/null is a character device: the device rules must refuse it before anything is done. the name
// contains `device` so that `--skip device` leaves this test out of the vm run.
#[cfg(unix)]
#[test]
fn read_back_on_a_device_is_refused_before_anything_is_done() {
    crate::common::require_sudo!();
    use std::path::Path;

    let out = run(&["--read-back", "-y", "/dev/null"], "");

    assert_exit(&out, 1);
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("--read-back is not supported for devices yet")
    );
    assert!(Path::new("/dev/null").exists());
}
