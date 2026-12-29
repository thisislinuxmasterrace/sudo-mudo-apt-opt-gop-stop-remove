use super::*;
use std::process::Command;

fn complete(shell: &str, dir: &Path, args: &[&str], line: &str) -> Option<Vec<String>> {
    let output = Command::new(shell)
        .args(args)
        .arg(line)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .current_dir(dir)
        .output();
    let output = match output {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            eprintln!("skipping {shell} completion test: {err}");
            return None;
        }
        other => other.unwrap(),
    };
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{shell}: {line}: {output:?}"
    );
    Some(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|s| s.split('\t').next().unwrap().to_owned())
            .collect(),
    )
}

#[test]
fn fish_completes_only_the_current_prefix_and_mode() {
    let dir = tempfile::tempdir().unwrap();
    write_completions(Shell::Fish, dir.path()).unwrap();
    let args = [
        "--no-config",
        "-c",
        r#"source ./mudo.fish; complete -C "$argv[1]""#,
    ];
    for command in ["mudo", "sudo mudo"] {
        for (words, expected, present) in [
            ("ap", "apt", true),
            ("apt op", "opt", true),
            ("apt opt gop stop rem", "remove", true),
            ("apt opt gop stop remove ch", "check", true),
            ("apt opt gop stop remove --rea", "--read-back", true),
            ("apt opt gop stop remove check --fai", "--fail-on", true),
            ("apt opt gop stop remove free-space --dr", "--dry-run", true),
            ("apt bad gop stop remove --rea", "--read-back", false),
            ("apt opt gop stop remove check --rea", "--read-back", false),
            ("apt opt gop stop remove --fai", "--fail-on", false),
        ] {
            let line = format!("{command} {words}");
            let Some(items) = complete("fish", dir.path(), &args, &line) else {
                return;
            };
            assert_eq!(
                items.iter().any(|s| s == expected),
                present,
                "{line}: {items:?}"
            );
        }
    }
}

#[test]
fn bash_completes_the_erase_and_check_flags() {
    let dir = tempfile::tempdir().unwrap();
    write_completions(Shell::Bash, dir.path()).unwrap();
    let args = [
        "--noprofile",
        "--norc",
        "-c",
        r#"source ./mudo.bash
        read -r -a COMP_WORDS <<< "$1"
        COMP_CWORD=$(("${#COMP_WORDS[@]}" - 1))
        _mudo mudo "${COMP_WORDS[COMP_CWORD]}" "${COMP_WORDS[COMP_CWORD-1]}"
        printf '%s\n' "${COMPREPLY[@]}""#,
        "bash",
    ];
    for (suffix, expected) in [("--rea", "--read-back"), ("check --fai", "--fail-on")] {
        let line = format!("mudo apt opt gop stop remove {suffix}");
        let Some(items) = complete("bash", dir.path(), &args, &line) else {
            return;
        };
        assert_eq!(items, [expected], "{line}");
    }
}

#[cfg(unix)]
#[test]
fn zsh_completes_modes_and_paths_in_the_same_position() {
    let dir = tempfile::tempdir().unwrap();
    write_completions(Shell::Zsh, dir.path()).unwrap();
    fs::write(dir.path().join("sample.txt"), "").unwrap();
    let args = ["-dfc", include_str!("test_zsh.zsh"), "zsh"];
    for (suffix, expected) in [
        ("ch", "check"),
        ("--rea", "--read-back"),
        ("check --fai", "check --fail-on="),
        ("check --rea", "check --rea"),
        ("sam", "sample.txt"),
        ("one sam", "one sample.txt"),
    ] {
        let line = format!("{} {suffix}", cli::NAME);
        let Some(items) = complete("zsh", dir.path(), &args, &line) else {
            return;
        };
        assert_eq!(items, [format!("{} {expected}", cli::NAME)], "{line}");
    }
}
