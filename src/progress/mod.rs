//! the live lines on stderr: the spinner while the targets and their copies are checked, one bar
//! for the whole erase, fill or device write, a line at each tenth of a long run without a terminal,
//! and the `stopping:` line after the first signal. every other line printed on stderr goes through
//! `cleared`, which blanks the live line first under the same lock, so they never share a line.
//!
//! animation needs stderr on a terminal whose `TERM` is not `dumb`, and no `-q`. nothing here
//! changes what is erased or the exit code.

mod names;
mod quit;
pub(crate) mod render;
mod screen;
mod ticker;

use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::log::Done;
use crate::ui::glyph::Glyphs;
use crate::ui::stream::{Output, Stream};
#[cfg(unix)]
pub(crate) use quit::hidden_name;
#[cfg(all(test, unix))]
pub(crate) use quit::quit_line;
pub(crate) use quit::write_quit_line;
use screen::{Pace, Screen, Steps};
use ticker::{Ticker, stop_drawing};

/// what the run writes: it names the bar and says what a stop leaves behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Work {
    Erase,
    FreeSpace,
    #[cfg_attr(
        not(target_os = "linux"),
        allow(dead_code, reason = "the device erase is linux only")
    )]
    Device,
}

impl Work {
    fn label(self) -> &'static str {
        match self {
            Self::FreeSpace => "erasing free space",
            Self::Erase | Self::Device => "erasing",
        }
    }

    fn stopping(self) -> &'static str {
        match self {
            Self::Erase => "the current file gets its name back but may be partly overwritten",
            Self::FreeSpace => "the temporary files are removed",
            Self::Device => "the device stays partly overwritten",
        }
    }
}

/// how this run's stderr shows progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Show {
    /// `-q`, or stderr carries errors only.
    Nothing,
    /// no terminal, or `TERM=dumb`: a line at each tenth of a long run.
    Lines,
    /// a terminal: the spinner and the bar, with these glyphs and colors.
    Animated { glyphs: Glyphs, color: bool },
}

fn show(quiet: bool) -> Show {
    if quiet || crate::ui::errors_only() {
        return Show::Nothing;
    }
    let output = Output::probe(Stream::Stderr);
    if output.animate() {
        Show::Animated {
            glyphs: output.glyphs(),
            color: output.color(),
        }
    } else {
        Show::Lines
    }
}

/// one erase, fill or device write, from its first byte to its result.
struct Job {
    work: Work,
    total: Option<u64>,
    started: Instant,
    show: Show,
    pace: Pace,
    steps: Steps,
    /// the command-line target being erased; names are shown relative to it.
    target: PathBuf,
    /// the entry being written, relative to its target.
    name: Option<String>,
}

impl Job {
    fn line(&self, now: Instant, width: usize, glyphs: Glyphs) -> Option<String> {
        render::bar_line(
            &render::Snapshot {
                label: self.work.label(),
                done: DONE.load(Ordering::Relaxed),
                total: self.total,
                elapsed: now.saturating_duration_since(self.started),
                name: self.name.as_deref(),
            },
            width,
            glyphs,
        )
    }
}

enum Activity {
    Idle,
    Checking {
        pace: Pace,
        frame: usize,
        glyphs: Glyphs,
        color: bool,
    },
    Working(Box<Job>),
}

struct Live {
    screen: Screen,
    activity: Activity,
    /// the first signal was seen: nothing is drawn again.
    stopped: bool,
    /// the `stopping:` line was printed.
    told: bool,
    /// a question is open: nothing is drawn until it is answered.
    paused: bool,
    /// `-v`: each entry is named as it is erased.
    verbose: bool,
}

static LIVE: Mutex<Live> = Mutex::new(Live {
    screen: Screen::new(),
    activity: Activity::Idle,
    stopped: false,
    told: false,
    paused: false,
    verbose: false,
});
/// bytes written in the current job; the write loops add to it without the lock.
static DONE: AtomicU64 = AtomicU64::new(0);
/// entries counted by the check; the spinner shows it.
static COUNTED: AtomicU64 = AtomicU64::new(0);
/// a job prints progress lines, so `add` takes the lock to see whether one is due.
static LINES: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// this thread holds the lock: a line printed while it does is written directly.
    static HELD: Cell<bool> = const { Cell::new(false) };
}

/// the lock on the live line, marked as held by this thread until it is dropped.
struct Held(MutexGuard<'static, Live>);

impl Held {
    fn take() -> Self {
        let guard = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        HELD.set(true);
        Self(guard)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        HELD.set(false);
    }
}

impl std::ops::Deref for Held {
    type Target = Live;
    fn deref(&self) -> &Live {
        &self.0
    }
}

impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut Live {
        &mut self.0
    }
}

/// runs `write`, which prints on stderr, with the live line blanked first and the lock held, so a
/// line never lands in the middle of the bar. the drawing thread puts the bar back on its next tick.
pub(crate) fn cleared<R>(write: impl FnOnce() -> R) -> R {
    if HELD.get() {
        return write();
    }
    let mut live = Held::take();
    live.screen.clear(&mut io::stderr());
    write()
}

/// called where a signal is noticed: clears the live line and, during the work, prints
/// `stopping:` once.
pub(crate) fn stopping() {
    if HELD.get() {
        return;
    }
    stop_drawing(&mut Held::take());
}

/// the check before the card: a spinner after half a second, until it is dropped.
#[must_use = "the spinner stops when this is dropped"]
pub(crate) struct Checking {
    ticker: Option<Ticker>,
}

/// starts the spinner of the check, when stderr animates.
pub(crate) fn checking(quiet: bool) -> Checking {
    COUNTED.store(0, Ordering::Relaxed);
    let Show::Animated { glyphs, color } = show(quiet) else {
        return Checking { ticker: None };
    };
    Held::take().activity = Activity::Checking {
        pace: Pace::new(Instant::now()),
        frame: 0,
        glyphs,
        color,
    };
    Checking {
        ticker: Ticker::spawn(),
    }
}

impl Drop for Checking {
    fn drop(&mut self) {
        if let Some(ticker) = self.ticker.take() {
            ticker.stop();
            idle();
        }
    }
}

/// one more entry was counted.
pub(crate) fn counted() {
    COUNTED.fetch_add(1, Ordering::Relaxed);
}

/// one erase, fill or device write. dropping it, or `finish`, takes the bar away.
#[must_use = "the bar goes when this is dropped"]
pub(crate) struct Running {
    ticker: Option<Ticker>,
    started: Instant,
    ended: bool,
}

/// starts the bar of `work`, which expects to write `total` bytes, or its progress lines.
pub(crate) fn start(work: Work, total: Option<u64>, quiet: bool, verbose: bool) -> Running {
    DONE.store(0, Ordering::Relaxed);
    let show = show(quiet);
    let started = Instant::now();
    {
        let mut live = Held::take();
        live.verbose = verbose;
        live.activity = Activity::Working(Box::new(Job {
            work,
            total,
            started,
            show,
            pace: Pace::new(started),
            steps: Steps::new(),
            target: PathBuf::new(),
            name: None,
        }));
    }
    LINES.store(show == Show::Lines && total.is_some(), Ordering::Relaxed);
    let ticker = match show {
        Show::Animated { .. } => Ticker::spawn(),
        Show::Nothing | Show::Lines => None,
    };
    Running {
        ticker,
        started,
        ended: false,
    }
}

impl Running {
    /// takes the bar away and gives the time the work took, for the result that replaces it.
    pub(crate) fn finish(mut self) -> Duration {
        self.end();
        self.started.elapsed()
    }

    fn end(&mut self) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        if let Some(ticker) = self.ticker.take() {
            ticker.stop();
        }
        LINES.store(false, Ordering::Relaxed);
        Held::take().verbose = false;
        idle();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.end();
    }
}

fn idle() {
    let mut live = Held::take();
    live.screen.clear(&mut io::stderr());
    live.activity = Activity::Idle;
}

/// `bytes` more were written. without a terminal a progress line is printed when one is due.
pub(crate) fn add(bytes: u64) {
    let done = DONE
        .fetch_add(bytes, Ordering::Relaxed)
        .saturating_add(bytes);
    if !LINES.load(Ordering::Relaxed) || HELD.get() {
        return;
    }
    let mut live = Held::take();
    if live.stopped {
        return;
    }
    let Activity::Working(job) = &mut live.activity else {
        return;
    };
    let Some(total) = job.total else {
        return;
    };
    let elapsed = job.started.elapsed();
    if job.steps.due(render::percent(done, total), elapsed) {
        crate::ui::message!(plain, "{}", render::step_line(done, total, elapsed));
    }
}

/// the command-line target whose entries come next.
pub(crate) fn target(path: &Path) {
    Held::take().target(path);
}

/// the entry about to be written. its name is shown relative to the target, a named file by its
/// file name.
pub(crate) fn file(path: &Path) {
    Held::take().file(path);
}

/// the entry the work was writing when it stopped, if a file was being written.
pub(crate) fn current_file() -> Option<String> {
    Held::take().current_file()
}

/// one entry is done, whatever its result. `-v` names it: `erased <path> (<size>)` for a written
/// file, `removed <path>` for what had only a name.
pub(crate) fn entry(shown: &Path, size: u64, done: Done) {
    let verbose = {
        let mut live = Held::take();
        live.entry_done();
        live.verbose
    };
    if !verbose {
        return;
    }
    let path = crate::ui::shown(shown);
    match done {
        Done::Erased => crate::ui::message!(
            plain,
            "erased {path} ({})",
            crate::preview::human_bytes(size)
        ),
        Done::Removed => crate::ui::message!(plain, "removed {path}"),
        _ => {}
    }
}

/// a question is open until this is dropped: nothing is drawn under it.
pub(crate) struct Paused(());

pub(crate) fn pause() -> Paused {
    let mut live = Held::take();
    live.paused = true;
    live.screen.clear(&mut io::stderr());
    Paused(())
}

impl Drop for Paused {
    fn drop(&mut self) {
        Held::take().paused = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_work_has_its_label_and_stop() {
        assert_eq!(Work::Erase.label(), "erasing");
        assert_eq!(Work::Device.label(), "erasing");
        assert_eq!(Work::FreeSpace.label(), "erasing free space");
        assert_eq!(
            Work::Erase.stopping(),
            "the current file gets its name back but may be partly overwritten"
        );
    }

    #[test]
    fn quiet_shows_nothing() {
        assert_eq!(show(true), Show::Nothing);
    }
}
