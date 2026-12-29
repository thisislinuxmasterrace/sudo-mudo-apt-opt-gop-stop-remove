//! simulate an output file running out of room without filling a filesystem.
#![cfg(target_os = "linux")]

mod common;

use common::*;
use std::fs;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

fn limited(bytes: u64) -> Command {
    let mut cmd = Command::new(BIN);
    cmd.args(["apt", "opt", "gop", "stop", "remove"]);
    // safety: the child changes only its own signal disposition and resource limit before exec.
    unsafe {
        cmd.pre_exec(move || {
            let limit = libc::rlimit {
                rlim_cur: bytes,
                rlim_max: bytes,
            };
            if libc::signal(libc::SIGXFSZ, libc::SIG_IGN) == libc::SIG_ERR
                || libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd
}

#[test]
fn each_failed_log_line_stops_the_next_change_including_parent_removal() {
    crate::common::require_sudo!(runner);
    let root = tempfile::tempdir().unwrap();
    let tree = root.path().join("tree");
    let deepest = tree.join("a/b");
    let baseline = root.path().join("complete");
    fs::create_dir_all(&deepest).unwrap();
    let out = run(&["-ry", "--log", path_str(&baseline), path_str(&tree)], "");
    assert_exit(&out, 0);
    let text = fs::read_to_string(baseline).unwrap();
    let lengths: Vec<_> = text.split_inclusive('\n').map(str::len).collect();
    assert_eq!(lengths.len(), 6, "{text}");

    // target, innermost directory, its parent, the root of the tree, and end.
    for (line, removed) in [(1, 0), (2, 1), (3, 2), (4, 3), (5, 3)] {
        let log = root.path().join(format!("log{line}"));
        let bytes = lengths[..line].iter().sum::<usize>() + lengths[line] / 2;
        fs::create_dir_all(&deepest).unwrap();
        let out = limited(bytes as u64)
            .args(["-ry", "--log", path_str(&log), path_str(&tree)])
            .output()
            .unwrap();
        assert_exit(&out, if line == 1 { 1 } else { 4 });
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("could not write the log"), "{stderr}");
        assert!(!stderr.contains("\nerased 1 directory"), "{stderr}");
        if line == 5 {
            assert!(stderr.contains("the log is incomplete"), "{stderr}");
        }
        let records = fs::read_to_string(&log).unwrap();
        assert_eq!(records.lines().count(), line, "{records}");
        for record in records.lines() {
            serde_json::from_str::<serde_json::Value>(record).unwrap();
        }
        assert_eq!(deepest.exists(), removed == 0, "{stderr}");
        assert_eq!(tree.join("a").exists(), removed < 2, "{stderr}");
        assert_eq!(tree.exists(), removed < 3, "{stderr}");
    }
}

#[test]
fn an_incomplete_json_save_warns_even_when_the_operation_succeeded() {
    crate::common::require_sudo!(runner);
    let root = tempfile::tempdir().unwrap();
    let file = write_file(root.path(), "sample");
    for args in [vec!["-n"], vec!["check", "--fail-on", "sync"]] {
        let result = root.path().join("result.json");
        let out = limited(32)
            .args(args)
            .arg("--json")
            .arg(&file)
            .stdout(Stdio::from(fs::File::create(&result).unwrap()))
            .output()
            .unwrap();
        assert_exit(&out, 0);
        assert_eq!(fs::metadata(result).unwrap().len(), 32);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("could not write the complete json result"),
            "{stderr}"
        );
        assert_eq!(fs::read(&file).unwrap(), b"sensitive data");
    }
}
