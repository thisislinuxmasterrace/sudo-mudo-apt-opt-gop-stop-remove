//! human terminal output. machine-readable stdout and log records bypass this module.

use std::fmt;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

// the output core of the next interface: per-stream decisions, glyphs, wrapping and the error shape.
// only the newest messages use it so far; a file that still has unused parts expects dead code.
pub(crate) mod error;
pub(crate) mod glyph;
pub(crate) mod paint;
pub(crate) mod stream;
mod terminal;
pub(crate) mod wrap;

// a heading is separated from earlier output by a blank line, but the first line of a stream is not blank.
static STDOUT_USED: AtomicBool = AtomicBool::new(false);
static STDERR_USED: AtomicBool = AtomicBool::new(false);

fn mark_used(stderr: bool) -> bool {
    let used = if stderr { &STDERR_USED } else { &STDOUT_USED };
    used.swap(true, Ordering::Relaxed)
}

/// text from the filesystem or a device is untrusted: raw control characters could hide or forge lines.
/// escapes control characters and bidi overrides; backslashes and other characters stay as they are.
pub(crate) fn shown_str(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            out.extend(ch.escape_default());
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn shown(path: &Path) -> String {
    shown_str(&path.to_string_lossy())
}

macro_rules! message {
    () => { $crate::ui::diagnostic($crate::ui::Tone::Plain, format_args!("")) };
    (plain, $($arg:tt)*) => { $crate::ui::diagnostic($crate::ui::Tone::Plain, format_args!($($arg)*)) };
    (info, $($arg:tt)*) => { $crate::ui::diagnostic($crate::ui::Tone::Info, format_args!($($arg)*)) };
    (warning, $($arg:tt)*) => { $crate::ui::diagnostic($crate::ui::Tone::Warning, format_args!($($arg)*)) };
    (success, $($arg:tt)*) => { $crate::ui::diagnostic($crate::ui::Tone::Success, format_args!($($arg)*)) };
    // what --i-know-what-i-am-doing let through: printed even when stderr carries only errors.
    (flag_warning, $($arg:tt)*) => { $crate::ui::flag_warning(format_args!($($arg)*)) };
}
pub(crate) use message;

macro_rules! failure {
    ($($arg:tt)*) => { $crate::ui::diagnostic($crate::ui::Tone::Error, format_args!($($arg)*)) };
}
pub(crate) use failure;

#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Plain,
    Heading,
    Info,
    Warning,
    Error,
    Success,
}

fn color_policy(terminal: bool, no_color: bool, dumb: bool) -> bool {
    terminal && !no_color && !dumb
}

fn colors(stderr: bool) -> bool {
    let terminal = if stderr {
        io::stderr().is_terminal()
    } else {
        io::stdout().is_terminal()
    };
    if !color_policy(
        terminal,
        std::env::var_os("NO_COLOR").is_some(),
        std::env::var_os("TERM").is_some_and(|term| term == "dumb"),
    ) {
        return false;
    }
    enable_colors(stderr)
}

#[cfg(not(windows))]
fn enable_colors(_stderr: bool) -> bool {
    true
}

#[cfg(windows)]
fn enable_colors(stderr: bool) -> bool {
    terminal::enable_vt(if stderr {
        stream::Stream::Stderr
    } else {
        stream::Stream::Stdout
    })
}

fn styled(text: &str, tone: Tone, color: bool) -> String {
    if !color {
        return text.to_owned();
    }
    let code = match tone {
        Tone::Plain => return text.to_owned(),
        Tone::Heading => "1;36",
        Tone::Info => "2",
        Tone::Warning => "33",
        Tone::Error => "1;31",
        Tone::Success => "32",
    };
    format!("\x1b[{code}m{text}\x1b[0m")
}

/// os error texts start with a capital and end with ` (os error N)`; the messages here are lowercase and
/// the number does not help a reader.
pub(crate) fn error_reason(error: &impl fmt::Display) -> String {
    const MARK: &str = " (os error ";
    let text = error.to_string();
    if !text.contains(MARK) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(MARK) {
        let tail = &rest[at + MARK.len()..];
        let Some(end) = tail
            .find(')')
            .filter(|&end| end > 0 && tail[..end].bytes().all(|b| b.is_ascii_digit() || b == b'-'))
        else {
            break;
        };
        let head = &rest[..at];
        let start = head.rfind(": ").map_or(0, |colon| colon + 2);
        out.push_str(&head[..start]);
        let reason = head[start..].trim_end_matches('.');
        let mut chars = reason.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_lowercase());
            out.push_str(chars.as_str());
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

fn write_stderr(text: &str, tone: Tone) {
    mark_used(true);
    let _ = writeln!(io::stderr().lock(), "{}", styled(text, tone, colors(true)));
}

pub(crate) fn diagnostic(tone: Tone, args: fmt::Arguments<'_>) {
    if errors_only() && !matches!(tone, Tone::Error) {
        return;
    }
    write_stderr(&args.to_string(), tone);
}

/// the warning of a refusal that `--i-know-what-i-am-doing` lifted. the flag promises that it
/// always warns, so this line is kept when stderr carries only errors.
pub(crate) fn flag_warning(args: fmt::Arguments<'_>) {
    write_stderr(&args.to_string(), Tone::Warning);
}

/// `warning: <text>` on stderr, only the label painted. `always` keeps it when stderr carries
/// errors only: what `--i-know-what-i-am-doing` let through is always told.
pub(crate) fn warning(text: &str, always: bool) {
    if errors_only() && !always {
        return;
    }
    mark_used(true);
    let label = paint::paint("warning:", paint::Paint::Warn, colors(true));
    let _ = writeln!(io::stderr().lock(), "{label} {text}");
}

/// a label that asks for attention, such as `still there:`, painted for stderr.
pub(crate) fn attention_label(label: &str) -> String {
    paint::paint(label, paint::Paint::Warn, colors(true))
}

/// `<label> <text>` on stderr with only the label painted; left out when stderr carries errors
/// only.
pub(crate) fn attention(label: &str, text: &str) {
    if errors_only() {
        return;
    }
    mark_used(true);
    let _ = writeln!(io::stderr().lock(), "{} {text}", attention_label(label));
}

/// prints `error` in the `error:`/`note:`/`help:` shape on stderr and records it for the json
/// document under `code` and `path`, with its plain text as the message.
pub(crate) fn refusal(code: crate::document::Code, path: Option<&Path>, error: &error::Error) {
    let message = error.what.to_string();
    match error.help.as_ref().map(error::Help::plain) {
        Some(help) => crate::document::error_with_help(code, path, message, help),
        None => crate::document::error(code, path, message),
    }
    print_error(error);
}

/// prints `error` in the `error:`/`note:`/`help:` shape on stderr without recording it: it is
/// recorded already, or the document has no entry for it. errors are printed in every mode.
pub(crate) fn print_error(error: &error::Error) {
    mark_used(true);
    let text = error.render(&stream::Output::probe(stream::Stream::Stderr));
    let _ = io::stderr().lock().write_all(text.as_bytes());
}

/// the `note:` under the error just printed: why it happened. it belongs to the error, so it is
/// kept when stderr carries only errors, and like a note it has no color.
pub(crate) fn error_note(text: &str) {
    write_stderr(&format!("  note: {text}"), Tone::Plain);
}

static ERRORS_ONLY: AtomicBool = AtomicBool::new(false);

/// with `--json` and no question to ask, the document says what the human lines would: stderr
/// keeps the errors and nothing else.
pub(crate) fn set_errors_only(on: bool) {
    ERRORS_ONLY.store(on, Ordering::Relaxed);
}

pub(crate) fn errors_only() -> bool {
    ERRORS_ONLY.load(Ordering::Relaxed)
}

/// prints an error in the `error:`/`help:` shape on stderr, records it for the json document
/// under `code` and gives its exit code.
pub(crate) fn report(code: crate::document::Code, error: &error::Error) -> std::process::ExitCode {
    refusal(code, None, error);
    std::process::ExitCode::from(error.code)
}

pub(crate) fn section(title: &str, stderr: bool) {
    if stderr && errors_only() {
        return;
    }
    let gap = if mark_used(stderr) { "\n" } else { "" };
    let title = styled(title, Tone::Heading, colors(stderr));
    if stderr {
        let _ = writeln!(io::stderr().lock(), "{gap}{title}");
    } else {
        let _ = writeln!(io::stdout().lock(), "{gap}{title}");
    }
}

pub(crate) fn stdout_line(args: fmt::Arguments<'_>) {
    mark_used(false);
    let _ = writeln!(io::stdout().lock(), "{args}");
}

/// a question on stderr, in bold like every question; the cursor stays after it for the answer.
pub(crate) fn prompt(text: &str) {
    mark_used(true);
    let mut out = io::stderr().lock();
    let _ = write!(
        out,
        "{}",
        paint::paint(text, paint::Paint::Bold, colors(true))
    );
    let _ = out.flush();
}

/// lines already laid out for `stream` (`card::render`). stderr leaves them out when it carries
/// errors only.
pub(crate) fn block(stream: stream::Stream, text: &str) {
    let stderr = stream == stream::Stream::Stderr;
    if text.is_empty() || (stderr && errors_only()) {
        return;
    }
    mark_used(stderr);
    if stderr {
        let _ = io::stderr().lock().write_all(text.as_bytes());
    } else {
        let _ = io::stdout().lock().write_all(text.as_bytes());
    }
}

/// `1,291`: a count with a comma between each group of three digits.
pub(crate) fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// `1 file`, `1,204 files`: like `count`, with the number grouped.
pub(crate) fn count_grouped(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", grouped(n), if n == 1 { one } else { many })
}

pub(crate) fn stderr_colors() -> bool {
    colors(true)
}

pub(crate) fn progress(text: &str, color: bool) -> String {
    mark_used(true);
    styled(text, Tone::Heading, color)
}

/// `1 pass`, `3 passes`: a count with its noun in the right number.
pub(crate) fn count(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// the notes before an erase. under a heading they are indented like the other sections.
pub(crate) fn risks(notes: &[String], heading: bool) {
    if notes.is_empty() || errors_only() {
        return;
    }
    if heading {
        section("risks", true);
    }
    let indent = if heading { "  " } else { "" };
    for note in notes {
        write_stderr(&format!("{indent}{note}"), Tone::Warning);
    }
}

/// the last line of a path erase. one target is named; several are counted.
pub(crate) fn result(
    targets: &[PathBuf],
    erased: usize,
    kept: usize,
    failed: bool,
    quiet: bool,
    heading: bool,
) {
    if (quiet || errors_only()) && !failed {
        return;
    }
    if heading {
        section("result", true);
    }
    // windows can accept deletion queued for reboot; successful handling is not immediate removal.
    let action = if cfg!(windows) { "processed" } else { "erased" };
    let total = targets.len() as u64;
    let (text, tone) = if failed {
        (
            format!(
                "incomplete: {erased} of {} {action}, see the errors above",
                count(total, "target", "targets")
            ),
            Tone::Error,
        )
    } else if kept == 0 {
        let what = match targets {
            [only] => shown(only),
            _ => count(total, "target", "targets"),
        };
        (format!("{action} {what}"), Tone::Success)
    } else {
        (
            format!(
                "{action} {}; {} kept because of --exclude",
                count(erased as u64, "target", "targets"),
                kept
            ),
            Tone::Success,
        )
    };
    write_stderr(&text, tone);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_escapes_control_and_bidi_characters() {
        assert_eq!(shown_str("a\nb\rc\td"), "a\\nb\\rc\\td");
        assert_eq!(shown_str("\x1b[2K\x7f\u{85}"), "\\u{1b}[2K\\u{7f}\\u{85}");
        assert_eq!(shown_str("\u{202e}x\u{2066}"), "\\u{202e}x\\u{2066}");
        assert_eq!(shown(Path::new("dir\nfile")), "dir\\nfile");
    }

    #[test]
    fn shown_keeps_ordinary_text() {
        assert_eq!(shown_str(r"C:\dir\file"), r"C:\dir\file");
        assert_eq!(
            shown_str("naïve 👨\u{200d}👩 файл"),
            "naïve 👨\u{200d}👩 файл"
        );
    }

    #[test]
    fn colors_require_a_terminal_and_respect_opt_outs() {
        assert!(color_policy(true, false, false));
        assert!(!color_policy(false, false, false));
        assert!(!color_policy(true, true, false));
        assert!(!color_policy(true, false, true));
        assert!(!color_policy(true, true, true));
    }

    #[cfg(windows)]
    #[test]
    fn colors_stay_off_for_a_redirected_console_stream() {
        // a redirected handle has no console mode to read, so nothing is switched on. the test skips a
        // real console, where the call would turn on escape sequences as a colored run does.
        for stderr in [false, true] {
            let terminal = if stderr {
                io::stderr().is_terminal()
            } else {
                io::stdout().is_terminal()
            };
            if !terminal {
                assert!(!enable_colors(stderr));
            }
        }
    }

    #[test]
    fn plain_output_preserves_messages_and_styling_resets() {
        let text = &format!("{}: file: permission denied", crate::NAME);
        assert_eq!(styled(text, Tone::Error, false), *text);
        assert_eq!(
            styled(text, Tone::Error, true),
            format!("\x1b[1;31m{text}\x1b[0m")
        );
    }

    #[test]
    fn os_error_numbers_are_dropped_and_the_reason_is_lowercase() {
        let path = "Some/Path (os error 2)";
        assert_eq!(
            format!(
                "{}: {path}: {}",
                crate::NAME,
                error_reason(&"No such file or directory (os error 2)")
            ),
            format!(
                "{}: Some/Path (os error 2): no such file or directory",
                crate::NAME
            )
        );
        assert_eq!(
            error_reason(&"Access is denied. (os error 5); the rest was kept"),
            "access is denied; the rest was kept"
        );
        assert_eq!(error_reason(&"x (os error y)"), "x (os error y)");
        assert_eq!(error_reason(&"plain text"), "plain text");
    }

    #[test]
    fn counts_use_the_right_number() {
        assert_eq!(count(1, "pass", "passes"), "1 pass");
        assert_eq!(count(0, "file", "files"), "0 files");
        assert_eq!(count(3, "pass", "passes"), "3 passes");
        assert_eq!(count_grouped(1, "file", "files"), "1 file");
        assert_eq!(count_grouped(1204, "file", "files"), "1,204 files");
    }

    #[test]
    fn large_numbers_are_grouped_by_three_digits() {
        for (n, text) in [
            (0, "0"),
            (999, "999"),
            (1000, "1,000"),
            (12345, "12,345"),
            (1_291_000, "1,291,000"),
            (u64::MAX, "18,446,744,073,709,551,615"),
        ] {
            assert_eq!(grouped(n), text);
        }
    }

    #[test]
    fn all_terminal_tones_match_golden_sequences() {
        let tones = [
            Tone::Heading,
            Tone::Info,
            Tone::Warning,
            Tone::Error,
            Tone::Success,
        ];
        let actual = tones.map(|tone| styled("text", tone, true)).join("\n");
        assert_eq!(
            actual,
            "\x1b[1;36mtext\x1b[0m\n\x1b[2mtext\x1b[0m\n\x1b[33mtext\x1b[0m\n\x1b[1;31mtext\x1b[0m\n\x1b[32mtext\x1b[0m"
        );
        assert!(
            tones
                .into_iter()
                .all(|tone| styled("text", tone, false) == "text")
        );
    }
}
