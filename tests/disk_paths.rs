//! paths under /dev: refused before anything is opened for writing. /dev/null stands in for a disk:
//! it is a character device, so no block device is needed and nothing can be written. the names
//! avoid the word the vm profile filters out, so these run there too.
#![cfg(unix)]

mod common;

use common::*;
use serde_json::Value;
use std::process::Output;

fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

fn document(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

/// the advice after a refused whole disk or a mixed run, in a pipe: ascii glyphs, no color.
fn advice() -> String {
    let (way, trim) = if cfg!(target_os = "macos") {
        (
            "this mac: erase all content and settings (apple silicon or t2, macos 12 or later)\n    older macs: disk utility in macos recovery; external disks: disk utility",
            "trim is not an erase.",
        )
    } else {
        (
            "nwipe, or boot shredos (it runs nwipe) to erase the system disk",
            "blkdiscard and trim are not an erase.",
        )
    };
    format!(
        "to erase a whole disk, check the device name first, then:\n  -> {way}\nnone of these is run from here; each destroys everything on the whole drive and cannot be undone.\n{trim}\n"
    )
}

const MIXED: &str = "error: devices cannot be mixed with files\n  help: erase the devices and the files in separate runs\n";

#[test]
fn a_disk_beside_a_file_refuses_the_whole_run_with_the_advice() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    for flag in ["-n", "-y"] {
        let out = run(&[flag, "/dev/null", path_str(&file)], "");
        assert_exit(&out, 1);
        assert_eq!(
            stderr(&out),
            format!("{MIXED}{}nothing was erased\n", advice()),
            "{flag}"
        );
        assert!(out.stdout.is_empty());
    }
    assert_eq!(std::fs::read(&file).unwrap(), b"sensitive data");
}

#[test]
fn a_mixed_run_in_json_keeps_only_the_error_on_stderr() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let out = run(&["-n", "--json", path_str(&file), "/dev/null"], "");
    assert_exit(&out, 1);
    assert_eq!(stderr(&out), MIXED);
    let document = document(&out);
    assert_eq!(document["mode"], "device");
    assert_eq!(document["dry_run"], true);
    assert_eq!(document["outcome"], "refused");
    assert_eq!(document["exit_code"], 1);
    assert_eq!(document["targets"], serde_json::json!([]));
    let error = &document["errors"][0];
    assert_eq!(error["code"], "devices_mixed");
    assert_eq!(error["path"], Value::Null);
    assert_eq!(error["message"], "devices cannot be mixed with files");
    assert_eq!(
        error["help"],
        "erase the devices and the files in separate runs"
    );
}

#[test]
fn a_link_to_a_special_node_is_not_followed() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("disk");
    std::os::unix::fs::symlink("/dev/null", &link).unwrap();
    let out = run(&["-n", path_str(&link)], "");
    assert_exit(&out, 1);
    assert_eq!(
        stderr(&out),
        format!(
            "error: {} is a symbolic link to a device, which is not followed\n  help: name the device path itself, for example /dev/sdb\nnothing was erased\n",
            link.display()
        )
    );
    let out = run(&["-n", "--json", path_str(&link)], "");
    assert_exit(&out, 1);
    let document = document(&out);
    assert_eq!(document["mode"], "device");
    let error = &document["errors"][0];
    assert_eq!(error["code"], "device");
    assert_eq!(error["path"], path_str(&link));
    assert_eq!(
        error["help"],
        "name the device path itself, for example /dev/sdb"
    );
    assert!(link.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn without_a_terminal_a_disk_path_is_not_sent_to_y() {
    crate::common::require_sudo!();
    // stdin is a pipe: the usage check comes before the paths, and -y would not help a device.
    let out = run(&["/dev/null"], "");
    assert_exit(&out, 2);
    assert_eq!(
        stderr(&out),
        "error: cannot ask the question: stdin or stderr is not a terminal\n  help: run it from a terminal: a device is erased only after its path is typed, and -y does not skip that\n"
    );
}

#[test]
fn recursion_is_refused_for_a_disk_path() {
    crate::common::require_sudo!();
    let out = run(&["-r", "-n", "/dev/null"], "");
    assert_exit(&out, 1);
    assert_eq!(
        stderr(&out),
        "error: -r cannot be used with devices: a device is erased as a whole\nnothing was erased\n"
    );
}

#[test]
fn a_missing_node_under_dev_is_a_missing_path() {
    crate::common::require_sudo!();
    let out = run(&["-n", "--json", "/dev/mudo-no-such-node"], "");
    assert_exit(&out, 1);
    let document = document(&out);
    assert_eq!(document["mode"], "erase");
    assert_eq!(document["errors"][0]["code"], "not_found");
}

#[cfg(target_os = "linux")]
#[test]
fn a_character_node_alone_is_not_a_block_device() {
    crate::common::require_sudo!();
    let expected = "error: /dev/null is not a block device\n  note: only whole disks and partitions are erased as devices\nnothing was erased\n";
    for flag in ["-n", "-y"] {
        let out = run(&[flag, "/dev/null"], "");
        assert_exit(&out, 1);
        assert_eq!(stderr(&out), expected, "{flag}");
        assert!(out.stdout.is_empty());
    }
    let out = run(&["-n", "--json", "/dev/null"], "");
    assert_exit(&out, 1);
    let document = document(&out);
    assert_eq!(document["mode"], "device");
    assert_eq!(document["outcome"], "refused");
    let error = &document["errors"][0];
    assert_eq!(error["code"], "device");
    assert_eq!(error["path"], "/dev/null");
    assert_eq!(error["message"], "/dev/null is not a block device");
    assert_eq!(error["help"], Value::Null);
    assert_eq!(
        stderr(&out),
        "error: /dev/null is not a block device\n  note: only whole disks and partitions are erased as devices\n"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_mac_disk_is_refused_by_its_name_with_the_advice() {
    crate::common::require_sudo!();
    let note = "  note: only files, trees and free space are erased here\n";
    let out = run(&["-n", "/dev/null"], "");
    assert_exit(&out, 1);
    assert_eq!(
        stderr(&out),
        format!("error: /dev/null is a device, not a file\n{note}nothing was erased\n")
    );
    // every mac has its boot disk; the name alone refuses it, nothing is opened.
    let out = run(&["-y", "/dev/disk0"], "");
    assert_exit(&out, 1);
    assert_eq!(
        stderr(&out),
        format!(
            "error: /dev/disk0 is a whole disk\n{note}{}nothing was erased\n",
            advice()
        )
    );
    let out = run(&["-n", "--json", "/dev/disk0"], "");
    assert_exit(&out, 1);
    let document = document(&out);
    assert_eq!(document["mode"], "device");
    assert_eq!(document["errors"][0]["code"], "device");
    assert_eq!(
        document["errors"][0]["message"],
        "/dev/disk0 is a whole disk"
    );
}
