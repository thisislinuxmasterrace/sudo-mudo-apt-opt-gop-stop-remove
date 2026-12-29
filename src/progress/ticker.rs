//! the thread that draws the spinner or the bar while the main thread works, and what the first
//! signal does to the live line.

use std::io;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::{Activity, COUNTED, Held, Show, Work, render};
use crate::card::{self, layout::Line};
use crate::ui::paint::{Paint, paint};
use crate::ui::stream::{self, Output, Stream};
use crate::ui::width::columns;

/// how often the drawing thread wakes; `Pace` decides whether it draws.
const TICK: Duration = Duration::from_millis(50);
/// the width of a terminal that reports none.
const DEFAULT_WIDTH: usize = 80;

pub(super) struct Ticker {
    stop: mpsc::Sender<()>,
    thread: JoinHandle<()>,
}

impl Ticker {
    pub(super) fn spawn() -> Option<Self> {
        let (stop, wait) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("progress".to_owned())
            .spawn(move || {
                while let Err(RecvTimeoutError::Timeout) = wait.recv_timeout(TICK) {
                    tick(Instant::now());
                }
            })
            .ok()?;
        Some(Self { stop, thread })
    }

    pub(super) fn stop(self) {
        drop(self.stop);
        let _ = self.thread.join();
    }
}

fn tick(now: Instant) {
    let mut live = Held::take();
    if live.stopped || live.paused {
        return;
    }
    if crate::erase::interrupted() {
        stop_drawing(&mut live);
        return;
    }
    let width = stream::width(Stream::Stderr).unwrap_or(DEFAULT_WIDTH);
    let drawing = match &mut live.activity {
        Activity::Idle => return,
        Activity::Checking {
            pace,
            frame,
            glyphs,
            color,
        } => {
            if !pace.due(now) {
                return;
            }
            *frame += 1;
            render::spinner_line(COUNTED.load(Ordering::Relaxed), *frame, width, *glyphs)
                .map(|line| (paint(&line, Paint::Dim, *color), columns(&line)))
        }
        Activity::Working(job) => {
            let Show::Animated { glyphs, .. } = job.show else {
                return;
            };
            if !job.pace.due(now) {
                return;
            }
            job.line(now, width, glyphs).map(|line| {
                let columns = columns(&line);
                (line, columns)
            })
        }
    };
    let mut err = io::stderr();
    live.screen.fit(width);
    match drawing {
        Some((text, columns)) => live.screen.draw(&mut err, &text, columns),
        None => live.screen.clear(&mut err),
    }
}

/// after the first signal: the line goes and is never drawn again. once a run has changed
/// something, `stopping:` says what the stop leaves; before that the run ends with nothing erased.
pub(super) fn stop_drawing(live: &mut Held) {
    live.stopped = true;
    live.screen.clear(&mut io::stderr());
    let Activity::Working(job) = &live.activity else {
        return;
    };
    let work = job.work;
    if live.told || (work == Work::Erase && !crate::erase::changed_any()) {
        return;
    }
    live.told = true;
    let text = format!("stopping: {} (ctrl+c again quits at once)", work.stopping());
    let output = Output::probe(Stream::Stderr);
    crate::ui::block(
        Stream::Stderr,
        &card::render(&[Line::text(0, text)], &output),
    );
}
