//! writes the man page or shell completions for the cli defined in `src/cli.rs`.
//!
//! cargo run --example gen_docs -- man <dir>
//! cargo run --example gen_docs -- completions <bash|zsh|fish|powershell> <dir>

#[allow(dead_code)]
#[path = "../src/cli.rs"]
mod cli;

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use clap_complete::Shell;
use clap_mangen::Man;

const BIN: &str = "mudo";

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();

    let outcome = match args.as_slice() {
        [cmd, dir] if cmd.to_str() == Some("man") => write_man(Path::new(dir)),
        [cmd, shell, dir] if cmd.to_str() == Some("completions") => match parse_shell(shell) {
            Some(shell) => write_completions(shell, Path::new(dir)),
            None => return usage(&format!("unknown shell `{}`", shell.to_string_lossy())),
        },
        _ => return usage("expected a subcommand: man or completions"),
    };

    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("gen_docs: {err}");
            ExitCode::FAILURE
        }
    }
}

fn usage(problem: &str) -> ExitCode {
    eprintln!("gen_docs: {problem}");
    eprintln!("usage: cargo run --example gen_docs -- man <dir>");
    eprintln!(
        "       cargo run --example gen_docs -- completions <bash|zsh|fish|powershell> <dir>"
    );
    ExitCode::from(2)
}

fn parse_shell(name: &OsStr) -> Option<Shell> {
    match name.to_str()? {
        "bash" => Some(Shell::Bash),
        "zsh" => Some(Shell::Zsh),
        "fish" => Some(Shell::Fish),
        "powershell" => Some(Shell::PowerShell),
        _ => None,
    }
}

fn create_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)
        .map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", dir.display())))
}

fn write_man(dir: &Path) -> io::Result<()> {
    create_dir(dir)?;
    let path = dir.join(format!("{BIN}.1"));
    fs::write(&path, render_man()?)?;
    println!("{}", path.display());
    Ok(())
}

fn render_man() -> io::Result<Vec<u8>> {
    let command = cli::leaf()
        .name(BIN)
        .bin_name(cli::NAME)
        .about("overwrite and remove files, erase free space or check for copies")
        .mut_args(|arg| arg.help_heading("erase options"));
    let man =
        Man::new(command.clone()).source(format!("{} {}", cli::NAME, env!("CARGO_PKG_VERSION")));
    let mut page = Vec::new();
    man.render_title(&mut page)?;
    man.render_name_section(&mut page)?;
    man.render_synopsis_section(&mut page)?;
    page.extend_from_slice(DESCRIPTION.as_bytes());
    man.render_options_section(&mut page)?;
    // only mudo(1) ships, so show the modes here instead of linking to separate pages.
    for (name, heading) in [
        ("free-space", "free-space options"),
        ("check", "check options"),
    ] {
        let mode = command
            .find_subcommand(name)
            .ok_or_else(|| io::Error::other(format!("missing mode {name}")))?;
        Man::new(mode.clone().mut_args(|arg| arg.help_heading(heading)))
            .render_options_section(&mut page)?;
    }
    page.extend_from_slice(REFERENCE.as_bytes());
    writeln!(
        page,
        r#".SH EXAMPLES
preview a directory erase with details.
.br
.B {0} \-n \-v \-r build/
.PP
check a file for copies.
.br
.B {0} check notes.txt
.PP
preview a free space wipe on the filesystem of the current directory.
.br
.B {0} free\-space \-n ."#,
        cli::NAME
    )?;
    man.render_version_section(&mut page)?;
    page.extend_from_slice(
        br#".SH "SEE ALSO"
.BR nvme (1),
.BR shred (1),
.BR cryptsetup (8),
.BR nwipe (8)
"#,
    );
    Ok(page)
}

const DESCRIPTION: &str = r#".SH DESCRIPTION
mudo overwrites regular files once with random data and removes them.
it removes a symbolic link to a file or directory without erasing its target.
on linux, naming a link under \fB/dev/disk/\fR to a block device selects the device itself.
before asking for confirmation, mudo shows a card with the targets, possible copies and limits of the overwrite.
use \fB\-n\fR to see the card without erasing anything.
to erase a linux block device, you must type its path at a terminal even with \fB\-y\fR or \fB\-f\fR.
.PP
use the full command shown above on every platform, even for help and version.
on windows 11 24h2 or later, keep uac on and use an elevated console.
to enable native sudo in inline mode, run \fBsudo config \-\-enable normal\fR there.
.PP
put the mode immediately after \fBremove\fR, before any options.
\fBfree\-space\fR fills the filesystem that holds the directory, then removes its temporary files.
\fBcheck\fR looks for possible copies without erasing anything.
a sync folder or cloud flag alone cannot tell you whether another copy exists.
shared blocks mean another file uses some of the same data.
to use a mode name or the reserved word \fBvault\fR as a file name, use a path such as \fB./check\fR or put it after \fB\-\-\fR.
for files and \fBcheck\fR, \fB\-\-files\-from \-\fR can supply all paths on standard input.
"#;

const REFERENCE: &str = r#".SH "EXIT STATUS"
.TP
.B 0
the command finished successfully.
for \fBcheck\fR, the selected checks finished and no finding matched \fB\-\-fail\-on\fR.
.TP
.B 1
mudo refused the run before erasing anything.
.TP
.B 2
invalid arguments or no terminal for a required question.
.TP
.B 3
you declined, gave no valid answer or interrupted the run before the first change.
.TP
.B 4
the run did not finish. some data may already be gone.
.TP
.B 5
\fBcheck\fR found a possible copy that counts under \fB\-\-fail\-on\fR.
this takes precedence over 6.
.TP
.B 6
\fBcheck\fR found no such copy, but could not read some entries or complete a selected check.
.TP
.B 130
a second interrupt stopped the erase immediately.
a partly overwritten file may remain under a hidden name.
.SH ENVIRONMENT
sudo may discard color variables.
\fB\-\-color always\fR and \fB\-\-color never\fR override them.
with \fB\-\-color auto\fR, the first matching color rule below wins.
.TP
.B NO_COLOR
any nonempty value turns color off.
.TP
.B FORCE_COLOR, CLICOLOR_FORCE
any nonempty value other than 0 turns color on, even in a pipe.
.TP
.B CLICOLOR
0 turns color off.
.TP
.B TERM
otherwise, mudo colors terminal output unless \fBTERM=dumb\fR.
\fBTERM=dumb\fR also disables animation and limits symbols to ascii.
.TP
.B LC_ALL, LC_CTYPE, LANG
on unix, the first nonempty value must name a utf\-8 locale for unicode symbols.
.TP
.B WT_SESSION
on windows, unicode symbols require a nonempty value.
.TP
.B SUDO_USER, SUDO_UID, SUDO_GID
on unix, sudo must supply the user name, user id and group id of the caller.
.TP
.B HOME, USERPROFILE
by default, mudo refuses to erase the entire home directory on unix or profile directory on windows.
it also protects the home of the user who ran sudo when it can find that directory.
.TP
.B SystemRoot, SystemDrive
on windows, mudo uses these paths to locate the system directory and the Users folder.
.TP
.B ProgramFiles, ProgramFiles(x86), ProgramW6432
these paths identify protected program folders on windows.
.SH LIMITATIONS
erasure is best effort.
ssds and copy\-on\-write filesystems can put new data in different blocks and keep the old bytes.
snapshots, backups and cloud services can keep earlier versions.
even a match with \fB\-\-read\-back\fR only shows what the filesystem returns now.
if \fBcheck\fR finds nothing, copies may still exist.
"#;

fn write_completions(shell: Shell, dir: &Path) -> io::Result<()> {
    create_dir(dir)?;
    if shell == Shell::Fish {
        return write_fish(dir);
    }
    let mut cmd = cli::command();
    let path = if shell == Shell::Zsh {
        let mut options = Vec::new();
        clap_complete::generate(shell, &mut cmd, BIN, &mut options);
        let options = String::from_utf8(options).map_err(io::Error::other)?;
        let script = zsh_modes(&options)
            .ok_or_else(|| io::Error::other("cannot find the zsh mode arguments"))?;
        let path = dir.join("_mudo");
        fs::write(&path, script)?;
        path
    } else {
        clap_complete::generate_to(shell, &mut cmd, BIN, dir)?
    };
    println!("{}", path.display());
    Ok(())
}

// clap puts the mode after the first path. both belong in the first position after "remove".
// keep the generated mode descriptions and flags, and complete further paths in file mode.
fn zsh_modes(script: &str) -> Option<String> {
    let (before, paths) = script.split_once("\n'::paths ")?;
    let (_, commands) = paths.split_once("\n\":: :")?;
    let (commands, rest) = commands.split_once('"')?;
    let (dispatch, after) = rest.split_once("\n        esac")?;
    if !commands.ends_with("_commands") || !dispatch.contains("case $line[2] in") {
        return None;
    }
    let dispatch = dispatch.replace("$line[2]", "$line[1]");
    Some(format!(
        "{before}\n\":: :{{ {commands}; _files }}\"{dispatch}\n(*) _files ;;\n        esac{after}"
    ))
}

fn write_fish(dir: &Path) -> io::Result<()> {
    // clap's fish generator stops below three subcommands; gate generated leaf options explicitly.
    let mut leaf = cli::leaf().name(BIN);
    let mut options = Vec::new();
    clap_complete::generate(Shell::Fish, &mut leaf, BIN, &mut options);
    let mut script = String::from(
        "function __fish_mudo_at\n\
    set -l words (commandline -opc)\n\
    if test \"$words[1]\" = sudo\n\
        set -e words[1]\n\
    end\n\
    set -e words[1]\n\
    set -l prefix apt opt gop stop remove\n\
    set -l needed $argv[1]\n\
    if test $needed -lt 5\n\
        test (count $words) -eq $needed; or return 1\n\
    else\n\
        test (count $words) -ge 5; or return 1\n\
    end\n\
    for i in 1 2 3 4 5\n\
        if test $i -gt $needed\n\
            break\n\
        end\n\
        test \"$words[$i]\" = \"$prefix[$i]\"; or return 1\n\
    end\n\
end\n\n",
    );
    for (index, word) in ["apt", "opt", "gop", "stop", "remove"].iter().enumerate() {
        script.push_str(&format!(
            "complete -c mudo -n '__fish_mudo_at {index}' -f -a {word}\n"
        ));
    }
    let options = String::from_utf8(options).map_err(io::Error::other)?;
    // clap's mode helper normally drops just the executable before parsing the remaining words.
    // it must also skip the required prefix, or it takes "apt" for the mode.
    let (helper, options) = options
        .split_once("    set -e cmd[1]\n")
        .ok_or_else(|| io::Error::other("cannot find the fish mode helper"))?;
    script.push_str(helper);
    script.push_str(
        r#"    if test "$cmd[1]" = sudo
        set -e cmd[1]
    end
    set -e cmd[1..6]
"#,
    );
    for line in options.lines() {
        if let Some(rest) = line.strip_prefix("complete -c mudo") {
            script.push_str(&format!("complete -c mudo -n '__fish_mudo_at 5'{rest}\n"));
        } else {
            script.push_str(line);
            script.push('\n');
        }
    }
    let path = dir.join("mudo.fish");
    fs::write(&path, script)?;
    println!("{}", path.display());
    Ok(())
}

#[cfg(test)]
#[path = "gen_docs/completion_tests.rs"]
mod completion_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use clap::FromArgMatches;

    fn page() -> String {
        String::from_utf8(render_man().unwrap())
            .unwrap()
            .replace(r"\-", "-")
    }

    #[test]
    fn each_mode_lists_its_own_flags_on_the_same_page() {
        let page = page();
        let command = cli::leaf();
        for (heading, mode) in [
            ("ERASE OPTIONS", &command),
            (
                "FREE-SPACE OPTIONS",
                command.find_subcommand("free-space").unwrap(),
            ),
            ("CHECK OPTIONS", command.find_subcommand("check").unwrap()),
        ] {
            let (_, rest) = page.split_once(&format!(".SH \"{heading}\"\n")).unwrap();
            let (options, _) = rest.split_once("\n.SH ").unwrap();
            for arg in mode.get_arguments().filter(|arg| !arg.is_hide_set()) {
                if let Some(flag) = arg.get_long() {
                    assert!(
                        options.contains(&format!(r"\fB--{flag}\fR")),
                        "{heading}: --{flag}"
                    );
                }
            }
        }
    }

    #[test]
    fn examples_use_the_full_command_and_erase_nothing() {
        let page = page();
        let (_, rest) = page.split_once(".SH EXAMPLES\n").unwrap();
        let (examples, _) = rest.split_once("\n.SH ").unwrap();
        let commands = examples.lines().filter_map(|line| line.strip_prefix(".B "));
        assert_eq!(commands.clone().count(), 3);
        for command in commands {
            let args = command.strip_prefix(cli::NAME).unwrap().split_whitespace();
            let matches = cli::leaf()
                .try_get_matches_from([BIN].into_iter().chain(args))
                .unwrap();
            let parsed = cli::Cli::from_arg_matches(&matches).unwrap();
            match parsed.mode {
                Some(cli::Mode::Check(_)) => {}
                Some(cli::Mode::FreeSpace(fill)) => assert!(fill.dry_run),
                Some(cli::Mode::Vault { .. }) => panic!("vault is reserved"),
                None => assert!(parsed.dry_run),
            }
        }
    }
}
