//! command line definition. the doc comments on `Cli` are the `--help` text and the man page.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use clap::{Arg, ArgAction, Command, CommandFactory, FromArgMatches, Parser};

/// the program's name in `--version`, the man page and the prefix of every diagnostic.
pub const NAME: &str = "sudo mudo apt opt gop stop remove";
/// exit code for bad usage found before any change. clap uses the same code for its errors; it is
/// defined here because the parser exits with it, and `main` lists it with the other codes.
pub const EXIT_USAGE: u8 = 2;
const PREFIX: [&str; 5] = ["apt", "opt", "gop", "stop", "remove"];
const USAGE: &str = "sudo mudo apt opt gop stop remove [options] [paths]...";
pub const HELP: &str = "sudo mudo apt opt gop stop remove --help";
const TEMPLATE: &str = "{about}\n\nusage: {usage}\n\n{all-args}{after-help}";

const EXAMPLES: &str = "\
examples:
  erase a file, after a question:        sudo mudo apt opt gop stop remove venom.exe
  look first, change nothing:            sudo mudo apt opt gop stop remove --dry-run -r build/
  look first, with the details:          sudo mudo apt opt gop stop remove -n -v venom.exe
  a tree, keeping some entries:          sudo mudo apt opt gop stop remove -r --exclude .git build/
  paths from find, in a script:          find . -name '*.tmp' -print0 | sudo mudo apt opt gop stop remove -y -0 --files-from -
  with a record of what was erased:      sudo mudo apt opt gop stop remove -r --log erase.jsonl build/
  the free space of a volume:            sudo mudo apt opt gop stop remove --wipe-free /home

exit codes: 0 done, 1 refused before erasing, 2 bad arguments, 3 declined, 4 not finished, 130 second ctrl+c.";

/// when you really want to nuke the shit out of some files
#[derive(Debug, Parser)]
#[command(
    version,
    about,
    after_help = EXAMPLES,
    override_usage = USAGE,
    help_template = TEMPLATE
)]
pub struct Cli {
    /// files to erase; directories need -r. a linux block device is experimental
    #[arg(
        help_heading = "what to erase",
        required_unless_present_any = ["wipe_free", "files_from"],
        conflicts_with = "wipe_free"
    )]
    pub paths: Vec<PathBuf>,

    /// erase directories and their contents
    #[arg(short, long, help_heading = "what to erase")]
    pub recursive: bool,

    /// skip matching entries inside trees given with -r; may be repeated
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
        requires = "recursive",
        conflicts_with = "wipe_free"
    )]
    pub exclude: Vec<String>,

    /// read more paths from FILE, one per line; `-` reads stdin
    ///
    /// spaces are part of the path, empty lines are skipped, and one `\r` at the end of every line is dropped, the last one included. names that end in `\r` or contain a newline need -0.
    #[arg(
        long,
        value_name = "FILE",
        help_heading = "what to erase",
        conflicts_with = "wipe_free"
    )]
    pub files_from: Option<PathBuf>,

    /// with --files-from: paths are separated by nul bytes, as `find -print0` writes them
    #[arg(
        short = '0',
        long,
        help_heading = "what to erase",
        requires = "files_from"
    )]
    pub null: bool,

    /// erase the free space of the filesystem that holds DIR instead of files
    #[arg(long, value_name = "DIR", help_heading = "what to erase")]
    pub wipe_free: Option<PathBuf>,

    /// show the same screen as the question; change nothing
    ///
    /// wins over -y without an error. -n counted passes before 0.4: a number after it is now a path.
    #[arg(short = 'n', long, help_heading = "look first")]
    pub dry_run: bool,

    /// read each file back after writing; keep it if the bytes differ
    ///
    /// a match shows what the filesystem returns now, not that old copies are gone. linux drops the file's
    /// cache first. not for devices or --wipe-free.
    #[arg(long, help_heading = "how", conflicts_with = "wipe_free")]
    pub read_back: bool,

    /// record every erased object in FILE as json lines; FILE must not exist
    ///
    /// a start record, one target record per target with its verdict and copies, one entry per
    /// object (path, kind, size, result, overwritten, read_back, detail) and an end record with the
    /// exit code. no file contents. a record, not proof of erasure.
    #[arg(
        long,
        value_name = "FILE",
        help_heading = "how",
        conflicts_with = "wipe_free"
    )]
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
    /// facts of each volume, what reaches the old blocks and everything that was not checked. with
    /// --wipe-free and -n, what the free-space fill can and cannot reach. read-only git, snapshot,
    /// disk and volume tools may run; suggested commands are printed, never run.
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

    /// the number right after `-n`, which counted passes before 0.4 and is now a path. a refusal of
    /// that path as missing says why.
    #[arg(skip)]
    pub number_after_n: Option<PathBuf>,
}

/// an option of 0.3 that is gone. it is looked for before clap parses, so its message comes first,
/// even when the paths are missing too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removed {
    Passes,
    Zero,
    Verify,
    Explain,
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
        }
    }

    pub fn note(self) -> Option<&'static str> {
        match self {
            Self::Passes => {
                Some("one pass of random data is written; more passes reach nothing it misses")
            }
            Self::Zero => Some("the final bytes are random"),
            Self::Verify | Self::Explain => None,
        }
    }

    /// the option or command to use instead.
    pub fn help(self) -> Option<&'static str> {
        match self {
            Self::Verify => Some("--read-back"),
            Self::Explain => Some("sudo mudo apt opt gop stop remove -n -v <paths>"),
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

/// a conflict with the paths, such as `--wipe-free <dir> -n 3`, where the number became a path.
fn conflicts_with_paths(err: &clap::Error) -> bool {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    let is_paths = |arg: &str| arg.starts_with("[PATHS]");
    err.kind() == ErrorKind::ArgumentConflict
        && [ContextKind::InvalidArg, ContextKind::PriorArg]
            .into_iter()
            .any(|kind| match err.get(kind) {
                Some(ContextValue::String(arg)) => is_paths(arg),
                Some(ContextValue::Strings(args)) => args.iter().any(|arg| is_paths(arg)),
                _ => false,
            })
}

/// the options command with help and version described like the other flags; clap's own are capitalized
/// and sit apart from every heading.
pub fn leaf() -> Command {
    Cli::command()
        .disable_help_flag(true)
        .disable_version_flag(true)
        .arg(
            Arg::new("help")
                .short('h')
                .long("help")
                .action(ArgAction::Help)
                .help("print help (--help shows more)")
                .help_heading("output"),
        )
        .arg(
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
    /// clap's own answer: an argument error, help or version. `n_note` is set when the error is a
    /// conflict with the paths and one of them is the number after `-n`.
    Clap { err: clap::Error, n_note: bool },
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
    let after_n = number_after_n(options);
    let mut matches = command().try_get_matches().map_err(|err| {
        let n_note = after_n.is_some() && conflicts_with_paths(&err);
        Stop::Clap { err, n_note }
    })?;
    for name in PREFIX {
        matches = matches
            .remove_subcommand()
            .filter(|(found, _)| found == name)
            .map(|(_, matches)| matches)
            .unwrap_or_else(|| unreachable!("required command was validated by clap"));
    }
    let mut cli =
        Cli::from_arg_matches(&matches).map_err(|err| Stop::Clap { err, n_note: false })?;
    cli.yes |= cli.force;
    cli.number_after_n = after_n;
    Ok(cli)
}

/// the line for a wrong or missing word.
pub const WRONG_WORDS: &str = "all five words are required, in this order";

/// a clap error in the lowercase style of the other messages.
pub fn usage_text(err: &clap::Error) -> String {
    err.render()
        .to_string()
        .replace("Usage:", "usage:")
        .replace(
            "For more information, try '--help'.",
            &format!("help: `{HELP}`"),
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
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::{
        HELP, N_NOTE, NAME, Removed, USAGE, command, conflicts_with_paths, number_after_n,
        parse_exclude, removed_in, with_note,
    };

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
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
        assert_eq!(Removed::Passes.what(), "--passes was removed in 0.4");
        assert_eq!(
            Removed::Passes.note(),
            Some("one pass of random data is written; more passes reach nothing it misses")
        );
        assert_eq!(Removed::Passes.help(), None);
        assert_eq!(Removed::Zero.what(), "--zero was removed in 0.4");
        assert_eq!(Removed::Zero.note(), Some("the final bytes are random"));
        assert_eq!(Removed::Verify.what(), "--verify was renamed in 0.4");
        assert_eq!(Removed::Verify.note(), None);
        assert_eq!(Removed::Verify.help(), Some("--read-back"));
    }

    #[test]
    fn a_number_after_n_is_remembered() {
        let three = Some(PathBuf::from("3"));
        assert_eq!(number_after_n(&args(&["-n", "3", "file"])), three);
        assert_eq!(number_after_n(&args(&["-fn", "3", "file"])), three);
        assert_eq!(number_after_n(&args(&["-r", "-n", "3"])), three);
        assert_eq!(number_after_n(&args(&["-n", "file"])), None);
        assert_eq!(number_after_n(&args(&["-n", "3x"])), None);
        assert_eq!(number_after_n(&args(&["--dry-run", "3"])), None);
        assert_eq!(number_after_n(&args(&["-nr", "3"])), None);
        assert_eq!(number_after_n(&args(&["--", "-n", "3"])), None);
        assert_eq!(number_after_n(&args(&["-n"])), None);
    }

    #[test]
    fn only_a_conflict_with_the_paths_gets_the_note_for_n() {
        let parse = |list: &[&str]| {
            let full = [&["mudo", "apt", "opt", "gop", "stop", "remove"], list].concat();
            command().try_get_matches_from(full).unwrap_err()
        };
        assert!(conflicts_with_paths(&parse(&[
            "--wipe-free",
            "d",
            "-n",
            "3"
        ])));
        assert!(conflicts_with_paths(&parse(&[
            "-n",
            "3",
            "--wipe-free",
            "d"
        ])));
        assert!(!conflicts_with_paths(&parse(&[
            "--wipe-free",
            "d",
            "--read-back"
        ])));
        assert!(!conflicts_with_paths(&parse(&["--no-such-flag", "3"])));
        assert_eq!(
            with_note("error: x\n\nusage: y\n", N_NOTE),
            format!("error: x\n  note: {N_NOTE}\n\nusage: y\n")
        );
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
        for gone in ["passes", "zero", "verify"] {
            assert!(
                leaf.get_arguments().all(|arg| arg.get_id() != gone),
                "{gone} is still an option"
            );
        }
    }

    #[test]
    fn the_usage_help_and_version_use_the_program_name() {
        assert!(USAGE.starts_with(&format!("{NAME} ")));
        assert!(HELP.starts_with(&format!("{NAME} ")));
        let version = command()
            .find_subcommand("apt")
            .and_then(|c| c.find_subcommand("opt"))
            .and_then(|c| c.find_subcommand("gop"))
            .and_then(|c| c.find_subcommand("stop"))
            .and_then(|c| c.find_subcommand("remove"))
            .map(|leaf| leaf.clone().render_version());
        assert_eq!(
            version.as_deref(),
            Some(format!("{NAME} {}\n", env!("CARGO_PKG_VERSION")).as_str())
        );
    }

    #[test]
    fn files_from_long_help_points_to_nul_mode() {
        let leaf = command()
            .find_subcommand("apt")
            .and_then(|c| c.find_subcommand("opt"))
            .and_then(|c| c.find_subcommand("gop"))
            .and_then(|c| c.find_subcommand("stop"))
            .and_then(|c| c.find_subcommand("remove"))
            .cloned()
            .expect("the five words lead to the erase command");
        let help = leaf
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
}
