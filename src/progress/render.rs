//! the text of the live lines and of the times in the lines that replace them, from numbers alone:
//! no clock and no terminal. the callers pass the elapsed time and the width, so every layout can be
//! checked without waiting.

use std::time::Duration;

use crate::ui::count_grouped;
use crate::ui::glyph::{Glyph, Glyphs};
use crate::ui::width::{self, columns};

/// below this width no live line is drawn at all.
pub(crate) const MIN_COLUMNS: usize = 15;
/// the time left is a guess until the speed has settled.
const LEFT_AFTER: Duration = Duration::from_secs(3);
/// the bar's width when the file name takes the rest of the line, and its range without the name.
/// the speed goes before the bar gets narrower than with the name.
const BAR_WITH_NAME: usize = 12;
const BAR_MIN: usize = BAR_WITH_NAME;
const BAR_MAX: usize = 14;
/// a name shorter than this says nothing useful once its middle is cut out.
const NAME_MIN: usize = 10;
const GAP: &str = "  ";

/// what the bar shows at one moment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Snapshot<'a> {
    /// `erasing` or `erasing free space`.
    pub(crate) label: &'a str,
    pub(crate) done: u64,
    /// the bytes the run expects to write; unknown for a fill whose free space could not be read.
    pub(crate) total: Option<u64>,
    pub(crate) elapsed: Duration,
    /// the entry being written, already relative to its target.
    pub(crate) name: Option<&'a str>,
}

const UNITS: [&str; 5] = ["bytes", "kib", "mib", "gib", "tib"];

/// the unit `bytes` reads best in, and its size.
fn unit_of(bytes: u64) -> (usize, f64) {
    let mut unit = 0;
    let mut size = 1.0f64;
    while unit < UNITS.len() - 1 && bytes as f64 >= size * 1024.0 {
        size *= 1024.0;
        unit += 1;
    }
    (unit, size)
}

/// `bytes` in `unit`: one decimal below ten, whole numbers above, so the line stays short.
fn number(bytes: u64, (unit, size): (usize, f64)) -> String {
    let value = bytes as f64 / size;
    if unit == 0 {
        format!("{bytes}")
    } else if value < 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    }
}

/// `2.3 gib`, `212 gib`, `512 bytes`: an amount in its own unit.
pub(crate) fn amount(bytes: u64) -> String {
    let unit = unit_of(bytes);
    if unit.0 == 0 {
        return count_grouped(bytes, "byte", "bytes");
    }
    format!("{} {}", number(bytes, unit), UNITS[unit.0])
}

/// `1.4/2.3 gib` in the bar, `87 of 212 gib` in a progress line: both in the unit of the total.
fn done_of(done: u64, total: u64, between: &str) -> String {
    let unit = unit_of(total);
    format!(
        "{}{between}{} {}",
        number(done, unit),
        number(total, unit),
        UNITS[unit.0]
    )
}

/// whole percent of `total`, never above 100. a total of zero is finished.
pub(crate) fn percent(done: u64, total: u64) -> u64 {
    if total == 0 {
        return 100;
    }
    let percent = u128::from(done.min(total)) * 100 / u128::from(total);
    u64::try_from(percent).unwrap_or(100)
}

/// `152 mib/s`, once there is something to divide.
fn speed(done: u64, elapsed: Duration) -> Option<String> {
    let seconds = elapsed.as_secs_f64();
    (done > 0 && seconds > 0.0).then(|| format!("{}/s", amount((done as f64 / seconds) as u64)))
}

/// `0:04 left`, after the speed has had a few seconds to settle.
fn left(done: u64, total: Option<u64>, elapsed: Duration) -> Option<String> {
    let total = total?;
    if elapsed < LEFT_AFTER || done == 0 || done >= total {
        return None;
    }
    let seconds = (total - done) as f64 * elapsed.as_secs_f64() / done as f64;
    Some(format!("{} left", clock(seconds.ceil() as u64)))
}

/// `0:04`, `13:40`, `1:02:03`.
pub(crate) fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// `11 s`, `23 min 18 s`, `2 h 5 min` for the result line; nothing under a second, when the time
/// says nothing.
pub(crate) fn took(elapsed: Duration) -> Option<String> {
    let seconds = elapsed.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (hours, minutes, seconds) {
        (0, 0, 0) => None,
        (0, 0, seconds) => Some(format!("{seconds} s")),
        (0, minutes, seconds) => Some(format!("{minutes} min {seconds} s")),
        (hours, minutes, _) => Some(format!("{hours} h {minutes} min")),
    }
}

/// `text` within `max` columns, its middle replaced by the ellipsis: `old-api/.../7f3a.pack`. the
/// end is kept a little longer than the start, because the file name is there. a wide character
/// that does not fit the start leaves its room to the end.
fn middle(text: &str, max: usize, glyphs: Glyphs) -> String {
    if columns(text) <= max {
        return text.to_owned();
    }
    let ellipsis = glyphs.get(Glyph::Ellipsis);
    let room = max.saturating_sub(columns(ellipsis));
    let start = width::head(text, room / 2);
    let end = width::tail(text, room - columns(start));
    format!("{start}{ellipsis}{end}")
}

/// the first `max` columns of `text`.
fn cut(text: &str, max: usize) -> String {
    width::head(text, max).to_owned()
}

/// the bar line for a terminal `width` columns wide, or none below the minimum. the line stays one
/// column short of the edge, so the terminal never wraps it. fields go in this order when they do
/// not fit: the name, the speed, the bar; only then is the rest cut.
pub(crate) fn bar_line(snapshot: &Snapshot<'_>, width: usize, glyphs: Glyphs) -> Option<String> {
    if width < MIN_COLUMNS {
        return None;
    }
    let max = width - 1;
    let label = snapshot.label;
    let (percent, amount_text) = match snapshot.total {
        Some(total) => (
            Some(format!("{}%", percent(snapshot.done, total))),
            done_of(snapshot.done, total, "/"),
        ),
        None => (None, amount(snapshot.done)),
    };
    let speed = speed(snapshot.done, snapshot.elapsed);
    let left = left(snapshot.done, snapshot.total, snapshot.elapsed);
    let bar = |cells: usize| {
        snapshot
            .total
            .map(|total| glyphs.bar(snapshot.done, total, cells))
    };
    // the fields after the bar, with or without the speed.
    let tail = |with_speed: bool| -> Vec<String> {
        percent
            .iter()
            .cloned()
            .chain([amount_text.clone()])
            .chain(speed.clone().filter(|_| with_speed))
            .chain(left.clone())
            .collect()
    };
    let join = |parts: Vec<String>| parts.join(GAP);

    // every field, the name cut in the middle to what is left.
    if let Some(name) = snapshot.name.filter(|name| !name.is_empty()) {
        let mut parts = vec![label.to_owned()];
        parts.extend(bar(BAR_WITH_NAME));
        parts.extend(tail(true));
        let used = columns(&join(parts.clone())) + GAP.len();
        if max >= used + NAME_MIN {
            parts.push(middle(name, max - used, glyphs));
            return Some(join(parts));
        }
    }
    // without the name, then without the speed: the bar takes the room that is left.
    for with_speed in [true, false] {
        let rest = tail(with_speed);
        if snapshot.total.is_none() {
            let line = join([vec![label.to_owned()], rest].concat());
            if columns(&line) <= max {
                return Some(line);
            }
            continue;
        }
        let fixed = columns(&join([vec![label.to_owned()], rest.clone()].concat())) + GAP.len();
        if max >= fixed + BAR_MIN {
            let cells = (max - fixed).min(BAR_MAX);
            let mut parts = vec![label.to_owned()];
            parts.extend(bar(cells));
            parts.extend(rest);
            return Some(join(parts));
        }
    }
    // without the bar, the label sticks to the percent, then the end is cut.
    let line = format!("{label} {}", join(tail(false)));
    Some(cut(line.trim_end(), max))
}

/// the spinner line of the probes, or none below the minimum width; cut to one column short of
/// the edge.
pub(crate) fn spinner_line(
    entries: u64,
    frame: usize,
    width: usize,
    glyphs: Glyphs,
) -> Option<String> {
    if width < MIN_COLUMNS {
        return None;
    }
    let line = format!(
        "{} checking {} and nearby copies",
        glyphs.spinner(frame),
        count_grouped(entries, "entry", "entries")
    );
    Some(cut(&line, width - 1))
}

/// the line printed at each tenth of a long run without a terminal:
/// `progress: 40% 87 of 212 gib, 152 mib/s, 13:40 left`.
pub(crate) fn step_line(done: u64, total: u64, elapsed: Duration) -> String {
    let mut line = format!(
        "progress: {}% {}",
        percent(done, total),
        done_of(done, total, " of ")
    );
    for part in [speed(done, elapsed), left(done, Some(total), elapsed)]
        .into_iter()
        .flatten()
    {
        line.push_str(", ");
        line.push_str(&part);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;

    fn mockup(name: Option<&str>) -> Snapshot<'_> {
        // 1.4 of 2.3 gib after 7 s: 61%, 210 mib/s, 4 s left, as in the interface mockup.
        Snapshot {
            label: "erasing",
            done: 1470 * MIB,
            total: Some(2355 * MIB),
            elapsed: Duration::from_secs(7),
            name,
        }
    }

    #[test]
    fn eighty_columns_show_every_field_like_the_mockup() {
        let line = bar_line(&mockup(Some("blobs/7f3a.pack")), 80, Glyphs::new(true)).unwrap();
        assert_eq!(
            line,
            "erasing  ━━━━━━━─────  62%  1.4/2.3 gib  210 mib/s  0:05 left  blobs/7f3a.pack"
        );
        let ascii = bar_line(&mockup(Some("blobs/7f3a.pack")), 80, Glyphs::new(false)).unwrap();
        assert_eq!(
            ascii,
            "erasing  [######----]  62%  1.4/2.3 gib  210 mib/s  0:05 left  blobs/7f3a.pack"
        );
        assert!(ascii.is_ascii());
    }

    #[test]
    fn fields_go_in_order_name_speed_bar() {
        let glyphs = Glyphs::new(false);
        let long = "old-api/blobs/7f3a.pack";
        let at = |width| bar_line(&mockup(Some(long)), width, glyphs).unwrap();
        // the name is cut in the middle first, its end kept.
        assert_eq!(
            at(78),
            "erasing  [######----]  62%  1.4/2.3 gib  210 mib/s  0:05 left  old-a...a.pack"
        );
        // then it goes, and the bar takes its room.
        assert_eq!(
            at(66),
            "erasing  [#######-----]  62%  1.4/2.3 gib  210 mib/s  0:05 left"
        );
        // then the speed.
        assert_eq!(
            at(60),
            "erasing  [#######-----]  62%  1.4/2.3 gib  0:05 left"
        );
        // then the bar, and the label sticks to the percent.
        assert_eq!(at(40), "erasing 62%  1.4/2.3 gib  0:05 left");
        // then the end is cut.
        assert_eq!(at(20), "erasing 62%  1.4/2.");
        assert_eq!(at(15).chars().count(), 14);
        assert_eq!(bar_line(&mockup(Some(long)), 14, glyphs), None);
        for width in 15..120 {
            let line = bar_line(&mockup(Some(long)), width, glyphs).unwrap();
            assert!(line.chars().count() < width, "{line:?} at {width}");
        }
    }

    #[test]
    fn the_time_left_waits_for_three_seconds_of_data() {
        let mut early = mockup(None);
        early.elapsed = Duration::from_millis(2900);
        let line = bar_line(&early, 80, Glyphs::new(false)).unwrap();
        assert!(!line.contains("left"), "{line}");
        assert!(line.contains("mib/s"), "{line}");
        let mut start = early;
        start.done = 0;
        start.elapsed = Duration::ZERO;
        assert_eq!(
            bar_line(&start, 80, Glyphs::new(false)).unwrap(),
            "erasing  [------------]  0%  0.0/2.3 gib"
        );
    }

    #[test]
    fn without_a_total_the_fill_shows_what_it_wrote() {
        let fill = Snapshot {
            label: "erasing free space",
            done: 87 * GIB,
            total: None,
            elapsed: Duration::from_secs(600),
            name: None,
        };
        assert_eq!(
            bar_line(&fill, 80, Glyphs::new(true)).unwrap(),
            "erasing free space  87 gib  148 mib/s"
        );
        let measured = Snapshot {
            total: Some(212 * GIB),
            ..fill
        };
        assert_eq!(
            bar_line(&measured, 80, Glyphs::new(true)).unwrap(),
            "erasing free space  ━━━━━─────────  41%  87/212 gib  148 mib/s  14:23 left"
        );
    }

    #[test]
    fn the_middle_of_a_long_name_is_cut() {
        let ascii = Glyphs::new(false);
        assert_eq!(
            middle("old-api/blobs/7f3a.pack", 23, ascii),
            "old-api/blobs/7f3a.pack"
        );
        assert_eq!(
            middle("old-api/blobs/7f3a.pack", 21, ascii),
            "old-api/b...7f3a.pack"
        );
        assert_eq!(
            middle("old-api/blobs/7f3a.pack", 12, Glyphs::new(true)),
            "old-a…a.pack"
        );
        assert_eq!(middle("name", 3, ascii).chars().count(), 3);
    }

    #[test]
    fn wide_names_are_measured_in_columns() {
        let name = "資料/税金2019年度の申告書.pdf";
        // the start leaves the column a wide character would not fit in to the end.
        assert_eq!(middle(name, 14, Glyphs::new(true)), "資料/…告書.pdf");
        // where neither side has room for one more wide character, a column stays empty.
        assert_eq!(middle(name, 13, Glyphs::new(true)), "資料/…書.pdf");
        assert_eq!(columns(&middle(name, 13, Glyphs::new(true))), 12);
        // a decomposed accent stays with its letter.
        assert_eq!(
            middle(
                "re\u{301}sume\u{301}-final-draft.txt",
                7,
                Glyphs::new(false)
            ),
            "re\u{301}...xt"
        );
        for glyphs in [Glyphs::new(true), Glyphs::new(false)] {
            for width in 15..120 {
                let line = bar_line(&mockup(Some(name)), width, glyphs).unwrap();
                assert!(columns(&line) < width, "{line:?} at {width}");
            }
        }
        assert_eq!(
            bar_line(&mockup(Some(name)), 120, Glyphs::new(false)).unwrap(),
            format!("erasing  [######----]  62%  1.4/2.3 gib  210 mib/s  0:05 left  {name}")
        );
    }

    #[test]
    fn the_spinner_counts_entries_within_the_width() {
        let unicode = Glyphs::new(true);
        assert_eq!(
            spinner_line(1291, 4, 80, unicode).unwrap(),
            "⠼ checking 1,291 entries and nearby copies"
        );
        assert_eq!(
            spinner_line(1, 0, 80, Glyphs::new(false)).unwrap(),
            "| checking 1 entry and nearby copies"
        );
        assert_eq!(
            spinner_line(1291, 1, 20, unicode).unwrap(),
            "⠙ checking 1,291 en"
        );
        assert_eq!(spinner_line(1291, 1, 14, unicode), None);
    }

    #[test]
    fn a_progress_line_names_percent_amounts_speed_and_time_left() {
        let elapsed = Duration::from_secs(600);
        assert_eq!(
            step_line(87 * GIB, 212 * GIB, elapsed),
            "progress: 41% 87 of 212 gib, 148 mib/s, 14:23 left"
        );
        assert_eq!(
            step_line(0, 4 * MIB, Duration::ZERO),
            "progress: 0% 0.0 of 4.0 mib"
        );
    }

    #[test]
    fn amounts_and_times_read_short() {
        assert_eq!(amount(0), "0 bytes");
        assert_eq!(amount(1), "1 byte");
        assert_eq!(amount(1023), "1,023 bytes");
        assert_eq!(amount(1536), "1.5 kib");
        assert_eq!(amount(212 * GIB), "212 gib");
        assert_eq!(done_of(300, 900, "/"), "300/900 bytes");
        assert_eq!(percent(5, 0), 100);
        assert_eq!(percent(u64::MAX, 7), 100);
        assert_eq!(percent(1, 3), 33);
        assert_eq!(clock(4), "0:04");
        assert_eq!(clock(820), "13:40");
        assert_eq!(clock(3723), "1:02:03");
        assert_eq!(took(Duration::from_millis(999)), None);
        assert_eq!(took(Duration::from_millis(11_400)), Some("11 s".to_owned()));
        assert_eq!(
            took(Duration::from_secs(1398)),
            Some("23 min 18 s".to_owned())
        );
        assert_eq!(
            took(Duration::from_secs(7530)),
            Some("2 h 5 min".to_owned())
        );
    }
}
