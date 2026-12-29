//! the bottom line of stderr, drawn in place with `\r`, and the clocks that say when to draw it.
//! only carriage returns and spaces are used, so a console without escape sequences redraws the
//! same way.

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// the first drawing waits this long: a short check or erase shows nothing at all.
const FIRST: Duration = Duration::from_millis(500);
/// later drawings come at most this often.
const EVERY: Duration = Duration::from_millis(100);
/// without a terminal, a run shorter than this prints no progress lines.
const LINES_AFTER: Duration = Duration::from_secs(10);

/// the columns of the line on screen, also for the second-signal handler, which clears the line
/// without taking any lock.
pub(super) static ON_SCREEN: AtomicUsize = AtomicUsize::new(0);

/// the live line: how many columns of it are on screen, zero when none.
pub(super) struct Screen {
    drawn: usize,
}

impl Screen {
    pub(super) const fn new() -> Self {
        Self { drawn: 0 }
    }

    /// spaces past the right edge of a resized terminal would wrap onto the next line.
    pub(super) fn fit(&mut self, width: usize) {
        self.set(self.drawn.min(width.saturating_sub(1)));
    }

    /// draws `text`, which takes `columns` columns once its colors are left out, over the line
    /// that is there. a shorter line is padded so nothing of the longer one stays. a failed write
    /// is ignored: the live line must never change the outcome of the run.
    pub(super) fn draw(&mut self, out: &mut impl Write, text: &str, columns: usize) {
        let pad = " ".repeat(self.drawn.saturating_sub(columns));
        let _ = write!(out, "\r{text}{pad}");
        let _ = out.flush();
        self.set(columns);
    }

    /// blanks the line and puts the cursor at its start, so the next output begins there.
    pub(super) fn clear(&mut self, out: &mut impl Write) {
        if self.drawn == 0 {
            return;
        }
        if let Some(width) = crate::ui::stream::width(crate::ui::stream::Stream::Stderr) {
            self.fit(width);
        }
        let _ = write!(out, "\r{}\r", " ".repeat(self.drawn));
        let _ = out.flush();
        self.set(0);
    }

    fn set(&mut self, drawn: usize) {
        self.drawn = drawn;
        ON_SCREEN.store(drawn, Ordering::Relaxed);
    }
}

/// when the live line is due: first after half a second, then at most ten times a second.
pub(super) struct Pace {
    started: Instant,
    last: Option<Instant>,
}

impl Pace {
    pub(super) fn new(started: Instant) -> Self {
        Self {
            started,
            last: None,
        }
    }

    /// true when a drawing at `now` is due; it then counts as drawn.
    pub(super) fn due(&mut self, now: Instant) -> bool {
        let due = match self.last {
            None => now.saturating_duration_since(self.started) >= FIRST,
            Some(last) => now.saturating_duration_since(last) >= EVERY,
        };
        if due {
            self.last = Some(now);
        }
        due
    }
}

/// without a terminal: a line at each tenth, once the run has lasted ten seconds.
pub(super) struct Steps {
    next: u64,
}

impl Steps {
    pub(super) fn new() -> Self {
        Self { next: 10 }
    }

    /// true when a line for `percent` is due after `elapsed`. the tenth that was reached is
    /// printed once; a finished run prints its result instead of 100%.
    pub(super) fn due(&mut self, percent: u64, elapsed: Duration) -> bool {
        if elapsed < LINES_AFTER || percent >= 100 {
            return false;
        }
        let tenth = percent / 10 * 10;
        if tenth < self.next {
            return false;
        }
        self.next = tenth + 10;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_drawn_over_the_last_and_cleared_with_spaces() {
        let mut screen = Screen::new();
        let mut out = Vec::new();
        screen.clear(&mut out);
        assert!(out.is_empty());
        screen.draw(&mut out, "erasing 10%", 11);
        screen.draw(&mut out, "erasing 9%", 10);
        screen.clear(&mut out);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\rerasing 10%\rerasing 9% \r          \r"
        );
        assert_eq!(ON_SCREEN.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_narrower_terminal_limits_padding_and_clearing() {
        let mut screen = Screen::new();
        let mut out = Vec::new();
        screen.draw(&mut out, &"x".repeat(99), 99);
        screen.fit(30);
        out.clear();
        screen.draw(&mut out, "short", 5);
        screen.clear(&mut out);
        assert_eq!(
            out,
            format!("\rshort{}\r     \r", " ".repeat(24)).as_bytes()
        );
    }

    #[test]
    fn colors_do_not_count_as_columns() {
        let mut screen = Screen::new();
        let mut out = Vec::new();
        screen.draw(&mut out, "\x1b[2m| checking\x1b[0m", 10);
        screen.clear(&mut out);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .ends_with(&format!("\r{}\r", " ".repeat(10)))
        );
    }

    #[test]
    fn the_first_drawing_waits_half_a_second_then_ten_a_second() {
        let start = Instant::now();
        let mut pace = Pace::new(start);
        let at = |ms| start + Duration::from_millis(ms);
        assert!(!pace.due(at(0)));
        assert!(!pace.due(at(499)));
        assert!(pace.due(at(500)));
        assert!(!pace.due(at(599)));
        assert!(pace.due(at(600)));
        assert!(!pace.due(at(650)));
        assert!(pace.due(at(2000)));
    }

    #[test]
    fn lines_come_at_each_tenth_after_ten_seconds() {
        let mut steps = Steps::new();
        let at = |seconds| Duration::from_secs(seconds);
        assert!(!steps.due(45, at(9)));
        // the tenth reached when the ten seconds are up is the first line.
        assert!(steps.due(45, at(10)));
        assert!(!steps.due(49, at(11)));
        assert!(steps.due(50, at(12)));
        // a jump over several tenths prints one line.
        assert!(steps.due(87, at(20)));
        assert!(!steps.due(89, at(21)));
        assert!(steps.due(90, at(22)));
        assert!(!steps.due(100, at(23)));

        let mut quick = Steps::new();
        assert!(!quick.due(5, at(30)));
        assert!(quick.due(10, at(31)));
    }
}
