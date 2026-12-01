//! `--log`: one json line per object the erase handles. file contents are never written here.

use std::cell::{Cell, RefCell};

use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::document::{Code, Refusal};
use crate::json;

mod opened;

/// the detail of a file with no local data: only its name was removed.
#[cfg(unix)]
pub(crate) const NAME_ONLY_DETAIL: &str = "cloud placeholder with no local data: name removed, nothing overwritten; the cloud copy is not erased";

/// the kind of object a line is about.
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
    fn name(self) -> &'static str {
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

/// what the erase did with the object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Error,
    Skipped,
    Kept,
    Refused,
}

impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Error => "error",
            Outcome::Skipped => "skipped",
            Outcome::Kept => "kept",
            Outcome::Refused => "refused",
        }
    }
}

/// where the lines go: a file in a run, memory in the tests.
pub(crate) trait Sink: Write {
    /// cuts the output back to `len` bytes.
    fn cut_to(&mut self, len: u64) -> io::Result<()>;

    fn file(&self) -> Option<&File> {
        None
    }
}

impl Sink for File {
    fn cut_to(&mut self, len: u64) -> io::Result<()> {
        self.set_len(len)?;
        self.seek(SeekFrom::Start(len)).map(|_| ())
    }

    fn file(&self) -> Option<&File> {
        Some(self)
    }
}

/// identity of a directory or file on unix.
#[cfg(not(windows))]
#[derive(Debug, PartialEq, Eq)]
struct Identity(u64, u64);
#[cfg(windows)]
type Identity = crate::platform::windows::FileId;

/// the open log of one run. each line is written and flushed on its own.
pub struct Log {
    path: PathBuf,
    /// the overwrite passes of the run. written for regular files and devices only.
    passes: u32,
    sink: RefCell<Box<dyn Sink>>,
    /// length of the complete lines written so far. a line that failed half way is cut back to it.
    len: Cell<u64>,
    failed: Cell<bool>,
    interrupted: Cell<bool>,
}

impl Log {
    /// creates the log. the file must not exist: an existing file is never overwritten.
    /// on unix it gets mode 0600, because the names in it can be sensitive; on windows the default.
    pub fn create(path: &Path, passes: u32) -> io::Result<Self> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        Ok(Self::new(
            path,
            passes,
            Box::new(fault_io!("open", options.open(path))?),
        ))
    }

    pub(crate) fn new(path: &Path, passes: u32, sink: Box<dyn Sink>) -> Self {
        Self {
            path: path.to_path_buf(),
            passes,
            sink: RefCell::new(sink),
            len: Cell::new(0),
            failed: Cell::new(false),
            interrupted: Cell::new(false),
        }
    }

    /// true once a line could not be written. the erase then stops, so nothing is erased without its log.
    pub fn failed(&self) -> bool {
        self.failed.get()
    }

    /// runs `check` on the open log file, so a check of where the log is sees the file that was created.
    #[cfg(target_os = "linux")]
    pub(crate) fn with_file<T>(&self, check: impl FnOnce(&File) -> T) -> io::Result<T> {
        let sink = self.sink.borrow();
        let file = sink
            .file()
            .ok_or_else(|| io::Error::other("log has no file"))?;
        Ok(check(file))
    }

    pub(crate) fn discard(&self) -> io::Result<()> {
        let sink = self.sink.borrow();
        let file = sink
            .file()
            .ok_or_else(|| io::Error::other("log has no file"))?;
        opened::discard(&self.path, file)
    }

    pub(crate) fn check_open_location(
        &self,
        targets: &[PathBuf],
        #[cfg(unix)] selected: &[crate::erase::Selected],
    ) -> Result<(), Refusal> {
        let sink = self.sink.borrow();
        let chain = sink
            .file()
            .ok_or_else(|| io::Error::other("log has no file"))
            .and_then(|file| opened::directory_chain(&self.path, file))
            .map_err(|err| unreadable(&crate::ui::shown(&self.path), err))?;
        #[cfg(unix)]
        let identify = |index: usize, _: &Path| {
            Ok(selected[index]
                .directory_identity()
                .map(|(dev, ino)| Identity(dev, ino)))
        };
        #[cfg(not(unix))]
        let identify = |_: usize, path: &Path| directory_identity(path);
        check_directory_chain(&crate::ui::shown(&self.path), &chain, targets, identify)
    }

    /// appends one line and flushes it, so the lines written so far survive the process being killed.
    /// `detail` is the error or warning text, empty when there is none. the first write error is
    /// reported, the partly written line is cut off, and the log takes no more lines.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn record(&self, path: &Path, kind: Kind, size: u64, outcome: Outcome, detail: &str) {
        self.record_assessed(path, kind, size, outcome, detail, None);
    }

    pub(crate) fn record_assessed(
        &self,
        path: &Path,
        kind: Kind,
        size: u64,
        outcome: Outcome,
        detail: &str,
        assessment: Option<&crate::assessment::Assessment>,
    ) {
        let passes = if matches!(kind, Kind::File | Kind::Device | Kind::Partition) {
            self.passes
        } else {
            0
        };
        self.record_assessed_with_passes(path, kind, size, outcome, detail, assessment, passes);
    }

    /// records a redundant internal name without claiming that its data was overwritten.
    #[cfg(unix)]
    pub(crate) fn record_unlinked(
        &self,
        path: &Path,
        size: u64,
        assessment: &crate::assessment::Assessment,
    ) {
        self.record_assessed_with_passes(path, Kind::File, size, Outcome::Ok,
            "internal hard link removed; not overwritten here; remaining name scheduled for overwrite",
            Some(&assessment.unattempted()), 0);
    }

    /// records a file with no local data whose name was removed without writing anything. a
    /// `warning` the erase gave for the file, such as the hard-link override, follows the detail.
    #[cfg(unix)]
    pub(crate) fn record_name_only(
        &self,
        path: &Path,
        size: u64,
        warning: &str,
        assessment: &crate::assessment::Assessment,
    ) {
        let detail = if warning.is_empty() {
            NAME_ONLY_DETAIL.to_owned()
        } else {
            format!("{NAME_ONLY_DETAIL}; {warning}")
        };
        self.record_assessed_with_passes(
            path,
            Kind::File,
            size,
            Outcome::Ok,
            &detail,
            Some(&assessment.unattempted()),
            0,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn record_assessed_with_passes(
        &self,
        path: &Path,
        kind: Kind,
        size: u64,
        outcome: Outcome,
        detail: &str,
        assessment: Option<&crate::assessment::Assessment>,
        passes: u32,
    ) {
        if self.failed.get() {
            return;
        }
        let mut line = line(path, kind, size, passes, outcome, detail);
        if let Some(assessment) = assessment {
            line.truncate(line.len() - 2);
            assessment.write_fields(&mut line);
            line.push_str("}\n");
        }
        let mut sink = self.sink.borrow_mut();
        match sink.write_all(line.as_bytes()).and_then(|()| sink.flush()) {
            Ok(()) => {
                let line_len = u64::try_from(line.len()).unwrap_or(u64::MAX);
                self.len.set(self.len.get().saturating_add(line_len));
            }
            Err(err) => {
                self.failed.set(true);
                let cut = sink.cut_to(self.len.get());
                let note = if cut.is_ok() {
                    ""
                } else {
                    "; the last line may be partly written"
                };
                let text = format!(
                    "could not write the log {}: {err}{note}",
                    crate::ui::shown(&self.path),
                    err = crate::ui::error_reason(&err)
                );
                crate::ui::failure!("{}: {text}", crate::NAME);
                crate::document::error(Code::LogWriteFailed, Some(&self.path), text);
            }
        }
    }

    /// writes the line of the object an interrupt stopped. only the first one is written: the
    /// directories above it are stopped by the same interrupt, and their lines would repeat it.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn record_interrupted(&self, path: &Path, kind: Kind, size: u64) {
        self.record_interrupted_assessed(path, kind, size, None);
    }

    pub(crate) fn record_interrupted_assessed(
        &self,
        path: &Path,
        kind: Kind,
        size: u64,
        assessment: Option<&crate::assessment::Assessment>,
    ) {
        if !self.interrupted.replace(true) {
            self.record_assessed(path, kind, size, Outcome::Error, "interrupted", assessment);
        }
    }
}

/// checks the log path before the confirmation, so a refusal costs no question. the file itself is
/// created later by `Log::create`, which fails if it exists by then, and `check_location` runs again.
pub fn check_path(log: &Path, targets: &[PathBuf]) -> Result<(), Refusal> {
    if fs::symlink_metadata(log).is_ok() {
        return Err(Refusal::new(
            Code::LogExists,
            format!(
                "{}: the log file already exists, it is never overwritten",
                crate::ui::shown(log)
            ),
        ));
    }
    if log.file_name().is_none() {
        return Err(Refusal::new(
            Code::LogCreateFailed,
            format!("{}: the log needs a file name", crate::ui::shown(log)),
        ));
    }
    check_location(log, targets)
}

/// a location that could not be read: the log is not created there.
fn unreadable(shown: &str, err: io::Error) -> Refusal {
    Refusal::new(Code::LogCreateFailed, format!("{shown}: {err}"))
}

fn check_location(log: &Path, targets: &[PathBuf]) -> Result<(), Refusal> {
    let shown = crate::ui::shown(log);
    let chain = log_dir_chain(log).map_err(|err| unreadable(&shown, err))?;
    check_directory_chain(&shown, &chain, targets, |_, path| directory_identity(path))
}

/// refuses a log in one of the directories selected for erasure, independently of spelling.
fn check_directory_chain(
    shown: &str,
    chain: &[Identity],
    targets: &[PathBuf],
    identify: impl Fn(usize, &Path) -> io::Result<Option<Identity>>,
) -> Result<(), Refusal> {
    for (index, target) in targets.iter().enumerate() {
        let id =
            identify(index, target).map_err(|err| unreadable(&crate::ui::shown(target), err))?;
        if id.is_some_and(|id| chain.contains(&id)) {
            return Err(Refusal::new(
                Code::LogInsideTarget,
                format!(
                    "{shown}: the log would be erased with {}, choose another file",
                    crate::ui::shown(target)
                ),
            ));
        }
    }
    Ok(())
}

fn directory_identity(path: &Path) -> io::Result<Option<Identity>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Ok(None);
    }
    identity(path).map(Some)
}

/// identities of the directory that holds the log and of all its ancestors. the path is canonical,
/// so the chain has no links in it.
fn log_dir_chain(log: &Path) -> io::Result<Vec<Identity>> {
    let parent = match log.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let mut chain = Vec::new();
    let mut current = Some(fs::canonicalize(parent)?);
    while let Some(dir) = current {
        chain.push(identity(&dir)?);
        current = dir.parent().map(Path::to_path_buf);
    }
    Ok(chain)
}

#[cfg(unix)]
fn identity(path: &Path) -> io::Result<Identity> {
    use std::os::unix::fs::MetadataExt;

    let meta = fs::metadata(path)?;
    Ok(Identity(meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn identity(path: &Path) -> io::Result<Identity> {
    crate::platform::windows::file_id(path, true)
}

#[cfg(not(any(unix, windows)))]
fn identity(_path: &Path) -> io::Result<Identity> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "cannot compare file identities on this system",
    ))
}

fn line(path: &Path, kind: Kind, size: u64, passes: u32, outcome: Outcome, detail: &str) -> String {
    let mut out = String::from("{");
    json::push_schema_version(&mut out);
    out.push_str("\"time\":");
    json::push_str(&mut out, &rfc3339_utc(now_secs()));
    out.push(',');
    json::push_path_fields(&mut out, path);
    out.push_str(",\"kind\":");
    json::push_str(&mut out, kind.name());
    out.push_str(",\"size\":");
    json::push_u64(&mut out, size);
    out.push_str(",\"passes\":");
    json::push_u64(&mut out, u64::from(passes));
    out.push_str(",\"result\":");
    json::push_str(&mut out, outcome.name());
    out.push_str(",\"detail\":");
    json::push_str(&mut out, detail);
    out.push_str("}\n");
    out
}

/// seconds since the epoch. a clock before 1970 counts as 0, so it is written as 1970-01-01T00:00:00Z.
fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// RFC 3339 in UTC with whole seconds, such as `2023-11-14T22:13:20Z`.
fn rfc3339_utc(secs: u64) -> String {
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

#[cfg(test)]
pub(crate) mod test_support {
    use std::cell::{Cell, RefCell};
    use std::io::{self, Write};
    use std::rc::Rc;

    use super::Sink;

    /// lines kept in memory; the clones share the same text.
    #[derive(Clone, Default)]
    pub(crate) struct Memory(Rc<RefCell<Vec<u8>>>);

    impl Memory {
        pub(crate) fn text(&self) -> String {
            String::from_utf8(self.0.borrow().clone()).unwrap()
        }
    }

    impl Write for Memory {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Sink for Memory {
        fn cut_to(&mut self, len: u64) -> io::Result<()> {
            self.0
                .borrow_mut()
                .truncate(usize::try_from(len).unwrap_or(usize::MAX));
            Ok(())
        }
    }

    /// takes `room` bytes and then fails, the way a full disk does. with `room` 0 every write fails.
    pub(crate) struct Torn {
        pub(crate) memory: Memory,
        pub(crate) room: usize,
        pub(crate) fail_cut: bool,
        pub(crate) writes: Rc<Cell<usize>>,
    }

    impl Write for Torn {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.writes.set(self.writes.get() + 1);
            if self.room == 0 {
                return Err(io::Error::other("no space left on device"));
            }
            let taken = buf.len().min(self.room);
            self.room -= taken;
            self.memory.write(&buf[..taken])
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Sink for Torn {
        fn cut_to(&mut self, len: u64) -> io::Result<()> {
            if self.fail_cut {
                return Err(io::Error::other("could not cut the log"));
            }
            self.memory.cut_to(len)
        }
    }
}

#[cfg(test)]
mod tests;
