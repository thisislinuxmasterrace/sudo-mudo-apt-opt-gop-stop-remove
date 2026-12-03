//! how each output stream is written: with or without color, unicode glyphs and wrapping. stdout and
//! stderr are decided separately, because `-n ... | less` sends one to a pipe and keeps the other on
//! the terminal.

use std::ffi::OsString;
use std::sync::atomic::{AtomicU8, Ordering};

use super::glyph::Glyphs;
use super::terminal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stream {
    Stdout,
    Stderr,
}

/// the `--color` choice. it wins over every environment variable, and it is the only control that
/// survives sudo's default `env_reset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorChoice {
    Auto,
    Always,
    Never,
}

static COLOR_CHOICE: AtomicU8 = AtomicU8::new(0);

/// records `--color` for every later decision. it is set once, before the first output.
pub(crate) fn set_color_choice(choice: ColorChoice) {
    let value = match choice {
        ColorChoice::Auto => 0,
        ColorChoice::Always => 1,
        ColorChoice::Never => 2,
    };
    COLOR_CHOICE.store(value, Ordering::Relaxed);
}

pub(crate) fn color_choice() -> ColorChoice {
    match COLOR_CHOICE.load(Ordering::Relaxed) {
        1 => ColorChoice::Always,
        2 => ColorChoice::Never,
        _ => ColorChoice::Auto,
    }
}

/// the environment variables that shape the output, read once. sudo drops the color variables unless
/// sudoers keeps them; TERM and the locale usually get through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Env {
    /// NO_COLOR is set and not empty.
    pub(crate) no_color: bool,
    /// FORCE_COLOR or CLICOLOR_FORCE is set to something other than empty or `0`.
    pub(crate) force_color: bool,
    /// CLICOLOR is `0`.
    pub(crate) clicolor_off: bool,
    /// TERM is `dumb`: no color, animation or unicode.
    pub(crate) dumb: bool,
    /// the character locale (LC_ALL, else LC_CTYPE, else LANG) is utf-8.
    pub(crate) utf8_locale: bool,
    /// WT_SESSION is set: windows terminal, which falls back to other fonts for missing glyphs.
    pub(crate) windows_terminal: bool,
}

impl Env {
    pub(crate) fn from_process() -> Self {
        Self::from_lookup(|name| std::env::var_os(name))
    }

    pub(crate) fn from_lookup(lookup: impl Fn(&str) -> Option<OsString>) -> Self {
        let value = |name: &str| lookup(name).filter(|value| !value.is_empty());
        let forces = |name: &str| value(name).is_some_and(|value| value != "0");
        // the first non-empty of these names the character set, as setlocale reads them.
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .find_map(value)
            .map(|locale| locale.to_string_lossy().to_ascii_lowercase());
        Self {
            no_color: value("NO_COLOR").is_some(),
            force_color: forces("FORCE_COLOR") || forces("CLICOLOR_FORCE"),
            clicolor_off: value("CLICOLOR").is_some_and(|value| value == "0"),
            dumb: value("TERM").is_some_and(|value| value == "dumb"),
            utf8_locale: locale
                .is_some_and(|locale| locale.contains("utf-8") || locale.contains("utf8")),
            windows_terminal: value("WT_SESSION").is_some(),
        }
    }
}

/// whether a stream gets color, in this order: `--color`, NO_COLOR, FORCE_COLOR or CLICOLOR_FORCE,
/// CLICOLOR=0, and last a terminal whose TERM is not `dumb`.
pub(crate) fn color_decision(choice: ColorChoice, env: &Env, terminal: bool) -> bool {
    match choice {
        ColorChoice::Always => return true,
        ColorChoice::Never => return false,
        ColorChoice::Auto => {}
    }
    if env.no_color {
        return false;
    }
    if env.force_color {
        return true;
    }
    if env.clicolor_off {
        return false;
    }
    terminal && !env.dumb
}

/// whether a stream gets unicode glyphs: only a terminal, not `dumb`, and on unix a utf-8 locale. on
/// windows only windows terminal qualifies, because conhost has no font fallback. color settings
/// play no part: `--color always` into a pipe still gets ascii.
pub(crate) fn unicode_decision(env: &Env, terminal: bool, windows: bool) -> bool {
    let charset = if windows {
        env.windows_terminal
    } else {
        env.utf8_locale
    };
    terminal && !env.dumb && charset
}

/// everything later output needs to know about one stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Output {
    terminal: bool,
    color: bool,
    unicode: bool,
    animate: bool,
    width: Option<usize>,
}

impl Output {
    /// asks the system about `stream` now, with the recorded `--color` and the process environment. on
    /// windows a console stream whose escape sequences cannot be switched on gets no color and ascii
    /// glyphs; a live line is still redrawn there with `\r`.
    pub(crate) fn probe(stream: Stream) -> Self {
        let terminal = terminal::is_terminal(stream);
        let width = if terminal {
            terminal::width(stream)
        } else {
            None
        };
        let output = Self::decide(color_choice(), &Env::from_process(), terminal, width);
        #[cfg(windows)]
        if terminal && !terminal::enable_vt(stream) {
            return output.without_escapes();
        }
        output
    }

    /// a console that takes no escape sequences: no color, and ascii, since such a console is
    /// conhost, which has no font fallback either.
    #[cfg_attr(
        not(any(windows, test)),
        allow(dead_code, reason = "only windows consoles refuse escape sequences")
    )]
    fn without_escapes(self) -> Self {
        Self {
            color: false,
            unicode: false,
            ..self
        }
    }

    /// the decisions without asking the system; `width` is what the stream reported, if anything.
    pub(crate) fn decide(
        choice: ColorChoice,
        env: &Env,
        terminal: bool,
        width: Option<usize>,
    ) -> Self {
        Self {
            terminal,
            color: color_decision(choice, env, terminal),
            unicode: unicode_decision(env, terminal, cfg!(windows)),
            animate: terminal && !env.dumb,
            width: width.filter(|_| terminal),
        }
    }

    /// the output reads `animate` and the glyphs; the tests check the decision itself.
    #[cfg(test)]
    pub(crate) fn terminal(&self) -> bool {
        self.terminal
    }

    /// whether a live line (the spinner, the bar) is drawn: only on a terminal whose `TERM` is not
    /// `dumb`. color settings play no part: `NO_COLOR` keeps the bar.
    pub(crate) fn animate(&self) -> bool {
        self.animate
    }

    pub(crate) fn color(&self) -> bool {
        self.color
    }

    #[cfg(test)]
    pub(crate) fn unicode(&self) -> bool {
        self.unicode
    }

    /// the width to wrap at: only a terminal is wrapped, and only by its own width.
    pub(crate) fn wrap_width(&self) -> Option<usize> {
        self.width
    }

    pub(crate) fn glyphs(&self) -> Glyphs {
        Glyphs::new(self.unicode)
    }
}

/// the current width of `stream`, for a line that is redrawn and must follow a resized window.
pub(crate) fn width(stream: Stream) -> Option<usize> {
    terminal::width(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        Env::from_lookup(|name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        })
    }

    #[test]
    fn environment_is_read_with_empty_values_ignored() {
        assert_eq!(env(&[]), Env::default());
        assert!(env(&[("NO_COLOR", "1")]).no_color);
        assert!(!env(&[("NO_COLOR", "")]).no_color);
        assert!(env(&[("FORCE_COLOR", "1")]).force_color);
        assert!(env(&[("FORCE_COLOR", "true")]).force_color);
        assert!(!env(&[("FORCE_COLOR", "0")]).force_color);
        assert!(!env(&[("FORCE_COLOR", "")]).force_color);
        assert!(env(&[("CLICOLOR_FORCE", "1")]).force_color);
        assert!(!env(&[("CLICOLOR_FORCE", "0")]).force_color);
        assert!(env(&[("CLICOLOR", "0")]).clicolor_off);
        assert!(!env(&[("CLICOLOR", "1")]).clicolor_off);
        assert!(env(&[("TERM", "dumb")]).dumb);
        assert!(!env(&[("TERM", "xterm-256color")]).dumb);
        assert!(env(&[("WT_SESSION", "0f1e")]).windows_terminal);
        assert!(!env(&[("WT_SESSION", "")]).windows_terminal);
    }

    #[test]
    fn the_locale_follows_lc_all_then_lc_ctype_then_lang() {
        assert!(env(&[("LANG", "en_US.UTF-8")]).utf8_locale);
        assert!(env(&[("LANG", "ru_RU.utf8")]).utf8_locale);
        assert!(!env(&[("LANG", "C")]).utf8_locale);
        assert!(!env(&[("LC_ALL", "C"), ("LANG", "en_US.UTF-8")]).utf8_locale);
        assert!(env(&[("LC_ALL", ""), ("LC_CTYPE", "C.UTF-8"), ("LANG", "C")]).utf8_locale);
        assert!(!env(&[("LC_CTYPE", "POSIX"), ("LANG", "en_US.UTF-8")]).utf8_locale);
    }

    #[test]
    fn color_precedence_table() {
        use ColorChoice::{Always, Auto, Never};
        let none = Env::default();
        let no_color = Env {
            no_color: true,
            ..none
        };
        let force = Env {
            force_color: true,
            ..none
        };
        let off = Env {
            clicolor_off: true,
            ..none
        };
        let dumb = Env { dumb: true, ..none };
        let everything = Env {
            no_color: true,
            force_color: true,
            clicolor_off: true,
            dumb: true,
            ..none
        };
        // (choice, environment, terminal, color)
        let table = [
            // --color wins over everything, terminal or not.
            (Always, everything, false, true),
            (Always, none, false, true),
            (Never, force, true, false),
            (Never, none, true, false),
            // NO_COLOR wins over the forcing variables.
            (
                Auto,
                Env {
                    force_color: true,
                    ..no_color
                },
                true,
                false,
            ),
            (Auto, no_color, true, false),
            // forcing wins over CLICOLOR=0, a pipe and TERM=dumb.
            (
                Auto,
                Env {
                    clicolor_off: true,
                    dumb: true,
                    ..force
                },
                false,
                true,
            ),
            (Auto, force, false, true),
            // CLICOLOR=0 turns a terminal off.
            (Auto, off, true, false),
            // otherwise a terminal that is not dumb.
            (Auto, none, true, true),
            (Auto, none, false, false),
            (Auto, dumb, true, false),
        ];
        for (choice, env, terminal, expected) in table {
            assert_eq!(
                color_decision(choice, &env, terminal),
                expected,
                "{choice:?} {env:?} terminal={terminal}"
            );
        }
    }

    #[test]
    fn unicode_needs_a_terminal_and_the_platform_charset() {
        let unix = Env {
            utf8_locale: true,
            ..Env::default()
        };
        let windows = Env {
            windows_terminal: true,
            ..Env::default()
        };
        assert!(unicode_decision(&unix, true, false));
        assert!(!unicode_decision(&unix, false, false));
        assert!(!unicode_decision(&Env { dumb: true, ..unix }, true, false));
        assert!(!unicode_decision(&Env::default(), true, false));
        // a utf-8 locale says nothing about the windows console font; only windows terminal counts.
        assert!(!unicode_decision(&unix, true, true));
        assert!(unicode_decision(&windows, true, true));
        assert!(!unicode_decision(&windows, false, true));
        assert!(!unicode_decision(
            &Env {
                dumb: true,
                ..windows
            },
            true,
            true
        ));
        // color settings do not choose the glyphs.
        let forced = Env {
            force_color: true,
            no_color: false,
            ..unix
        };
        assert!(!unicode_decision(&forced, false, false));
    }

    #[test]
    fn color_always_into_a_pipe_keeps_ascii_and_does_not_wrap() {
        let env = Env {
            utf8_locale: true,
            windows_terminal: true,
            ..Env::default()
        };
        let piped = Output::decide(ColorChoice::Always, &env, false, Some(80));
        assert!(piped.color());
        assert!(!piped.terminal());
        assert!(!piped.unicode());
        assert_eq!(piped.wrap_width(), None);
        assert_eq!(piped.glyphs(), Glyphs::new(false));

        let terminal = Output::decide(ColorChoice::Auto, &env, true, Some(80));
        assert!(terminal.color() && terminal.terminal() && terminal.unicode());
        assert_eq!(terminal.wrap_width(), Some(80));
        assert_eq!(terminal.glyphs(), Glyphs::new(true));
    }

    #[test]
    fn no_color_removes_only_color() {
        let env = Env {
            no_color: true,
            utf8_locale: true,
            windows_terminal: true,
            ..Env::default()
        };
        let output = Output::decide(ColorChoice::Auto, &env, true, Some(50));
        assert!(!output.color());
        assert!(output.unicode());
        assert!(output.animate());
        assert_eq!(output.wrap_width(), Some(50));
    }

    #[test]
    fn only_a_terminal_that_is_not_dumb_animates() {
        let env = Env::default();
        assert!(Output::decide(ColorChoice::Never, &env, true, None).animate());
        assert!(!Output::decide(ColorChoice::Always, &env, false, None).animate());
        let dumb = Env { dumb: true, ..env };
        assert!(!Output::decide(ColorChoice::Always, &dumb, true, Some(80)).animate());
    }

    #[test]
    fn a_console_without_escape_sequences_gets_plain_ascii() {
        let env = Env {
            utf8_locale: true,
            windows_terminal: true,
            ..Env::default()
        };
        let plain = Output::decide(ColorChoice::Always, &env, true, Some(80)).without_escapes();
        assert!(!plain.color() && !plain.unicode());
        // the live line is still redrawn, with carriage returns only.
        assert!(plain.animate());
    }

    #[test]
    fn the_color_choice_is_recorded() {
        assert_eq!(color_choice(), ColorChoice::Auto);
        for choice in [ColorChoice::Always, ColorChoice::Never, ColorChoice::Auto] {
            set_color_choice(choice);
            assert_eq!(color_choice(), choice);
        }
    }
}
