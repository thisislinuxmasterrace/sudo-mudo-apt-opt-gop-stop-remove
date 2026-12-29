//! the json document of an erase whose read-back fails. the document is one per process, so each
//! case runs in a fresh process of its own.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::ExitCode;

use clap::Parser;

use super::Options;
use super::at::seam::{self, Stage};

/// another writer flips the first byte of the hidden file after the pass, so its read-back differs.
fn spoil_the_read_back(parent: &Path) {
    let parent = parent.to_path_buf();
    seam::set(Stage::BeforeVerify, None, move |hidden| {
        let hidden = parent.join(std::ffi::OsStr::from_bytes(hidden.to_bytes()));
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(hidden)
            .unwrap();
        let mut first = [0u8];
        file.read_exact(&mut first).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(&[!first[0]]).unwrap();
    });
}

fn erase_with_json(path: &Path, recursive: bool) -> serde_json::Value {
    let mut args = vec!["mudo", "-y", "--read-back", "--json"];
    if recursive {
        args.push("-r");
    }
    args.push(path.to_str().unwrap());
    let cli = crate::cli::Cli::try_parse_from(args).unwrap();
    let opts = Options {
        read_back: cli.read_back,
        force: cli.yes,
        verbose: cli.verbose,
        quiet: cli.quiet,
        kill_holders: cli.kill_holders,
        allow_protected: cli.allow_protected,
    };
    crate::document::start(true);
    let code = crate::run::run_erase(&[path.to_path_buf()], &cli, &opts);
    assert_eq!(code, ExitCode::from(crate::EXIT_INCOMPLETE));
    serde_json::from_str(&crate::document::rendered(code)).unwrap()
}

#[test]
#[ignore = "the json document is global, so this runs in a fresh process"]
fn a_named_file_whose_read_back_differs_counts_as_a_mismatch() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("payload");
    fs::write(&path, b"read-back fixture").unwrap();
    spoil_the_read_back(fixture.path());

    let document = erase_with_json(&path, false);

    let result = &document["targets"][0]["result"];
    assert_eq!(result["erased"], 0, "{document}");
    assert_eq!(result["failed"], 1, "{document}");
    assert_eq!(
        result["read_back"],
        serde_json::json!({"match": 0, "mismatch": 1, "cache_dropped": crate::verify::REQUESTS_CACHE_DROP}),
        "{document}"
    );
    let errors = document["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{document}");
    assert_eq!(errors[0]["code"], "read_back_mismatch", "{document}");
    assert_eq!(errors[0]["path"], path.to_str().unwrap(), "{document}");
    // the file is kept with what the other writer left in it.
    assert!(path.exists());
}

#[test]
#[ignore = "the json document is global, so this runs in a fresh process"]
fn an_entry_whose_read_back_differs_counts_as_a_mismatch() {
    let fixture = tempfile::tempdir().unwrap();
    let tree = fixture.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("payload"), b"read-back fixture").unwrap();
    spoil_the_read_back(&tree);

    let document = erase_with_json(&tree, true);

    let result = &document["targets"][0]["result"];
    // the file failed; the directory that still holds it is kept.
    assert_eq!(result["failed"], 1, "{document}");
    assert_eq!(result["kept"], 1, "{document}");
    assert_eq!(
        result["read_back"],
        serde_json::json!({"match": 0, "mismatch": 1, "cache_dropped": crate::verify::REQUESTS_CACHE_DROP}),
        "{document}"
    );
    let errors = document["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{document}");
    assert_eq!(errors[0]["code"], "read_back_mismatch", "{document}");
}

#[test]
#[ignore = "the json document is global, so this runs in a fresh process"]
fn a_read_error_keeps_its_code_after_the_original_name_is_restored() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("payload");
    fs::write(&path, b"read-back fixture").unwrap();
    let document =
        crate::fault::with_failure("read", 1, libc::EIO, || erase_with_json(&path, false));
    assert_eq!(
        document["errors"][0]["code"], "read_back_failed",
        "{document}"
    );
    assert!(path.exists());
}

#[test]
#[ignore = "the json document is global, so this runs in a fresh process"]
fn a_failed_unlink_counts_no_match_even_after_a_successful_read() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("payload");
    fs::write(&path, b"read-back fixture").unwrap();
    let document =
        crate::fault::with_failure("unlinkat", 1, libc::EIO, || erase_with_json(&path, false));
    let result = &document["targets"][0]["result"];
    assert_eq!(result["failed"], 1, "{document}");
    assert_eq!(
        result["read_back"],
        serde_json::json!({"match": 0, "mismatch": 0, "cache_dropped": false}),
        "{document}"
    );
    assert!(path.exists());
}

/// runs the cases above, each in a fresh process.
#[test]
fn read_back_documents_in_fresh_processes() {
    for name in [
        "a_named_file_whose_read_back_differs_counts_as_a_mismatch",
        "an_entry_whose_read_back_differs_counts_as_a_mismatch",
        "a_read_error_keeps_its_code_after_the_original_name_is_restored",
        "a_failed_unlink_counts_no_match_even_after_a_successful_read",
    ] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                &format!("erase::document_tests::{name}"),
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
