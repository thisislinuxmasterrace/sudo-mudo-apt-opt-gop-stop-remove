use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use clap::FromArgMatches;

use super::{
    Cli, ColorWhen, CopyKind, HELP, Mode, N_NOTE, NAME, Removed, USAGE, command, erase_only_in,
    erasing_in, extra_value, joined_mode, number_after_n, parse_exclude, removed_in, with_note,
};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

/// the matches of the erase command for the arguments after the five words.
fn parse(list: &[&str]) -> Result<Cli, clap::Error> {
    let full = [&["mudo", "apt", "opt", "gop", "stop", "remove"], list].concat();
    let mut matches = command().try_get_matches_from(full)?;
    for name in super::PREFIX {
        matches = matches.remove_subcommand().unwrap().1;
        assert!(!name.is_empty());
    }
    Cli::from_arg_matches(&matches)
}

#[test]
fn removed_options_are_found_before_the_end_of_the_options() {
    assert_eq!(
        removed_in(&args(&["-r", "--passes", "3", "x"])),
        Some(Removed::Passes)
    );
    assert_eq!(
        removed_in(&args(&["--passes=3", "x"])),
        Some(Removed::Passes)
    );
    assert_eq!(removed_in(&args(&["--zero"])), Some(Removed::Zero));
    assert_eq!(removed_in(&args(&["x", "--verify"])), Some(Removed::Verify));
    assert_eq!(
        removed_in(&args(&["--wipe-free", "/home"])),
        Some(Removed::WipeFree)
    );
    // the first one is reported.
    assert_eq!(
        removed_in(&args(&["--zero", "--verify"])),
        Some(Removed::Zero)
    );
    // after `--` it is a path.
    assert_eq!(removed_in(&args(&["--", "--zero"])), None);
    assert_eq!(removed_in(&args(&["--read-back", "-n", "3"])), None);
    assert_eq!(removed_in(&args(&["--passesx"])), None);
}

#[test]
fn removed_options_have_the_migration_messages() {
    assert_eq!(Removed::Passes.what(), "--passes was removed in 0.5");
    assert_eq!(
        Removed::Passes.note(),
        Some("one pass of random data is written; more passes reach nothing it misses")
    );
    assert_eq!(Removed::Passes.help(), None);
    assert_eq!(Removed::Zero.what(), "--zero was removed in 0.5");
    assert_eq!(Removed::Zero.note(), Some("the final bytes are random"));
    assert_eq!(Removed::Verify.what(), "--verify was renamed in 0.5");
    assert_eq!(Removed::Verify.note(), None);
    assert_eq!(Removed::Verify.help(), Some("--read-back"));
    assert_eq!(Removed::WipeFree.what(), "--wipe-free was replaced in 0.5");
    assert_eq!(
        Removed::WipeFree.help(),
        Some("sudo mudo apt opt gop stop remove free-space <dir>")
    );
}

#[test]
fn a_number_after_n_is_remembered() {
    let three = Some(PathBuf::from("3"));
    assert_eq!(number_after_n(&args(&["-n", "3", "file"])), three);
    assert_eq!(number_after_n(&args(&["-fn", "3", "file"])), three);
    assert_eq!(number_after_n(&args(&["-r", "-n", "3"])), three);
    assert_eq!(
        number_after_n(&args(&["free-space", "-n", "3", "/home"])),
        three
    );
    assert_eq!(number_after_n(&args(&["-n", "file"])), None);
    assert_eq!(number_after_n(&args(&["-n", "3x"])), None);
    assert_eq!(number_after_n(&args(&["--dry-run", "3"])), None);
    assert_eq!(number_after_n(&args(&["-nr", "3"])), None);
    assert_eq!(number_after_n(&args(&["--", "-n", "3"])), None);
    assert_eq!(number_after_n(&args(&["-n"])), None);
}

#[test]
fn only_a_value_without_a_place_gets_the_note_for_n() {
    assert!(extra_value(
        &parse(&["free-space", "-n", "3", "/home"]).unwrap_err()
    ));
    assert!(!extra_value(
        &parse(&["free-space", "-n", "/home", "--no-such-flag"]).unwrap_err()
    ));
    assert!(!extra_value(&parse(&["--no-such-flag", "3"]).unwrap_err()));
    assert_eq!(
        with_note("error: x\n\nusage: y\n", N_NOTE),
        format!("error: x\n  note: {N_NOTE}\n\nusage: y\n")
    );
}

#[test]
fn free_space_is_a_mode_only_as_the_first_word() {
    let cli = parse(&["free-space", "-n", "-v", "/home"]).unwrap();
    let Some(Mode::FreeSpace(free_space)) = cli.mode else {
        panic!("free-space is not the mode");
    };
    assert_eq!(free_space.dir, PathBuf::from("/home"));
    assert!(free_space.dry_run && free_space.verbose && !free_space.yes);
    // after `--`, or written as a path, it is a file to erase.
    for list in [
        &["--", "free-space"][..],
        &["./free-space"],
        &["a", "free-space"],
    ] {
        let cli = parse(list).unwrap();
        assert!(cli.mode.is_none(), "{list:?}");
        assert!(!cli.paths.is_empty(), "{list:?}");
    }
    // free-space takes one directory and its own options only.
    assert!(parse(&["free-space"]).is_err());
    assert!(parse(&["free-space", "/a", "/b"]).is_err());
    assert!(parse(&["free-space", "--read-back", "/home"]).is_err());
    let log = parse(&["free-space", "-y", "--log", "l.jsonl", "/home"]).unwrap();
    let Some(Mode::FreeSpace(free_space)) = log.mode else {
        panic!("free-space is not the mode");
    };
    assert_eq!(free_space.log, Some(PathBuf::from("l.jsonl")));
}

#[test]
fn check_is_a_mode_with_its_own_options_and_kinds() {
    let cli = parse(&["check", "-q", "--exclude", "x/", ".env", "config"]).unwrap();
    let Some(Mode::Check(check)) = cli.mode else {
        panic!("check is not the mode");
    };
    assert_eq!(
        check.paths,
        [PathBuf::from(".env"), PathBuf::from("config")]
    );
    assert_eq!(check.exclude, ["x"]);
    assert!(check.quiet && !check.verbose);
    assert_eq!(
        check.fail_on,
        [
            CopyKind::Git,
            CopyKind::EditorBackup,
            CopyKind::Sync,
            CopyKind::Cloud,
            CopyKind::SharedBlocks,
            CopyKind::Trash,
            CopyKind::Thumbnail,
        ]
    );
    let named = parse(&["check", "--fail-on", "snapshots,editor_backup", "-r", "a"]).unwrap();
    let Some(Mode::Check(check)) = named.mode else {
        panic!("check is not the mode");
    };
    let codes: Vec<&str> = check.fail_on.iter().map(|kind| kind.code()).collect();
    assert_eq!(codes, ["snapshots", "editor_backup"]);
    assert!(check.recursive);
    // the list replaces the paths, and the kinds are the json names only.
    assert!(parse(&["check", "--files-from", "-"]).is_ok());
    assert!(parse(&["check"]).is_err());
    assert!(parse(&["check", "--fail-on", "trash,thumbnail", "a"]).is_ok());
    assert!(parse(&["check", "--fail-on", "unknown", "a"]).is_err());
    assert!(parse(&["check", "--fail-on", "editor-backup", "a"]).is_err());
    // written as a path or after `--`, it is a file to erase.
    for list in [&["--", "check"][..], &["./check"], &["a", "check"]] {
        let cli = parse(list).unwrap();
        assert!(cli.mode.is_none(), "{list:?}");
    }
}

#[test]
fn every_mode_takes_color() {
    let erase = parse(&["--color", "never", "a"]).unwrap();
    assert_eq!(erase.color, ColorWhen::Never);
    assert_eq!(parse(&["a"]).unwrap().color, ColorWhen::Auto);
    let Some(Mode::FreeSpace(free_space)) = parse(&["free-space", "--color=always", "/home"])
        .unwrap()
        .mode
    else {
        panic!("free-space is not the mode");
    };
    assert_eq!(free_space.color, ColorWhen::Always);
    let Some(Mode::Check(check)) = parse(&["check", "--color", "never", "a"]).unwrap().mode else {
        panic!("check is not the mode");
    };
    assert_eq!(check.color, ColorWhen::Never);
    assert!(parse(&["--color", "sometimes", "a"]).is_err());
}

#[test]
fn erasing_options_given_to_check_are_named() {
    let found = |list: &[&str]| erasing_in(&args(list));
    for (list, flag) in [
        (&["-y", "a"][..], "-y"),
        (&["-qf", "a"], "-f"),
        (&["--yes", "a"], "--yes"),
        (&["-n", "a"], "-n"),
        (&["--dry-run", "a"], "--dry-run"),
        (&["--log=l.jsonl", "a"], "--log"),
        (&["--read-back", "a"], "--read-back"),
        (
            &["--i-know-what-i-am-doing", "a"],
            "--i-know-what-i-am-doing",
        ),
        (&["--kill-holders", "a"], "--kill-holders"),
    ] {
        assert_eq!(found(list).as_deref(), Some(flag), "{list:?}");
    }
    for list in [
        &["-r", "-v", "-q", "-0", "--files-from", "-"][..],
        &["--exclude", "x", "--fail-on", "git", "--json", "a"],
        &["--", "-y"],
    ] {
        assert_eq!(found(list), None, "{list:?}");
    }
}

#[test]
fn a_mode_word_run_together_with_more_words_is_found() {
    for first in ["check x", "check ", "check\t-y", "free-space /", "vault x"] {
        assert!(joined_mode(OsStr::new(first)), "{first:?}");
    }
    for first in ["check", "checkx", "check-x", "./check x", "x check", ""] {
        assert!(!joined_mode(OsStr::new(first)), "{first:?}");
    }
}

#[test]
fn check_help_names_its_usage_and_hides_r() {
    let mut check = erase_command()
        .find_subcommand("check")
        .cloned()
        .expect("check is a mode");
    let help = check.render_help().to_string();
    assert!(
        help.contains("sudo mudo apt opt gop stop remove check [options] <path>..."),
        "{help}"
    );
    assert!(help.contains("--fail-on <KINDS>"), "{help}");
    assert!(help.contains("print help"), "{help}");
    assert!(!help.contains("--recursive"), "{help}");
    assert!(!help.contains("--yes"), "{help}");
}

#[test]
fn vault_is_a_reserved_mode() {
    let cli = parse(&["vault", "create", "--size", "1g"]).unwrap();
    assert!(matches!(cli.mode, Some(Mode::Vault { .. })));
}

#[test]
fn erase_options_given_to_free_space_are_named() {
    let found = |list: &[&str]| erase_only_in(&args(list));
    assert_eq!(
        found(&["--read-back", "/home"]).as_deref(),
        Some("--read-back")
    );
    assert_eq!(found(&["-yr", "/home"]).as_deref(), Some("-r"));
    assert_eq!(
        found(&["--exclude=x", "/home"]).as_deref(),
        Some("--exclude")
    );
    assert_eq!(found(&["-0", "/home"]).as_deref(), Some("-0"));
    assert_eq!(
        found(&["--i-know-what-i-am-doing", "/"]).as_deref(),
        Some("--i-know-what-i-am-doing")
    );
    assert_eq!(found(&["-n", "-v", "/home"]), None);
    assert_eq!(found(&["--", "-r"]), None);
}

#[test]
fn y_and_f_are_one_flag_and_n_is_the_dry_run() {
    let leaf = super::leaf();
    let arg = |id: &str| leaf.get_arguments().find(|arg| arg.get_id() == id);
    let help = |id: &str| arg(id).and_then(|arg| arg.get_help().map(ToString::to_string));
    assert_eq!(help("force").as_deref(), Some("same as -y"));
    let short = |id: &str| arg(id).and_then(clap::Arg::get_short);
    assert_eq!(short("yes"), Some('y'));
    assert_eq!(short("force"), Some('f'));
    assert_eq!(short("dry_run"), Some('n'));
    for gone in ["passes", "zero", "verify", "wipe_free"] {
        assert!(
            leaf.get_arguments().all(|arg| arg.get_id() != gone),
            "{gone} is still an option"
        );
    }
}

fn erase_command() -> clap::Command {
    command()
        .find_subcommand("apt")
        .and_then(|c| c.find_subcommand("opt"))
        .and_then(|c| c.find_subcommand("gop"))
        .and_then(|c| c.find_subcommand("stop"))
        .and_then(|c| c.find_subcommand("remove"))
        .cloned()
        .expect("the five words lead to the erase command")
}

#[test]
fn the_usage_help_and_version_use_the_program_name() {
    assert!(USAGE.starts_with(&format!("{NAME} ")));
    assert!(HELP.starts_with(&format!("{NAME} ")));
    assert_eq!(
        erase_command().render_version(),
        format!("{NAME} {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn files_from_long_help_points_to_nul_mode() {
    let help = erase_command()
        .get_arguments()
        .find(|arg| arg.get_id() == "files_from")
        .and_then(|arg| arg.get_long_help())
        .map(ToString::to_string)
        .expect("--files-from has a long help");
    assert!(
        help.contains("one `\\r` at the end of every line"),
        "{help}"
    );
    assert!(help.contains("need -0"), "{help}");
}

#[test]
fn free_space_help_names_its_usage_and_lowercase_help_flag() {
    let mut free_space = erase_command()
        .find_subcommand("free-space")
        .cloned()
        .expect("free-space is a mode");
    let help = free_space.render_help().to_string();
    assert!(
        help.contains("sudo mudo apt opt gop stop remove free-space [options] <dir>"),
        "{help}"
    );
    assert!(help.contains("print help"), "{help}");
    assert!(!help.contains("Print help"), "{help}");
}

#[test]
fn leading_dot_slash_and_trailing_slashes_are_removed() {
    assert_eq!(parse_exclude("build/"), Ok("build".to_owned()));
    assert_eq!(parse_exclude("build//"), Ok("build".to_owned()));
    assert_eq!(parse_exclude("./src/*.o"), Ok("src/*.o".to_owned()));
    assert_eq!(parse_exclude("././build/"), Ok("build".to_owned()));
}

#[test]
fn empty_dot_and_absolute_patterns_are_refused() {
    assert!(parse_exclude("").is_err());
    assert!(parse_exclude("./").is_err());
    assert!(parse_exclude(".").is_err());
    assert!(parse_exclude("/").is_err());
    assert!(parse_exclude("/tmp/x").is_err());
}

#[test]
fn windows_exclusions_accept_both_separators_and_keep_case() {
    for (raw, expected) in [
        (r"sub\keep.txt", "sub/keep.txt"),
        (r".\sub/Dir\*.TXT", "sub/Dir/*.TXT"),
        (r"./.\build\", "build"),
        (r"sub\dir/?.txt", "sub/dir/?.txt"),
    ] {
        assert_eq!(super::exclude_pattern(raw, true).unwrap(), expected);
    }
    for raw in [
        r"\root",
        r"/root",
        r"\\server\share\*",
        r"//server/share",
        r"\\?\C:\file",
        r"\\.\C:",
        r"c:\file",
        r"D:/file",
        r"C:file",
        r"C:",
        r".\C:\file",
        r".\\root",
        r".\",
    ] {
        assert!(super::exclude_pattern(raw, true).is_err(), "{raw}");
    }
}

#[test]
fn unix_exclusions_keep_backslashes_and_drive_like_names_literal() {
    for raw in [r"sub\keep.txt", r"\root", r"C:file", r"c:\file"] {
        assert_eq!(super::exclude_pattern(raw, false).unwrap(), raw);
    }
}

#[cfg(windows)]
#[test]
fn erase_and_check_parse_windows_exclusions_alike() {
    for raw in [r"sub\keep.txt", "sub/keep.txt"] {
        let cli = parse(&["-r", "--exclude", raw, "tree"]).unwrap();
        assert_eq!(cli.exclude, ["sub/keep.txt"]);
        let cli = parse(&["check", "--exclude", raw, "tree"]).unwrap();
        let Some(Mode::Check(check)) = cli.mode else {
            panic!("expected check");
        };
        assert_eq!(check.exclude, ["sub/keep.txt"]);
    }
    for raw in [r"\file", r"\\server\share", r"C:\file", "C:file"] {
        assert!(parse(&["-r", "--exclude", raw, "tree"]).is_err());
        assert!(parse(&["check", "--exclude", raw, "tree"]).is_err());
    }
}
