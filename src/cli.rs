//! command line definition. the doc comments on `Cli` are the `--help` text and the man page.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use clap::{Arg, ArgAction, Command, CommandFactory, FromArgMatches, Parser};

#[path = "cli/modes.rs"]
mod modes;

pub use modes::{Check, ColorWhen, CopyKind, FreeSpace};
use modes::{erase_only_in, erasing_in};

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
  the free space of a volume:            sudo mudo apt opt gop stop remove free-space /home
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
    /// wins over -y without an error. -n counted passes before 0.4: a number after it is now a path.
    #[arg(short = 'n', long, help_heading = "look first")]
    pub dry_run: bool,

    /// read each file back after writing; keep it if the bytes differ
    ///
    /// a match shows what the filesystem returns now, not that old copies are gone. linux drops the file's
    /// cache first. not for devices or free space.
    #[arg(long, help_heading = "how")]
    pub read_back: bool,

    /// record every erased object in FILE as json lines; FILE must not exist
    ///
    /// a start record, one target record per target with its verdict and copies, one entry per
    /// object (path, kind, size, result, overwritten, read_back, detail) and an end record with the
    /// exit code. no file contents. a record, not proof of erasure.
    #[arg(long, value_name = "FILE", help_heading = "how")]
    pub log: Option<PathBuf>,

    /// erase without the question; refusals still apply
    ///
    /// on windows it also answers the questions about lock holders and names removed at reboot.
    #[arg(short = 'y', long, help_heading = "safety")]
    pub yes: bool,

    /// same as -y
    #[arg(short = 'f', long, help_heading = "safety")]
    pub force: bool,

    /// allow protected paths, hard links under root and some device refusals; always warns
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

    /// the number right after `-n`, which counted passes before 0.4 and is now a path. a refusal of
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

/// an option of 0.3 that is gone. it is looked for before clap parses, so its message comes first,
/// even when the paths are missing too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removed {
    Passes,
    Zero,
    Verify,
    Explain,
    WipeFree,
}

impl Removed {
    /// the error line, without its `error:` label.
    pub fn what(self) -> &'static str {
        match self {
            Self::Passes => "--passes was removed in 0.4",
            Self::Zero => "--zero was removed in 0.4",
            Self::Verify => "--verify was renamed in 0.4",
            Self::Explain => {
                "--explain was removed in 0.4: every preview shows the verdict and copies"
            }
            Self::WipeFree => "--wipe-free was replaced in 0.4",
        }
    }

    pub fn note(self) -> Option<&'static str> {
        match self {
            Self::Passes => {
                Some("one pass of random data is written; more passes reach nothing it misses")
            }
            Self::Zero => Some("the final bytes are random"),
            Self::Verify | Self::Explain | Self::WipeFree => None,
        }
    }

    /// the option or command to use instead.
    pub fn help(self) -> Option<&'static str> {
        match self {
            Self::Verify => Some("--read-back"),
            Self::Explain => Some("sudo mudo apt opt gop stop remove -n -v <paths>"),
            Self::WipeFree => Some("sudo mudo apt opt gop stop remove free-space <dir>"),
            Self::Passes | Self::Zero => None,
        }
    }

    fn of(arg: &OsStr) -> Option<Self> {
        let arg = arg.to_str()?;
        let name = arg.split_once('=').map_or(arg, |(name, _)| name);
        match name {
            "--passes" => Some(Self::Passes),
            "--zero" => Some(Self::Zero),
            "--verify" => Some(Self::Verify),
            "--explain" => Some(Self::Explain),
            "--wipe-free" => Some(Self::WipeFree),
            _ => None,
        }
    }
}

/// the first removed option among the options, which end at `--`.
fn removed_in(args: &[OsString]) -> Option<Removed> {
    args.iter()
        .take_while(|arg| *arg != "--")
        .find_map(|arg| Removed::of(arg))
}

/// the argument after `-n`, or after a group of short flags that ends with it, when it is all
/// digits: `-n 3 file` meant three passes before 0.4.
fn number_after_n(args: &[OsString]) -> Option<PathBuf> {
    let options = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    args[..options].windows(2).find_map(|pair| {
        let flags = pair[0].to_str()?.strip_prefix('-')?;
        let number = pair[1].to_str()?;
        let is_group = !flags.starts_with('-') && flags.ends_with('n');
        let is_number = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
        (is_group && is_number).then(|| PathBuf::from(number))
    })
}

/// the note for an error caused by the number after `-n`.
pub const N_NOTE: &str = "-n now means --dry-run; --passes was removed in 0.4";

/// a value with no place, such as the directory in `free-space -n 3 <dir>`, where the number took
/// the place of the directory.
fn extra_value(err: &clap::Error) -> bool {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    err.kind() == ErrorKind::UnknownArgument
        && matches!(
            err.get(ContextKind::InvalidArg),
            Some(ContextValue::String(arg)) if !arg.starts_with('-')
        )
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
    /// an option that was removed or renamed in 0.4.
    Removed(Removed),
    /// an option of erasing paths given to `free-space`, as written.
    EraseOnly(String),
    /// an option that erases or records an erase given to `check`, as written.
    Erasing(String),
    /// the `vault` mode, reserved and not part of 0.4.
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
    if let Some(removed) = removed_in(options) {
        return Err(Stop::Removed(removed));
    }
    // a mode word counts only as the first word; after `--` or later it is a path.
    let word = options
        .first()
        .and_then(|first| MODE_WORDS.into_iter().find(|word| first == word));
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
        None => {}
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

/// the line for the reserved `vault` mode.
pub const VAULT: &str = "vault is planned and not part of 0.4";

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
    if raw.starts_with('/') {
        return Err(format!("{raw}: the pattern must be relative"));
    }
    let mut pattern = raw;
    while let Some(rest) = pattern.strip_prefix("./") {
        pattern = rest;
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
