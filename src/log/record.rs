//! the text of each log record: one json object per line, `start`, `target`, `entry` and `end`.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::json;

/// the major version of every log record. it is independent of the json document's version; a
/// rename or a removal raises it, added fields and values do not.
pub(crate) const SCHEMA_VERSION: u64 = 2;

/// the kind of object an entry is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Link,
    /// fifos, sockets and devices, and entries that could not be inspected.
    Other,
    /// a whole disk erased as a block device (linux only for now).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Device,
    /// a partition erased as a block device (linux only for now).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Partition,
}

impl Kind {
    fn code(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Dir => "dir",
            Kind::Link => "link",
            Kind::Other => "other",
            Kind::Device => "device",
            Kind::Partition => "partition",
        }
    }
}

/// what the erase did with one object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Done {
    /// its data was overwritten and its name removed.
    Erased,
    /// its name was removed without an overwrite: a directory, a link, another name of a file
    /// that is overwritten through its last name, a file with no local data.
    Removed,
    /// left in place on purpose: a directory that holds an excluded entry.
    Kept,
    /// not walked: excluded, or a mount point inside a tree.
    Skipped,
    /// refused before it was touched.
    Refused,
    Failed,
}

impl Done {
    fn code(self) -> &'static str {
        match self {
            Done::Erased => "erased",
            Done::Removed => "removed",
            Done::Kept => "kept",
            Done::Skipped => "skipped",
            Done::Refused => "refused",
            Done::Failed => "failed",
        }
    }
}

/// what reading the bytes back found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadBack {
    Match,
    Mismatch,
}

/// one `entry` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry<'a> {
    pub(crate) path: &'a Path,
    pub(crate) kind: Kind,
    pub(crate) size: u64,
    pub(crate) done: Done,
    /// `Some(true)` when every byte was written, `Some(false)` when nothing was, `None` when the
    /// write may have stopped part way.
    pub(crate) overwritten: Option<bool>,
    pub(crate) read_back: Option<ReadBack>,
    /// windows: the name goes at the next reboot.
    pub(crate) name_at_reboot: bool,
    /// a stable code that says why, or `None`.
    pub(crate) detail: Option<&'static str>,
}

/// what the `start` record says about the run.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Start<'a> {
    pub(crate) mode: &'static str,
    pub(crate) read_back: bool,
    pub(crate) paths: &'a [PathBuf],
    /// the directory whose volume a free-space erase fills.
    pub(crate) volume: Option<&'a Path>,
}

/// the entries of the run by result, for the `end` record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) erased: u64,
    pub(crate) removed: u64,
    /// kept and skipped entries.
    pub(crate) kept: u64,
    /// failed and refused entries.
    pub(crate) failed: u64,
}

impl Counts {
    pub(crate) fn add(&mut self, done: Done) {
        match done {
            Done::Erased => self.erased += 1,
            Done::Removed => self.removed += 1,
            Done::Kept | Done::Skipped => self.kept += 1,
            Done::Refused | Done::Failed => self.failed += 1,
        }
    }
}

/// how the run ended, for the `end` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Totals {
    Entries(Counts),
    /// the bytes a free-space fill wrote, `None` when the fill did not report them.
    Written(Option<u64>),
}

/// `{"schema_version":2,"type":"<kind>"` without the closing brace.
fn open(kind: &str) -> String {
    let mut out = String::from("{");
    json::push_u64_field(&mut out, "schema_version", SCHEMA_VERSION);
    out.push_str(",\"type\":");
    json::push_str(&mut out, kind);
    out
}

fn push_time(out: &mut String) {
    out.push_str(",\"time\":");
    json::push_str(out, &rfc3339_utc(now_secs()));
}

fn close(mut out: String) -> String {
    out.push_str("}\n");
    out
}

pub(super) fn start(start: &Start<'_>, run_id: &str) -> String {
    let mut out = open("start");
    push_time(&mut out);
    out.push_str(",\"run_id\":");
    json::push_str(&mut out, run_id);
    out.push_str(",\"tool_version\":");
    json::push_str(&mut out, env!("CARGO_PKG_VERSION"));
    out.push_str(",\"mode\":");
    json::push_str(&mut out, start.mode);
    out.push_str(",\"read_back\":");
    out.push_str(json::bool_str(start.read_back));
    out.push_str(",\"paths\":[");
    for (index, path) in start.paths.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        json::push_path(&mut out, path);
    }
    out.push(']');
    if let Some(volume) = start.volume {
        out.push(',');
        json::push_named_path(&mut out, "volume", volume);
    }
    close(out)
}

/// `fields` are the fields of the json document's target, without its braces and its result.
pub(super) fn target(fields: &str) -> String {
    let mut out = open("target");
    out.push(',');
    out.push_str(fields);
    close(out)
}

/// the `started` record of a file about to be overwritten under its hidden name: if the run is
/// killed during the write, this is the line that says where the partly overwritten file is.
#[cfg(unix)]
pub(super) fn started(path: &Path, hidden: &Path) -> String {
    let mut out = open("started");
    push_time(&mut out);
    out.push(',');
    json::push_path_fields(&mut out, path);
    out.push(',');
    json::push_named_path(&mut out, "hidden", hidden);
    close(out)
}

pub(super) fn entry(entry: &Entry<'_>) -> String {
    let mut out = open("entry");
    push_time(&mut out);
    out.push(',');
    json::push_path_fields(&mut out, entry.path);
    out.push_str(",\"kind\":");
    json::push_str(&mut out, entry.kind.code());
    out.push(',');
    json::push_u64_field(&mut out, "size", entry.size);
    out.push_str(",\"result\":");
    json::push_str(&mut out, entry.done.code());
    out.push_str(",\"overwritten\":");
    out.push_str(entry.overwritten.map_or("null", json::bool_str));
    out.push_str(",\"read_back\":");
    match entry.read_back {
        Some(ReadBack::Match) => json::push_str(&mut out, "match"),
        Some(ReadBack::Mismatch) => json::push_str(&mut out, "mismatch"),
        None => out.push_str("null"),
    }
    if entry.name_at_reboot {
        out.push_str(",\"name_removal\":\"at_reboot\"");
    }
    out.push_str(",\"detail\":");
    match entry.detail {
        Some(code) => json::push_str(&mut out, code),
        None => out.push_str("null"),
    }
    close(out)
}

pub(super) fn end(outcome: &str, exit_code: u8, totals: Totals) -> String {
    let mut out = open("end");
    push_time(&mut out);
    out.push_str(",\"outcome\":");
    json::push_str(&mut out, outcome);
    out.push(',');
    json::push_u64_field(&mut out, "exit_code", u64::from(exit_code));
    match totals {
        Totals::Entries(counts) => {
            for (key, value) in [
                ("erased", counts.erased),
                ("removed", counts.removed),
                ("kept", counts.kept),
                ("failed", counts.failed),
            ] {
                out.push(',');
                json::push_u64_field(&mut out, key, value);
            }
        }
        Totals::Written(written) => {
            out.push_str(",\"written\":");
            match written {
                Some(bytes) => json::push_u64(&mut out, bytes),
                None => out.push_str("null"),
            }
        }
    }
    close(out)
}

/// 128 random bits in lowercase hex, one per run, so records of different runs are never mixed up.
pub(super) fn run_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// seconds since the epoch. a clock before 1970 counts as 0, so it is written as 1970-01-01T00:00:00Z.
pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// RFC 3339 in UTC with whole seconds, such as `2023-11-14T22:13:20Z`.
pub(super) fn rfc3339_utc(secs: u64) -> String {
    let (year, month, day) = civil_from_days((secs / 86_400) as i64);
    let rest = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// year, month and day (proleptic gregorian) of a day count since 1970-01-01. this is the
/// days-from-civil algorithm run backwards: the era is 400 years, so leap days are exact.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    // march is month 0, so the year changes after february.
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as u32, day as u32)
}
