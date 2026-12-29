//! the arguments of the modes other than erasing paths, and the options of erasing that each one
//! names with its own line before clap parses.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use super::parse_exclude;

/// the options of `free-space`; every other option is a usage error.
#[derive(Debug, clap::Args)]
pub struct FreeSpace {
    /// a directory on the filesystem whose free space is erased
    #[arg(value_name = "DIR", help_heading = "what to erase")]
    pub dir: PathBuf,

    /// show the same screen as the question; change nothing
    #[arg(short = 'n', long, help_heading = "look first")]
    pub dry_run: bool,

    /// record the run in FILE as json lines; FILE must not exist
    ///
    /// a start record with the volume and an end record with the bytes written and the exit code.
    #[arg(long, value_name = "FILE", help_heading = "how")]
    pub log: Option<PathBuf>,

    /// erase without the question; refusals still apply
    #[arg(short = 'y', long, help_heading = "safety")]
    pub yes: bool,

    /// same as -y
    #[arg(short = 'f', long, help_heading = "safety")]
    pub force: bool,

    /// show the facts of the volume and what the fill can and cannot reach
    #[arg(short, long, help_heading = "output")]
    pub verbose: bool,

    /// hide progress and the summary. with -y, hide the card too unless this is a dry run
    #[arg(short, long, help_heading = "output")]
    pub quiet: bool,

    /// print one json document on stdout, also for errors; same exit codes
    #[arg(long, help_heading = "output")]
    pub json: bool,

    /// auto, always or never
    #[arg(
        long,
        value_name = "WHEN",
        default_value = "auto",
        hide_default_value = true,
        hide_possible_values = true,
        help_heading = "output"
    )]
    pub color: ColorWhen,
}

/// when the output is colored: `--color`, which wins over every color variable. sudo drops those
/// variables by default, so the flag is the one control that always arrives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum ColorWhen {
    #[default]
    Auto,
    Always,
    Never,
}

/// a kind of copy that `check --fail-on` takes; the same names as the json `copies[].kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum CopyKind {
    Git,
    #[value(name = "editor_backup")]
    EditorBackup,
    Sync,
    Cloud,
    #[value(name = "shared_blocks")]
    SharedBlocks,
    Trash,
    Thumbnail,
    Snapshots,
}

impl CopyKind {
    /// the json name of the kind.
    pub fn code(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::EditorBackup => "editor_backup",
            Self::Sync => "sync",
            Self::Cloud => "cloud",
            Self::SharedBlocks => "shared_blocks",
            Self::Trash => "trash",
            Self::Thumbnail => "thumbnail",
            Self::Snapshots => "snapshots",
        }
    }
}

/// the options of `check`, which erases nothing. the options that erase or record an erase are
/// usage errors, so a sudoers line for `check` never leads to an erase.
#[derive(Debug, clap::Args)]
pub struct Check {
    /// files and trees to look at; directories are always walked
    #[arg(
        value_name = "PATH",
        help_heading = "what to check",
        required_unless_present_any = ["files_from"]
    )]
    pub paths: Vec<PathBuf>,

    /// accepted and ignored: check always walks directories
    #[arg(short, long, hide = true)]
    pub recursive: bool,

    /// leave entries matching GLOB out of the walk; repeatable
    ///
    /// the same patterns as when erasing: `*` and `?` match within one name, a pattern without `/`
    /// matches a name at any depth. command-line arguments are never excluded.
    #[arg(
        long = "exclude",
        value_name = "GLOB",
        help_heading = "what to check",
        value_parser = parse_exclude
    )]
    pub exclude: Vec<String>,

    /// read more paths from stdin, one per line: only `-` is taken, since root would read a file
    #[arg(long, value_name = "FILE", help_heading = "what to check")]
    pub files_from: Option<PathBuf>,

    /// with --files-from: paths end with a nul byte, as `find -print0` writes them
    #[arg(
        short = '0',
        long,
        help_heading = "what to check",
        requires = "files_from"
    )]
    pub null: bool,

    /// what makes check exit 5, comma-separated: git, editor_backup, sync, cloud, shared_blocks,
    /// trash, thumbnail, snapshots
    ///
    /// this list replaces the defaults. trash entries and thumbnails are checked only on linux.
    /// --fail-on snapshots counts only snapshots, which cover
    /// a volume, subvolume or dataset. a failed probe for an unlisted kind does not cause exit 6.
    #[arg(
        long,
        value_name = "KINDS",
        value_delimiter = ',',
        default_value = "git,editor_backup,sync,cloud,shared_blocks,trash,thumbnail",
        hide_possible_values = true,
        help_heading = "what to check"
    )]
    pub fail_on: Vec<CopyKind>,

    /// show every copy with its commands, and the verdict about each volume
    #[arg(short, long, help_heading = "output")]
    pub verbose: bool,

    /// one line per copy that counts; errors and what was not checked still print
    #[arg(short, long, help_heading = "output")]
    pub quiet: bool,

    /// print one json document on stdout, also for errors; same exit codes
    #[arg(long, help_heading = "output")]
    pub json: bool,

    /// auto, always or never
    #[arg(
        long,
        value_name = "WHEN",
        default_value = "auto",
        hide_default_value = true,
        hide_possible_values = true,
        help_heading = "output"
    )]
    pub color: ColorWhen,
}

/// an option and its short form, as the scan before clap looks for them.
type Flag = (&'static str, Option<char>);

/// the options of erasing paths, which `free-space` refuses with its own line.
const ERASE_ONLY: [Flag; 7] = [
    ("--recursive", Some('r')),
    ("--exclude", None),
    ("--files-from", None),
    ("--null", Some('0')),
    ("--read-back", None),
    ("--i-know-what-i-am-doing", None),
    ("--kill-holders", None),
];

/// the options that erase, skip a question about erasing or record an erase, which `check`
/// refuses with its own line.
const ERASING: [Flag; 7] = [
    ("--yes", Some('y')),
    ("--force", Some('f')),
    ("--dry-run", Some('n')),
    ("--log", None),
    ("--read-back", None),
    ("--i-know-what-i-am-doing", None),
    ("--kill-holders", None),
];

/// check the first positional after clap has validated the options. a mode word can also
/// be a log name, list file or pattern, and `--` explicitly selects paths.
pub(super) fn misplaced_mode(options: &[OsString]) -> Option<&'static str> {
    let mut args = options.iter();
    while let Some(arg) = args.next() {
        match arg.as_encoded_bytes() {
            b"--" => return None,
            b"--log" | b"--files-from" | b"--exclude" | b"--color" => {
                args.next()?;
            }
            flag if flag.starts_with(b"-") && flag != b"-" => {}
            name => {
                return super::MODE_WORDS
                    .into_iter()
                    .find(|word| name == word.as_bytes());
            }
        }
    }
    None
}

/// whether the first word is a mode word followed by whitespace and more, in one argument. sudoers
/// joins the arguments with spaces before it matches them, and its `*` matches spaces too, so
/// `'check x'` passes a rule for `... remove check *` and would otherwise be a path to erase.
pub(super) fn joined_mode(first: &OsStr) -> bool {
    let first = first.to_string_lossy();
    super::MODE_WORDS.into_iter().any(|word| {
        first
            .strip_prefix(word)
            .and_then(|rest| rest.chars().next())
            .is_some_and(char::is_whitespace)
    })
}

/// the first option of erasing paths among the options of `free-space`, as written.
pub(super) fn erase_only_in(args: &[OsString]) -> Option<String> {
    first_of(args, &ERASE_ONLY)
}

/// the first option of erasing among the options of `check`, as written.
pub(super) fn erasing_in(args: &[OsString]) -> Option<String> {
    first_of(args, &ERASING)
}

/// the first of `flags` among the options, which end at `--`, as written: a long name without its
/// value, or one short flag out of a group.
fn first_of(args: &[OsString], flags: &[Flag]) -> Option<String> {
    args.iter().take_while(|arg| *arg != "--").find_map(|arg| {
        let arg = arg.to_str()?;
        if let Some(long) = arg.strip_prefix("--") {
            let name = long.split_once('=').map_or(long, |(name, _)| name);
            let name = format!("--{name}");
            return flags.iter().any(|(flag, _)| *flag == name).then_some(name);
        }
        let shorts = arg.strip_prefix('-')?;
        shorts.chars().find_map(|short| {
            flags
                .iter()
                .any(|(_, flag)| *flag == Some(short))
                .then(|| format!("-{short}"))
        })
    })
}
