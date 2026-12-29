use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;

use clap::Parser;
use nix::sys::signal::{Signal, raise};

use super::Options;
use super::at::seam::{self, Stage};

#[test]
#[ignore = "the signal campaign runs each stage in a fresh process"]
fn interrupt_at_stage() {
    let stage = match std::env::var("MUDO_INTERRUPT_STAGE").unwrap().as_str() {
        "hide" => Stage::Hide,
        "hidden-name" => Stage::HiddenName,
        "open" => Stage::Open,
        "before-verify" => Stage::BeforeVerify,
        "written" => Stage::Written,
        "put-back" => Stage::PutBack,
        name => panic!("unknown stage: {name}"),
    };
    let signal = match std::env::var("MUDO_INTERRUPT_SIGNAL").unwrap().as_str() {
        "int" => Signal::SIGINT,
        "term" => Signal::SIGTERM,
        "hup" => Signal::SIGHUP,
        name => panic!("unknown signal: {name}"),
    };
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("payload");
    let sentinel = fixture.path().join("sentinel");
    let log = fixture.path().join("erase.jsonl");
    let original = b"interrupt fixture";
    fs::write(&path, original).unwrap();
    fs::write(&sentinel, b"keep").unwrap();

    // the bytes of the hidden file once the pass has written them, read at the seam.
    let written = Rc::new(RefCell::new(Vec::new()));
    if stage == Stage::PutBack {
        // a read-back mismatch enters recovery independently of the signal: another writer flips
        // the first byte the pass wrote.
        let parent = fixture.path().to_path_buf();
        let snapshot = Rc::clone(&written);
        seam::set(Stage::BeforeVerify, None, move |hidden| {
            let hidden = parent.join(std::ffi::OsStr::from_bytes(hidden.to_bytes()));
            let bytes = fs::read(&hidden).unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(hidden)
                .unwrap()
                .write_all(&[!bytes[0]])
                .unwrap();
            snapshot.replace(bytes);
        });
    }
    let delivered = Rc::new(Cell::new(false));
    let observed = Rc::clone(&delivered);
    let parent = fixture.path().to_path_buf();
    let snapshot = Rc::clone(&written);
    seam::set(stage, None, move |hidden| {
        if matches!(stage, Stage::BeforeVerify | Stage::Written) {
            let hidden = parent.join(std::ffi::OsStr::from_bytes(hidden.to_bytes()));
            snapshot.replace(fs::read(hidden).unwrap());
        }
        raise(signal).unwrap();
        observed.set(true);
    });

    let code = erase_with_log(&path, &log, false);

    assert!(delivered.get(), "the requested stage was skipped");
    assert!(super::interrupted(), "the installed handler did not run");
    assert_eq!(code, ExitCode::from(crate::EXIT_INCOMPLETE));
    assert_eq!(fs::read(&sentinel).unwrap(), b"keep");
    let kept = fs::read(&path).unwrap();
    assert_eq!(kept.len(), original.len());
    let written = written.borrow();
    match stage {
        // the file keeps what the pass wrote, which is not the original.
        Stage::BeforeVerify | Stage::Written => {
            assert_eq!(kept, *written);
            assert_ne!(kept, original);
        }
        Stage::PutBack => {
            assert_eq!(kept[0], !written[0]);
            assert_eq!(kept[1..], written[1..]);
        }
        _ => assert_eq!(kept, original),
    }
    assert_eq!(
        fs::read_dir(fixture.path()).unwrap().count(),
        3,
        "a staged name was left behind"
    );
    let record = only_entry(&log);
    assert_eq!(record["path"], path.to_str().unwrap());
    assert_eq!(record["kind"], "file");
    assert_eq!(record["size"], original.len());
    assert_eq!(record["result"], "failed");
    if stage == Stage::PutBack {
        assert_eq!(record["detail"], "read_back_mismatch");
        assert_eq!(record["read_back"], "mismatch");
        assert_eq!(record["overwritten"], true);
    } else {
        assert_eq!(record["detail"], "interrupted");
        assert_eq!(record["overwritten"], serde_json::Value::Null);
    }
}

#[test]
#[ignore = "requires a fresh root process for the hard-link inventory"]
fn interrupt_during_tree_inventory() {
    assert!(nix::unistd::geteuid().is_root());
    let fixture = tempfile::tempdir().unwrap();
    let tree = fixture.path().join("tree");
    let file = tree.join("payload");
    let log = fixture.path().join("erase.jsonl");
    fs::create_dir(&tree).unwrap();
    fs::write(&file, b"original tree payload").unwrap();
    seam::set(Stage::Open, Some("tree"), |_| {
        raise(Signal::SIGTERM).unwrap();
    });

    // nothing was changed, so the run ends like an interrupt before the first path.
    assert_eq!(
        erase_with_log(&tree, &log, true),
        ExitCode::from(crate::EXIT_NOT_CONFIRMED)
    );
    assert!(super::interrupted());
    assert_eq!(fs::read(file).unwrap(), b"original tree payload");
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 1);
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 2);
    let record = only_entry(&log);
    assert_eq!(record["path"], tree.to_str().unwrap());
    // the tree was inspected before the inventory, so its entry keeps the kind.
    assert_eq!(record["kind"], "dir");
    assert_eq!(record["size"], 0);
    assert_eq!(record["overwritten"], false);
    assert_eq!(record["result"], "failed");
    assert_eq!(record["detail"], "interrupted");
    // its assessment is in the target record that comes before it.
    let target = records(&log, "target");
    assert_eq!(target.len(), 1);
    assert_eq!(target[0]["path"], tree.to_str().unwrap());
    assert_eq!(target[0]["kind"], "dir");
    assert!(target[0]["verdict"]["level"].is_string(), "{}", target[0]);
}

#[test]
#[ignore = "requires a fresh root process for the hard-link inventory"]
fn interrupt_after_tree_inventory() {
    assert!(nix::unistd::geteuid().is_root());
    let fixture = tempfile::tempdir().unwrap();
    let tree = fixture.path().join("tree");
    let log = fixture.path().join("erase.jsonl");
    fs::create_dir_all(tree.join("sub")).unwrap();
    // the inventory opens the empty `sub` last; the signal is seen before the first entry.
    seam::set(Stage::Open, Some("sub"), |_| {
        raise(Signal::SIGINT).unwrap();
    });

    assert_eq!(
        erase_with_log(&tree, &log, true),
        ExitCode::from(crate::EXIT_NOT_CONFIRMED)
    );
    assert!(super::interrupted());
    assert!(tree.join("sub").is_dir());
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 2);
    let record = only_entry(&log);
    assert_eq!(record["path"], tree.to_str().unwrap());
    assert_eq!(record["kind"], "dir");
    assert_eq!(record["result"], "failed");
    assert_eq!(record["detail"], "interrupted");
}

#[test]
#[ignore = "requires a fresh root process for the hard-link inventory"]
fn interrupt_during_a_later_tree_inventory() {
    assert!(nix::unistd::geteuid().is_root());
    let fixture = tempfile::tempdir().unwrap();
    let first = fixture.path().join("first");
    let tree = fixture.path().join("tree");
    let file = tree.join("payload");
    let log = fixture.path().join("erase.jsonl");
    fs::write(&first, b"first payload").unwrap();
    fs::create_dir(&tree).unwrap();
    fs::write(&file, b"original tree payload").unwrap();
    seam::set(Stage::Open, Some("tree"), |_| {
        raise(Signal::SIGHUP).unwrap();
    });

    assert_eq!(
        erase_paths_with_log(&[&first, &tree], &log, true),
        ExitCode::from(crate::EXIT_INCOMPLETE)
    );
    assert!(super::interrupted());
    assert!(!first.exists());
    assert_eq!(fs::read(file).unwrap(), b"original tree payload");
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 2);
    let entries = records(&log, "entry");
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries[0]["path"], first.to_str().unwrap());
    assert_eq!(entries[0]["result"], "erased");
    assert_eq!(entries[0]["read_back"], "match");
    assert_eq!(entries[1]["path"], tree.to_str().unwrap());
    assert_eq!(entries[1]["kind"], "dir");
    assert_eq!(entries[1]["result"], "failed");
    assert_eq!(entries[1]["detail"], "interrupted");
    // each target's record comes before its entries, and a file's `started` before its entry.
    let types: Vec<_> = records(&log, "")
        .iter()
        .map(|record| record["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        types,
        ["start", "target", "started", "entry", "target", "entry"]
    );
}

#[test]
#[ignore = "requires a fresh root process for the hard-link inventory"]
fn inventory_after_a_fully_excluded_tree_has_changed_nothing() {
    let fixture = tempfile::tempdir().unwrap();
    let first = fixture.path().join("first");
    let tree = fixture.path().join("tree");
    let log = fixture.path().join("audit");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&tree).unwrap();
    fs::write(first.join("excluded"), b"keep").unwrap();
    fs::write(tree.join("payload"), b"untouched").unwrap();
    seam::set(Stage::Open, Some("tree"), |_| {
        raise(Signal::SIGINT).unwrap();
    });
    let cli = crate::cli::Cli::try_parse_from([
        "mudo",
        "-ry",
        "--json",
        "--exclude",
        "excluded",
        "--log",
        log.to_str().unwrap(),
        first.to_str().unwrap(),
        tree.to_str().unwrap(),
    ])
    .unwrap();
    crate::document::start(true);
    let code = crate::run::run_erase(&cli.paths, &cli, &super::tests::options());
    assert_eq!(code, ExitCode::from(crate::EXIT_NOT_CONFIRMED));
    assert_eq!(crate::log::finish(code), code);
    let doc: serde_json::Value = serde_json::from_str(&crate::document::rendered(code)).unwrap();
    assert_eq!(doc["targets"][1]["result"]["failed"], 1, "{doc}");
    assert_eq!(records(&log, "end")[0]["failed"], 1);
    assert_eq!(fs::read(first.join("excluded")).unwrap(), b"keep");
    assert_eq!(fs::read(tree.join("payload")).unwrap(), b"untouched");
}

#[test]
#[ignore = "the signal handler and json document need a fresh process"]
fn recovery_path_survives_an_interrupted_tree_in_json() {
    let fixture = tempfile::tempdir().unwrap();
    let tree = fixture.path().join("tree");
    let log = fixture.path().join("audit");
    fs::create_dir(&tree).unwrap();
    let file = tree.join("work");
    fs::write(&file, b"old version").unwrap();
    let save = file.clone();
    seam::set(Stage::BeforeVerify, None, move |_| {
        fs::write(save, b"new version").unwrap();
        raise(Signal::SIGINT).unwrap();
    });
    crate::document::start(true);
    let code = erase_with_log(&tree, &log, true);
    assert_eq!(code, ExitCode::from(crate::EXIT_INCOMPLETE));
    let doc: serde_json::Value = serde_json::from_str(&crate::document::rendered(code)).unwrap();
    let hidden = records(&log, "started")[0]["hidden"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(Path::new(&hidden).exists());
    assert_eq!(fs::read(file).unwrap(), b"new version");
    assert_eq!(doc["targets"][0]["result"]["failed"], 1);
    assert!(
        doc["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains(&hidden),
        "{doc}"
    );
}

#[test]
#[ignore = "requires a fresh root process for the hard-link inventory"]
fn changed_child_keeps_parents_and_stops_before_the_next_target() {
    let fixture = tempfile::tempdir().unwrap();
    let tree = fixture.path().join("tree");
    let log = fixture.path().join("log");
    let other = fixture.path().join("other");
    let file = tree.join("sub/data");
    fs::create_dir_all(tree.join("sub")).unwrap();
    fs::write(&file, b"before").unwrap();
    fs::write(&other, b"later").unwrap();
    let save = file.clone();
    seam::set(Stage::Open, Some("sub"), move |_| {
        fs::write(save, b"changed length").unwrap();
    });
    crate::document::start(true);
    let code = erase_paths_with_log(&[&tree, &other], &log, true);
    assert_eq!(
        crate::log::finish(code),
        ExitCode::from(crate::EXIT_INCOMPLETE)
    );
    let doc: serde_json::Value = serde_json::from_str(&crate::document::rendered(code)).unwrap();
    assert_eq!(doc["errors"].as_array().unwrap().len(), 1, "{doc}");
    assert_eq!(doc["errors"][0]["code"], "selection_changed");
    assert_eq!(doc["errors"][0]["path"], file.to_str().unwrap());
    assert_eq!(doc["targets"][0]["result"]["failed"], 1);
    assert_eq!(doc["targets"][0]["result"]["kept"], 2);
    assert!(doc["targets"][1]["result"].is_null());
    let entries = records(&log, "entry");
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["detail"], "selection_changed");
    for parent in &entries[1..] {
        assert_eq!(parent["detail"], "holds_failed");
        assert_eq!(parent["result"], "kept");
    }
    assert_eq!(fs::read(file).unwrap(), b"changed length");
    assert_eq!(fs::read(other).unwrap(), b"later");
}

/// runs the inventory seam tests, each in a fresh process, when this one runs as root.
#[test]
fn inventory_interrupts_in_fresh_processes() {
    if !crate::test_privileges::running_as_root() {
        return;
    }
    for name in [
        "interrupt_during_tree_inventory",
        "interrupt_after_tree_inventory",
        "interrupt_during_a_later_tree_inventory",
        "inventory_after_a_fully_excluded_tree_has_changed_nothing",
        "recovery_path_survives_an_interrupted_tree_in_json",
        "changed_child_keeps_parents_and_stops_before_the_next_target",
    ] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                &format!("erase::interrupt_seam_tests::{name}"),
            ])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{name}: {stdout}{stderr}");
        assert!(
            stdout.contains("1 passed; 0 failed"),
            "{name}: {stdout}{stderr}"
        );
    }
}

fn erase_with_log(path: &Path, log: &Path, recursive: bool) -> ExitCode {
    erase_paths_with_log(&[path], log, recursive)
}

fn erase_paths_with_log(paths: &[&Path], log: &Path, recursive: bool) -> ExitCode {
    let mut args = vec!["mudo", "-y", "--read-back", "--log", log.to_str().unwrap()];
    if crate::document::wanted() {
        args.push("--json");
    }
    args.extend(paths.iter().map(|path| path.to_str().unwrap()));
    if recursive {
        args.push("-r");
    }
    let cli = crate::cli::Cli::try_parse_from(args).unwrap();
    let opts = Options {
        read_back: cli.read_back,
        force: cli.yes,
        verbose: cli.verbose,
        quiet: cli.quiet,
        kill_holders: cli.kill_holders,
        allow_protected: cli.allow_protected,
    };
    let paths: Vec<_> = paths.iter().map(|path| path.to_path_buf()).collect();
    crate::run::run_erase(&paths, &cli, &opts)
}

/// the records of one type, or every record when `kind` is empty. the run is called here directly,
/// without `main`, so no `end` record is written.
fn records(log: &Path, kind: &str) -> Vec<serde_json::Value> {
    fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|record| kind.is_empty() || record["type"] == kind)
        .collect()
}

fn only_entry(log: &Path) -> serde_json::Value {
    let mut entries = records(log, "entry");
    assert_eq!(entries.len(), 1, "the log must contain exactly one entry");
    entries.remove(0)
}
