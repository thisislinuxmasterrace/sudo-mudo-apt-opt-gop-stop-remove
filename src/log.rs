//! `--log`: json lines, schema version 2. a `start` record, then for each target a `target` record
//! with its assessment followed by one `entry` per object the erase handles, and an `end` record
//! once the run has its exit code. a log without `end` belongs to a process that was killed or
//! crashed. file contents are never written here.

use std::cell::{Cell, RefCell};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;

use crate::document::{Code, Refusal};

mod opened;
mod record;

use record::Totals;
pub(crate) use record::{Counts, Done, Entry, Kind, ReadBack, Start};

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
    sink: RefCell<Box<dyn Sink>>,
    /// length of the complete lines written so far. a line that failed half way is cut back to it.
    len: Cell<u64>,
    failed: Cell<bool>,
    interrupted: Cell<bool>,
    /// whether files are read back, from the `start` record.
    read_back: Cell<bool>,
    /// a free-space run: its `end` gives the bytes written instead of the entry counts.
    free_space: Cell<bool>,
    counts: Cell<Counts>,
    written: Cell<Option<u64>>,
}

thread_local! {
    /// the log of this run once its `start` is written, so that `finish` writes its `end` whichever
    /// way the run returns. the run and its erase share one thread.
    static OPEN: RefCell<Option<Rc<Log>>> = const { RefCell::new(None) };
}

/// makes `log` the log whose `end` record `finish` writes.
pub(crate) fn keep_open(log: Rc<Log>) {
    OPEN.set(Some(log));
}

/// writes the `end` record of the open log, if there is one, with the run's exit code. a process
/// that is killed never gets here, so its log has no `end`. returns the exit code of the run: a
/// finished run whose `end` could not be written is not finished (exit code 4), while a run that
/// stopped with nothing changed keeps its code.
pub(crate) fn finish(code: ExitCode) -> ExitCode {
    let Some(log) = OPEN.take() else {
        return code;
    };
    let (outcome, number) = crate::document::outcome(code);
    if log.end(outcome, number) || number != crate::EXIT_DONE {
        code
    } else {
        ExitCode::from(crate::EXIT_INCOMPLETE)
    }
}

impl Log {
    /// creates the log. the file must not exist: an existing file is never overwritten.
    /// on unix it gets mode 0600, because the names in it can be sensitive; on windows the default.
    pub fn create(path: &Path) -> io::Result<Self> {
        #[cfg(windows)]
        crate::paths::check_base_path(path)?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        Ok(Self::new(
            path,
            Box::new(fault_io!("open", options.open(path))?),
        ))
    }

    pub(crate) fn new(path: &Path, sink: Box<dyn Sink>) -> Self {
        Self {
            path: path.to_path_buf(),
            sink: RefCell::new(sink),
            len: Cell::new(0),
            failed: Cell::new(false),
            interrupted: Cell::new(false),
            read_back: Cell::new(false),
            free_space: Cell::new(false),
            counts: Cell::new(Counts::default()),
            written: Cell::new(None),
        }
    }

    /// true once a line could not be written. the erase then stops, so nothing is erased without its log.
    pub fn failed(&self) -> bool {
        self.failed.get()
    }

    /// whether the run reads files back, as its `start` record says.
    pub(crate) fn read_back(&self) -> bool {
        self.read_back.get()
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

    /// writes the `start` record, before anything is changed. its error is the caller's to report:
    /// a log that cannot take its first line was never usable, so the run stops with nothing changed.
    pub(crate) fn start(&self, start: &Start<'_>) -> io::Result<()> {
        #[cfg(unix)]
        if let Some(uid) = crate::invocation::sudo_uid()
            && let Some(file) = self.sink.borrow().file()
        {
            opened::set_owner(&self.path, file, uid)?;
        }
        self.read_back.set(start.read_back);
        self.free_space.set(start.volume.is_some());
        self.write(&record::start(start, &record::run_id()))
    }

    /// writes the `target` record of the target the run is about to erase: the fields of its json
    /// document target, without the result.
    pub(crate) fn target(&self, target: &crate::document::Target) {
        self.write_or_stop(&record::target(target.fields()));
    }

    /// appends one `entry` record and flushes it, so the lines written so far survive the process
    /// being killed. the first write error is reported, the partly written line is cut off, and the
    /// log takes no more lines.
    pub(crate) fn entry(&self, entry: &Entry<'_>) {
        let mut counts = self.counts.get();
        counts.add(entry.done);
        self.counts.set(counts);
        self.write_or_stop(&record::entry(entry));
    }

    /// writes the `started` record of the file at `path`, renamed to `hidden` and about to be
    /// overwritten. it is flushed before the first byte is written, like every record.
    #[cfg(unix)]
    pub(crate) fn started(&self, path: &Path, hidden: &Path) {
        self.write_or_stop(&record::started(path, hidden));
    }

    /// writes the entry of the object an interrupt stopped. only the first one is written: the
    /// directories above it are stopped by the same interrupt, and their lines would repeat it.
    pub(crate) fn interrupted_entry(&self, entry: &Entry<'_>) {
        if !self.interrupted.replace(true) {
            self.entry(entry);
        }
    }

    /// the bytes a free-space fill wrote, for its `end` record.
    pub(crate) fn set_written(&self, written: u64) {
        self.written.set(Some(written));
    }

    /// writes the `end` record; false when it could not be written, or an earlier line failed.
    fn end(&self, outcome: &str, exit_code: u8) -> bool {
        let totals = if self.free_space.get() {
            Totals::Written(self.written.get())
        } else {
            Totals::Entries(self.counts.get())
        };
        self.write_or_stop(&record::end(outcome, exit_code, totals));
        !self.failed.get()
    }

    /// a failed write is reported once, as an error of the run (exit code 4 when the erase stops).
    fn write_or_stop(&self, line: &str) {
        if self.failed.get() {
            return;
        }
        if let Err((err, cut)) = self.write_line(line) {
            let note = if cut {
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

    fn write(&self, line: &str) -> io::Result<()> {
        self.write_line(line).map_err(|(err, _)| err)
    }

    /// appends `line`. on an error the log takes no more lines, and the partly written line is cut
    /// off; the flag says whether that worked.
    fn write_line(&self, line: &str) -> Result<(), (io::Error, bool)> {
        if self.failed.get() {
            return Err((io::Error::other("an earlier line failed"), true));
        }
        let mut sink = self.sink.borrow_mut();
        let written = sink.write_all(line.as_bytes()).and_then(|()| sink.flush());
        match fault_io!("log_write", written) {
            Ok(()) => {
                let line_len = u64::try_from(line.len()).unwrap_or(u64::MAX);
                self.len.set(self.len.get().saturating_add(line_len));
                Ok(())
            }
            Err(err) => {
                self.failed.set(true);
                let cut = sink.cut_to(self.len.get()).is_ok();
                Err((err, cut))
            }
        }
    }
}

/// checks the log path before the confirmation, so a refusal costs no question. the file itself is
/// created later by `Log::create`, which fails if it exists by then, and `check_location` runs again.
pub fn check_path(log: &Path, targets: &[PathBuf]) -> Result<(), Refusal> {
    #[cfg(windows)]
    crate::paths::check_base_path(log).map_err(|err| unreadable(&crate::ui::shown(log), err))?;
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

        /// the records of one type, parsed.
        pub(crate) fn records(&self, kind: &str) -> Vec<serde_json::Value> {
            self.text()
                .lines()
                .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .filter(|record| record["type"] == kind)
                .collect()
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
