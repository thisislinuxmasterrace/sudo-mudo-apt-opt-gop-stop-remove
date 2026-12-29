//! command line definition. the doc comments on `Cli` are the `--help` text and the man page.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Arg, ArgAction, Command, CommandFactory, FromArgMatches, Parser};

#[path = "cli/modes.rs"]
mod modes;
#[path = "cli/removed.rs"]
mod removed;

pub use modes::{Check, ColorWhen, CopyKind, FreeSpace};
use modes::{erase_only_in, erasing_in, joined_mode, misplaced_mode};
pub use removed::Removed;
use removed::{extra_value, number_after_n, removed_in};

/// the note for an error caused by the number after `-n`.
pub const N_NOTE: &str = "-n now means --dry-run; --passes was removed in 0.5";

/// the program's name in `--version`, the man page and the prefix of every diagnostic.
pub const NAME: &str = "sudo mudo apt opt gop stop remove";
/// exit code for bad usage found before any change. clap uses the same code for its errors; it is
/// defined here because the parser exits with it, and `main` lists it with the other codes.
pub const EXIT_USAGE: u8 = 2;
const PREFIX: [&str; 5] = ["apt", "opt", "gop", "stop", "remove"];
const USAGE: &str = "sudo mudo apt opt gop stop remove [options] <path>...
       sudo mudo apt opt gop stop remove free-space [options] <dir>
       sudo mudo apt opt gop stop remove check [options] <path>...";
const FREE_SPACE_USAGE: &str = "sudo mudo apt opt gop stop remove free-space [options] <dir>";
const CHECK_USAGE: &str = "sudo mudo apt opt gop stop remove check [options] <path>...";
/// the words that select a mode when they come first after `remove`.
const MODE_WORDS: [&str; 3] = ["check", "free-space", "vault"];
pub const HELP: &str = "sudo mudo apt opt gop stop remove --help";
pub const FREE_SPACE_HELP: &str = "sudo mudo apt opt gop stop remove free-space --help";
pub const CHECK_HELP: &str = "sudo mudo apt opt gop stop remove check --help";
const TEMPLATE: &str = "{about}\n\nusage: {usage}\n\n{all-args}{after-help}";

const EXAMPLES: &str = "\
examples:
  erase a file, after a question:        sudo mudo apt opt gop stop remove venom.exe
  look first, change nothing:            sudo mudo apt opt gop stop remove --dry-run -r build/
  look first, with the details:          sudo mudo apt opt gop stop remove -n -v venom.exe
  a tree, keeping some entries:          sudo mudo apt opt gop stop remove -r --exclude .git build/
  paths from find, in a script:          find . -name '*.tmp' -print0 | sudo mudo apt opt gop stop remove -y -0 --files-from -
  with a record of what was erased:      sudo mudo apt opt gop stop remove -r --log erase.jsonl build/
  preview unused space, keep files:      sudo mudo apt opt gop stop remove free-space -n .
  copies of secrets, erasing nothing:    sudo mudo apt opt gop stop remove check .env config/

a path named like a mode needs ./ (./check) or --.

exit codes: 0 done, 1 refused before erasing, 2 bad arguments, 3 declined, 4 not finished, 5 check found copies, 6 check could not look everywhere, 130 second ctrl+c.";

/// when you really want to nuke the shit out of some files
#[derive(Debug, Parser)]
#[command(
    version,
    about,
    after_help = EXAMPLES,
    override_usage = USAGE,
    help_template = TEMPLATE,
    subcommand_help_heading = "modes",
    subcommand_value_name = "MODE",
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true
)]
pub struct Cli {
    /// files to erase; directories need -r. a linux block device is experimental
    ///
    /// put a mode before all flags. to erase a file named check, free-space or vault, use
    /// an explicit path such as `./check` or put `--` before the paths.
    #[arg(
        help_heading = "what to erase",
        required_unless_present_any = ["files_from"]
    )]
    pub paths: Vec<PathBuf>,

    /// erase directories and everything in them
    #[arg(short, long, help_heading = "what to erase")]
    pub recursive: bool,

    /// with -r: keep entries matching GLOB; repeatable
    ///
    /// `*` and `?` match within one name and are always wildcards. a pattern without `/` matches a name at
    /// any depth; a pattern with `/` matches the path from the command-line argument (`src/*.o` skips
    /// `build/src/x.o` for `build`). a trailing `/` is ignored. command-line arguments are never excluded.
    /// matching is case sensitive. on windows, `\` also separates path components.
    /// directories that hold excluded entries are kept, and the run still succeeds.
    #[arg(
        long = "exclude",
        value_name = "GLOB",
        help_heading = "what to erase",
        value_parser = parse_exclude,
        requires = "recursive"
    )]
    pub exclude: Vec<String>,

    /// read more paths from FILE, one per line; `-` reads stdin
    ///
    /// spaces are part of the path, empty lines are skipped, and one `\r` at the end of every line is dropped, the last one included. names that end in `\r` or contain a newline need -0.
    #[arg(long, value_name = "FILE", help_heading = "what to erase")]
    pub files_from: Option<PathBuf>,

    /// with --files-from: paths end with a nul byte, as `find -print0` writes them
    #[arg(
        short = '0',
        long,
        help_heading = "what to erase",
        requires = "files_from"
    )]
    pub null: bool,

    /// show the same screen as the question; change nothing
    ///
    /// wins over -y without an error. -n counted passes before 0.5: a number after it is now a path.
    #[arg(short = 'n', long, help_heading = "look first")]
    pub dry_run: bool,

    /// read each file back after writing; keep it if the bytes differ
    ///
    /// a match shows what the filesystem returns now, not that old copies are gone. linux asks the
    /// kernel to drop the file's cached pages first. the kernel may ignore this request. on macos and
    /// windows the bytes most likely come from the cache. not for devices or free space.
    #[arg(long, help_heading = "how")]
    pub read_back: bool,

    /// record every erased object in FILE as json lines; FILE must not exist
    ///
    /// records the targets, verdicts, copies, actions and exit code. on linux and macos,
    /// a started record gives the name mudo moves the file to before overwriting it.
    /// the log includes sensitive paths but no file contents. it cannot prove erasure.
    #[arg(long, value_name = "FILE", help_heading = "how")]
    pub log: Option<PathBuf>,

    /// skip confirmation except for the device path
    ///
    /// refusals still apply. on windows, -y never schedules deletion at reboot. with
    /// --kill-holders it closes the listed programs without asking.
    #[arg(short = 'y', long, help_heading = "safety")]
    pub yes: bool,

    /// same as -y
    #[arg(short = 'f', long, help_heading = "safety")]
    pub force: bool,

    /// allow protected paths, hard links when running as root and some device refusals; always warns
    #[arg(long = "i-know-what-i-am-doing", help_heading = "safety")]
    pub allow_protected: bool,

    /// windows: close the programs that hold a locked file
    #[arg(long, help_heading = "safety")]
    pub kill_holders: bool,

    /// show every finding, the facts and commands behind it; name each entry as it is erased
    ///
    /// the same details `?` shows at the question: every target, every copy with its commands, the
    /// facts of each volume, what reaches the old blocks and everything that was not checked.
    /// read-only git, snapshot, disk and volume tools may run; suggested commands are printed,
    /// never run.
    #[arg(short, long, help_heading = "output")]
    pub verbose: bool,

    /// no progress or summary, and no card with -y; errors, copies left and what was not checked still print
    #[arg(short, long, help_heading = "output")]
    pub quiet: bool,

    /// print one json document on stdout, also for errors; same exit codes
    ///
    /// one line for every outcome but --help and exit code 130. stderr keeps the question and its
    /// screen when one is asked; with -y or -n it gets the errors only.
    #[arg(long, help_heading = "output")]
    pub json: bool,

    /// auto, always or never
    ///
    /// wins over NO_COLOR, FORCE_COLOR, CLICOLOR and CLICOLOR_FORCE, which sudo drops unless its
    /// env_keep keeps them. always colors a pipe too, with ascii glyphs and no wrapping.
    #[arg(
        long,
        value_name = "WHEN",
        default_value = "auto",
        hide_default_value = true,
        hide_possible_values = true,
        help_heading = "output"
    )]
    pub color: ColorWhen,

    /// the number right after `-n`, which counted passes before 0.5 and is now a path. a refusal of
    /// that path as missing says why.
    #[arg(skip)]
    pub number_after_n: Option<PathBuf>,

    /// a mode other than erasing paths, named by the first word after `remove`.
    #[command(subcommand)]
    pub mode: Option<Mode>,

    /// the directory of a `free-space` run; its flags are copied into the fields above.
    #[arg(skip)]
    pub free_space: Option<PathBuf>,

    /// the kinds a `check` run fails on; its paths and flags are copied into the fields above.
    #[arg(skip)]
    pub check: Option<Vec<CopyKind>>,

    /// the mode word, when a file of that name exists in the current directory.
    #[arg(skip)]
    pub shadowed_word: Option<&'static str>,
}

#[derive(Debug, clap::Subcommand)]
pub enum Mode {
    /// erase the free space of the filesystem that holds DIR. the volume is full while it runs
    #[command(name = "free-space", override_usage = FREE_SPACE_USAGE, help_template = TEMPLATE)]
    FreeSpace(FreeSpace),
    /// report the copies of known kinds of each path; erase nothing. exit 5 when one counts
    #[command(override_usage = CHECK_USAGE, help_template = TEMPLATE)]
    Check(Check),
    /// planned: an encrypted folder whose key can be destroyed
    #[command(disable_help_flag = true)]
    Vault {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<OsString>,
    },
}

/// the options command with help and version described like the other flags; clap's own are capitalized
/// and sit apart from every heading.
pub fn leaf() -> Command {
    with_version_flag(with_help_flag(Cli::command()))
        .mut_subcommand("free-space", with_help_flag)
        .mut_subcommand("check", with_help_flag)
        .disable_help_subcommand(true)
}

fn with_help_flag(command: Command) -> Command {
    command.disable_help_flag(true).arg(
        Arg::new("help")
            .short('h')
            .long("help")
            .action(ArgAction::Help)
            .help("print help (--help shows more)")
            .help_heading("output"),
    )
}

fn with_version_flag(command: Command) -> Command {
    command.disable_version_flag(true).arg(
        Arg::new("version")
            .short('V')
            .long("version")
            .action(ArgAction::Version)
            .help("print the version")
            .help_heading("output"),
    )
}

/// builds the complete command tree for parsing and completion generation.
pub fn command() -> Command {
    let mut child = leaf().name("remove").display_name(NAME);
    for name in ["stop", "gop", "opt", "apt", "mudo"] {
        child = Command::new(name)
            .disable_help_flag(true)
            .disable_help_subcommand(true)
            .subcommand_required(true)
            .subcommand(child);
    }
    child
}

/// why the arguments give no run. the caller prints it, so this file needs nothing but clap and is
/// shared with the documentation generator.
pub enum Stop {
    /// the five words are missing or out of order.
    WrongWords,
    /// an option that was removed or renamed in 0.5.
    Removed(Removed),
    /// an option of erasing paths given to `free-space`, as written.
    EraseOnly(String),
    /// an option that erases or records an erase given to `check`, as written.
    Erasing(String),
    /// a first word that is a mode word followed by more words in the same argument, as written.
    JoinedMode(String),
    MisplacedMode(&'static str),
    /// a `--files-from` file given to `check`: only stdin is read.
    CheckListFile,
    /// the `vault` mode, reserved and not part of 0.5.
    Vault,
    /// clap's own answer: an argument error, help or version. `n_note` is set when the error is a
    /// conflict with the paths and one of them is the number after `-n`. `help` is the help
    /// command of the mode the error is in.
    Clap {
        err: clap::Error,
        n_note: bool,
        help: &'static str,
    },
}

pub fn parse() -> Result<Cli, Stop> {
    // the five words are checked here, so a wrong one gets a plain answer instead of clap's errors
    // about the nested subcommands they are built from.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() < PREFIX.len() || args.iter().zip(PREFIX).any(|(word, want)| word != want) {
        return Err(Stop::WrongWords);
    }
    let options = &args[PREFIX.len()..];
    // a mode precedes all flags. after `--` it is a path.
    let word = options
        .first()
        .and_then(|first| MODE_WORDS.into_iter().find(|word| first == word));
    if let Some(removed) = removed_in(options) {
        // `--verify` became `--read-back`, which `check` refuses as well.
        if word == Some("check") && matches!(removed, Removed::Verify) {
            return Err(Stop::Erasing("--verify".to_owned()));
        }
        return Err(Stop::Removed(removed));
    }
    if let Some(first) = options.first()
        && joined_mode(first)
    {
        return Err(Stop::JoinedMode(first.to_string_lossy().into_owned()));
    }
    if word == Some("free-space")
        && let Some(flag) = erase_only_in(&options[1..])
    {
        return Err(Stop::EraseOnly(flag));
    }
    if word == Some("check")
        && let Some(flag) = erasing_in(&options[1..])
    {
        return Err(Stop::Erasing(flag));
    }
    let after_n = number_after_n(options);
    let help = match word {
        Some("check") => CHECK_HELP,
        Some("free-space") => FREE_SPACE_HELP,
        _ => HELP,
    };
    let mut matches = command().try_get_matches().map_err(|err| {
        let n_note = after_n.is_some() && extra_value(&err);
        Stop::Clap { err, n_note, help }
    })?;
    for name in PREFIX {
        matches = matches
            .remove_subcommand()
            .filter(|(found, _)| found == name)
            .map(|(_, matches)| matches)
            .unwrap_or_else(|| unreachable!("required command was validated by clap"));
    }
    let mut cli = Cli::from_arg_matches(&matches).map_err(|err| Stop::Clap {
        err,
        n_note: false,
        help,
    })?;
    match cli.mode.take() {
        Some(Mode::Vault { .. }) => return Err(Stop::Vault),
        Some(Mode::FreeSpace(free_space)) => {
            cli.free_space = Some(free_space.dir);
            cli.dry_run = free_space.dry_run;
            cli.log = free_space.log;
            cli.yes = free_space.yes;
            cli.force = free_space.force;
            cli.verbose = free_space.verbose;
            cli.quiet = free_space.quiet;
            cli.json = free_space.json;
            cli.color = free_space.color;
        }
        Some(Mode::Check(check)) => {
            if check
                .files_from
                .as_ref()
                .is_some_and(|list| list.as_os_str() != "-")
            {
                return Err(Stop::CheckListFile);
            }
            cli.paths = check.paths;
            cli.recursive = true;
            cli.exclude = check.exclude;
            cli.files_from = check.files_from;
            cli.null = check.null;
            cli.verbose = check.verbose;
            cli.quiet = check.quiet;
            cli.json = check.json;
            cli.color = check.color;
            cli.check = Some(check.fail_on);
        }
        None => {
            if let Some(word) = misplaced_mode(options) {
                return Err(Stop::MisplacedMode(word));
            }
        }
    }
    cli.yes |= cli.force;
    cli.number_after_n = after_n;
    // one lstat: a file named like the mode word was perhaps meant to be erased.
    cli.shadowed_word = word.filter(|word| std::fs::symlink_metadata(word).is_ok());
    Ok(cli)
}

/// the note for a mode word that is also the name of a file here.
pub fn shadowed_note(word: &str) -> String {
    format!("./{word} exists; to erase that file, write ./{word}")
}

/// the line for an option of erasing paths given to `free-space`.
pub fn erase_only_text(flag: &str) -> String {
    format!("{flag} works only when erasing files")
}

/// the line for an option that erases given to `check`.
pub fn erasing_text(flag: &str) -> String {
    format!("{flag} does not work with check, which erases nothing")
}

/// the line for a mode word run together with more words in one argument.
pub fn joined_mode_text(first: &str) -> String {
    format!("'{first}' is one argument: a mode word must be an argument of its own")
}

/// the note for a path named like a mode word followed by more words.
pub const JOINED_MODE_NOTE: &str = "a path named like this is written with ./ or after --";

/// the line for a `--files-from` file given to `check`.
pub const CHECK_LIST_FILE: &str = "check reads --files-from only from stdin (--files-from -)";

/// why `check` reads no list file: it runs as root, and the lines it cannot find are printed.
pub const CHECK_LIST_FILE_NOTE: &str =
    "a list file would be read with root rights, and lines that are no paths are printed";

/// the line for the reserved `vault` mode.
pub const VAULT: &str = "vault is planned and not part of 0.5";
pub const VAULT_HELP: &str =
    "encrypt files before the first save. see docs/keeping-secrets.md for options";

/// the line for a wrong or missing word.
pub const WRONG_WORDS: &str = "all five words are required, in this order";

/// a clap error in the lowercase style of the other messages, pointing at the mode's own `help`.
pub fn usage_text(err: &clap::Error, help: &str) -> String {
    err.render()
        .to_string()
        .replace("Usage:", "usage:")
        .replace(
            "For more information, try '--help'.",
            &format!("help: `{help}`"),
        )
}

/// the text with a note under its first line, the error line.
pub fn with_note(text: &str, note: &str) -> String {
    match text.split_once('\n') {
        Some((first, rest)) => format!("{first}\n  note: {note}\n{rest}"),
        None => format!("{text}\n  note: {note}\n"),
    }
}

/// the first line of a clap error, without its `error: ` label.
pub fn usage_message(text: &str) -> &str {
    let first = text.lines().next().unwrap_or_default();
    first.strip_prefix("error: ").unwrap_or(first)
}

/// removes a leading `./` and trailing `/` from an `--exclude` pattern, and refuses what cannot match.
fn parse_exclude(raw: &str) -> Result<String, String> {
    exclude_pattern(raw, cfg!(windows))
}

fn exclude_pattern(raw: &str, windows: bool) -> Result<String, String> {
    // the walk compares relative paths with '/' between their components on every platform.
    let converted;
    let pattern = if windows {
        converted = raw.replace('\\', "/");
        converted.as_str()
    } else {
        raw
    };
    let pattern = pattern.trim_start_matches("./");
    if raw.starts_with('/')
        || windows
            && (pattern.starts_with('/')
                || matches!(pattern.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic()))
    {
        return Err(format!("{raw}: the pattern must be relative"));
    }
    let pattern = pattern.trim_end_matches('/');
    if pattern.is_empty() || pattern == "." {
        return Err(format!("{raw}: the pattern is empty"));
    }
    Ok(pattern.to_owned())
}

#[cfg(test)]
#[path = "cli/tests.rs"]
mod tests;
