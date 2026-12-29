//! the lines that take the place of the progress bar when a run ends: the result in the past tense,
//! or one `not finished:` or `interrupted:` line with the counts of what was done and one `help:`.

use std::path::Path;
use std::time::Duration;

use crate::card::layout::{Line, Span, label, whole, words};
use crate::erase::Tally;
use crate::progress::render;
use crate::ui::paint::Paint;
use crate::ui::{count_grouped, grouped, shown};

/// ` in 11 s`, or nothing for a run under a second.
fn took(elapsed: Duration) -> String {
    render::took(elapsed)
        .map(|took| format!(" in {took}"))
        .unwrap_or_default()
}

fn help(text: &str) -> Line {
    Line::item(
        2,
        vec![label("help:", Paint::Cmd), words(format!(" {text}"))],
    )
}

fn erased_of(done: u64, entries: u64) -> String {
    format!(
        " erased {} of {}",
        grouped(done),
        count_grouped(entries, "entry", "entries")
    )
}

/// `erased 1 directory (1,291 entries, 2.3 gib) in 11 s`: what the question asked about, done.
/// `action` is the question's `erase …`. once `--exclude` kept directories, the question's targets
/// were not all removed, so the line counts entries instead: `erased 3 of 4 entries in 2 s; 1
/// directory kept because of --exclude`, out of the run's `entries`.
pub(super) fn erased(action: &str, elapsed: Duration, entries: u64, tally: &Tally) -> Vec<Line> {
    if tally.holding_excluded == 0 {
        let what = action.strip_prefix("erase ").unwrap_or(action);
        return vec![Line::item(
            0,
            vec![
                label("erased", Paint::Ok),
                words(format!(" {what}{}", took(elapsed))),
            ],
        )];
    }
    let kept = format!(
        "{} kept because of --exclude",
        count_grouped(tally.holding_excluded, "directory", "directories")
    );
    let done = tally.erased + tally.removed;
    if done == 0 {
        return vec![Line::text(0, format!("nothing was erased: {kept}"))];
    }
    vec![Line::item(
        0,
        vec![
            label("erased", Paint::Ok),
            words(format!(
                " {} of {}{}; {kept}",
                grouped(done),
                count_grouped(entries, "entry", "entries"),
                took(elapsed)
            )),
        ],
    )]
}

/// `read back: 3 files matched` under the result of a `--read-back` run. where the file's cache was
/// not dropped first (macos, windows), the bytes most likely came from the cache that the overwrite
/// filled, not from the disk, and the line says so.
pub(super) fn read_back(matched: u64, cache_dropped: bool) -> Line {
    let mut text = format!(
        "read back: {} matched",
        count_grouped(matched, "file", "files")
    );
    if !cache_dropped {
        text.push_str(", most likely from the cache, not the disk");
    }
    Line::text(2, text)
}

/// `not finished: erased 1,286 of 1,291 entries; kept 1 file and the 4 directories that hold it`,
/// with the advice for a disk that reported an i/o error.
pub(super) fn not_finished(entries: u64, tally: &Tally, disk_error: bool) -> Vec<Line> {
    let mut text = erased_of(tally.erased + tally.removed, entries);
    if tally.failed > 0 {
        let (one, many) = if tally.failed_files == tally.failed {
            ("file", "files")
        } else {
            ("entry", "entries")
        };
        text.push_str(&format!(
            "; kept {}",
            count_grouped(tally.failed, one, many)
        ));
        let it = if tally.failed == 1 { "it" } else { "them" };
        match tally.holding {
            0 => {}
            1 => text.push_str(&format!(" and the directory that holds {it}")),
            n => text.push_str(&format!(
                " and the {} directories that hold {it}",
                grouped(n)
            )),
        }
    }
    if tally.holding_excluded > 0 {
        text.push_str(&format!(
            "; {} kept because of --exclude",
            count_grouped(tally.holding_excluded, "directory", "directories")
        ));
    }
    let mut lines = vec![Line::item(
        0,
        vec![label("not finished:", Paint::Bold), words(text)],
    )];
    if disk_error {
        lines.push(help(
            "the disk reported an i/o error; check its health first",
        ));
    }
    lines
}

/// `interrupted: erased 412 of 1,291 entries; blobs/1c9e.pack may be partly overwritten and is
/// kept; the rest is untouched`. `file` is the entry that was being written.
pub(super) fn interrupted(
    entries: u64,
    done: u64,
    file: Option<&str>,
    earlier_failure: bool,
) -> Vec<Line> {
    let mut spans: Vec<Span> = vec![label("interrupted:", Paint::Bold)];
    let mut reached = done;
    match file {
        Some(file) => {
            spans.push(words(format!("{}; ", erased_of(done, entries))));
            spans.push(whole(file));
            spans.push(words(" may be partly overwritten and is kept"));
            reached += 1;
        }
        None => spans.push(words(erased_of(done, entries))),
    }
    if reached < entries && !earlier_failure {
        spans.push(words("; the rest is untouched"));
    }
    vec![
        Line::item(0, spans),
        help("review remaining paths with -n and use a new log if needed"),
    ]
}

/// an interrupt between two targets: `path` and the ones after it were not touched.
pub(super) fn not_started(entries: u64, done: u64, path: &Path) -> Vec<Line> {
    vec![
        Line::item(
            0,
            vec![
                label("interrupted:", Paint::Bold),
                words(format!("{}; ", erased_of(done, entries))),
                whole(shown(path)),
                words(" and the paths after it are untouched"),
            ],
        ),
        help("review remaining paths with -n and use a new log if needed"),
    ]
}

/// `erased the free space of /home: 212 gib written in 23 min 18 s; temporary files removed`.
pub(super) fn free_space(dir: &Path, written: u64, elapsed: Duration) -> Vec<Line> {
    vec![Line::item(
        0,
        vec![
            label("erased", Paint::Ok),
            words(" the free space of "),
            whole(shown(dir)),
            words(format!(
                ": {} written{}; temporary files removed",
                crate::preview::human_bytes(written),
                took(elapsed)
            )),
        ],
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::stream::{ColorChoice, Env, Output};

    fn text(lines: &[Line], width: Option<usize>, color: bool) -> String {
        let choice = if color {
            ColorChoice::Always
        } else {
            ColorChoice::Never
        };
        crate::card::render(
            lines,
            &Output::decide(choice, &Env::default(), width.is_some(), width),
        )
    }

    #[test]
    fn the_result_repeats_the_question_in_the_past_tense() {
        let action = "erase 1 directory (1,291 entries, 2.3 gib)";
        let whole = Tally {
            erased: 1200,
            removed: 91,
            ..Tally::default()
        };
        assert_eq!(
            text(
                &erased(action, Duration::from_millis(11_400), 1291, &whole),
                Some(80),
                true
            ),
            "\x1b[32merased\x1b[0m 1 directory (1,291 entries, 2.3 gib) in 11 s\n"
        );
        let file = Tally {
            erased: 1,
            ..Tally::default()
        };
        assert_eq!(
            text(
                &erased(
                    "erase 1 file (2.1 mib)",
                    Duration::from_millis(300),
                    1,
                    &file
                ),
                None,
                false
            ),
            "erased 1 file (2.1 mib)\n"
        );
    }

    #[test]
    fn the_read_back_line_says_when_the_cache_was_not_dropped() {
        assert_eq!(
            text(&[read_back(3, true)], None, false),
            "  read back: 3 files matched\n"
        );
        assert_eq!(
            text(&[read_back(1, false)], None, false),
            "  read back: 1 file matched, most likely from the cache, not the disk\n"
        );
    }

    #[test]
    fn directories_kept_by_exclude_turn_the_result_into_entry_counts() {
        // a tree of a.txt and b.log under --exclude '*.log': a.txt is erased, the tree is kept.
        let some = Tally {
            erased: 1,
            kept: 2,
            holding_excluded: 1,
            ..Tally::default()
        };
        assert_eq!(
            text(
                &erased(
                    "erase 1 directory (2 entries, 14 bytes)",
                    Duration::from_millis(2500),
                    2,
                    &some
                ),
                None,
                false
            ),
            "erased 1 of 2 entries in 2 s; 1 directory kept because of --exclude\n"
        );
        let none = Tally {
            kept: 3,
            holding_excluded: 2,
            ..Tally::default()
        };
        assert_eq!(
            text(
                &erased(
                    "erase 1 directory (2 entries, 0 bytes)",
                    Duration::ZERO,
                    2,
                    &none
                ),
                None,
                false
            ),
            "nothing was erased: 2 directories kept because of --exclude\n"
        );
    }

    #[test]
    fn not_finished_counts_what_was_kept_and_why() {
        let tally = Tally {
            erased: 1200,
            removed: 86,
            failed: 1,
            failed_files: 1,
            kept: 4,
            holding: 4,
            ..Tally::default()
        };
        assert_eq!(
            text(&not_finished(1291, &tally, true), Some(80), false),
            "not finished: erased 1,286 of 1,291 entries; kept 1 file and the 4 directories\n  that hold it\n  help: the disk reported an i/o error; check its health first\n"
        );
        let mixed = Tally {
            failed: 2,
            failed_files: 1,
            holding: 1,
            ..Tally::default()
        };
        assert_eq!(
            text(&not_finished(3, &mixed, false), None, false),
            "not finished: erased 0 of 3 entries; kept 2 entries and the directory that holds them\n"
        );
    }

    #[test]
    fn interrupted_names_the_file_that_may_be_partly_overwritten() {
        let earlier = text(&interrupted(3, 0, Some("second"), true), None, false);
        assert!(earlier.contains("second"));
        assert!(!earlier.contains("untouched"));
        assert_eq!(
            text(
                &interrupted(1291, 412, Some("blobs/1c9e.pack"), false),
                Some(80),
                false
            ),
            "interrupted: erased 412 of 1,291 entries; blobs/1c9e.pack may be partly\n  overwritten and is kept; the rest is untouched\n  help: review remaining paths with -n and use a new log if needed\n"
        );
        assert_eq!(
            text(&interrupted(1, 0, Some("big.bin"), false), None, false),
            "interrupted: erased 0 of 1 entry; big.bin may be partly overwritten and is kept\n  help: review remaining paths with -n and use a new log if needed\n"
        );
        assert_eq!(
            text(&interrupted(5, 2, None, false), None, true),
            "\x1b[1minterrupted:\x1b[0m erased 2 of 5 entries; the rest is untouched\n  \x1b[36mhelp:\x1b[0m review remaining paths with -n and use a new log if needed\n"
        );
        assert_eq!(
            text(&not_started(3, 1, Path::new("/tmp/b")), None, false),
            "interrupted: erased 1 of 3 entries; /tmp/b and the paths after it are untouched\n  help: review remaining paths with -n and use a new log if needed\n"
        );
    }

    #[test]
    fn the_free_space_result_says_what_was_written_and_cleaned() {
        assert_eq!(
            text(
                &free_space(Path::new("/home"), 212 << 30, Duration::from_secs(1398)),
                Some(80),
                false
            ),
            "erased the free space of /home: 212.0 gib written in 23 min 18 s; temporary\n  files removed\n"
        );
    }
}
