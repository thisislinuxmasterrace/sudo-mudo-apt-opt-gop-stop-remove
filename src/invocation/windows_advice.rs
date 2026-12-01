//! the windows refusal text: one cause and its fix, chosen from the failed launch check and the
//! native sudo settings. kept free of windows calls so the choice is tested on every platform.

use std::io;

use crate::document::Code;

/// the `Enabled` value of the native sudo registry key.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum Mode {
    Missing,
    Disabled,
    NewWindow,
    InputDisabled,
    Inline,
    Unrecognized(u32),
    Unavailable(u32),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct Configuration {
    pub(crate) mode: Mode,
    pub(crate) build: Option<u32>,
}

/// why the launch check refused the process.
#[derive(Debug)]
pub(super) enum Failure {
    NotElevated,
    NoSudoParent,
    Probe(io::Error),
}

impl From<io::Error> for Failure {
    fn from(err: io::Error) -> Self {
        Self::Probe(err)
    }
}

/// windows 11 24h2, the first release with native sudo.
pub(super) const NATIVE_SUDO_BUILD: u32 = 26100;
const FIX: &str = "`sudo config --enable normal`";

/// the cause shown after the lead. a known mode other than inline is the real blocker and is named
/// alone; an unknown mode is added after the launch cause and never reported as off.
pub(super) fn reason(failure: &Failure, config: Configuration, installed: Option<bool>) -> String {
    let old_build = config.build.filter(|&build| build < NATIVE_SUDO_BUILD);
    let missing_on_old_build =
        config.mode == Mode::Missing && old_build.is_some() && installed != Some(true);
    if installed == Some(false) || missing_on_old_build {
        // a new enough build without sudo.exe (windows server) gets no upgrade hint.
        if config.build.is_some_and(|build| build >= NATIVE_SUDO_BUILD) {
            return "native sudo is not installed".to_owned();
        }
        let mut text = format!(
            "native sudo is not installed; it comes with windows 11 24h2 (build {NATIVE_SUDO_BUILD}) or later"
        );
        if let Some(build) = old_build {
            text.push_str(&format!(", this is build {build}"));
        }
        return text;
    }
    match config.mode {
        Mode::Missing | Mode::Disabled => format!("native sudo is off; turn it on with {FIX}"),
        Mode::NewWindow => {
            format!("native sudo opens a new window; switch it to inline with {FIX}")
        }
        Mode::InputDisabled => format!(
            "native sudo has input disabled, so questions cannot be answered; switch it to inline with {FIX}"
        ),
        Mode::Inline => launch_cause(failure),
        Mode::Unrecognized(value) => format!(
            "{}; the native sudo mode {value} is unknown; inline is set with {FIX}",
            launch_cause(failure)
        ),
        Mode::Unavailable(code) => format!(
            "{}; the native sudo mode could not be read: {}; inline is set with {FIX}",
            launch_cause(failure),
            io::Error::from_raw_os_error(code as i32)
        ),
    }
}

/// the json code of the cause `reason` names, chosen by the same rules.
pub(super) fn code(failure: &Failure, config: Configuration, installed: Option<bool>) -> Code {
    let old_build = config.build.filter(|&build| build < NATIVE_SUDO_BUILD);
    if installed == Some(false)
        || (config.mode == Mode::Missing && old_build.is_some() && installed != Some(true))
    {
        return Code::WindowsSudoMissing;
    }
    match config.mode {
        Mode::Missing | Mode::Disabled => Code::WindowsSudoOff,
        Mode::NewWindow => Code::WindowsSudoNewWindow,
        Mode::InputDisabled => Code::WindowsSudoInputDisabled,
        Mode::Inline | Mode::Unrecognized(_) | Mode::Unavailable(_) => match failure {
            Failure::NoSudoParent => Code::WindowsSudoNotParent,
            Failure::NotElevated | Failure::Probe(_) => Code::NotSudo,
        },
    }
}

fn launch_cause(failure: &Failure) -> String {
    match failure {
        Failure::NotElevated => "the process is not elevated".to_owned(),
        Failure::NoSudoParent => "no native sudo.exe parent was found; another sudo, or sudo from a non-elevated console, cannot be verified".to_owned(),
        Failure::Probe(err) => format!("the launch could not be checked: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOT_ELEVATED: &str = "the process is not elevated";
    const NO_PARENT: &str = "no native sudo.exe parent was found; another sudo, or sudo from a non-elevated console, cannot be verified";
    const OFF: &str = "native sudo is off; turn it on with `sudo config --enable normal`";
    const NEW_WINDOW: &str =
        "native sudo opens a new window; switch it to inline with `sudo config --enable normal`";
    const INPUT_DISABLED: &str = "native sudo has input disabled, so questions cannot be answered; switch it to inline with `sudo config --enable normal`";
    const NOT_INSTALLED: &str =
        "native sudo is not installed; it comes with windows 11 24h2 (build 26100) or later";

    fn config(mode: Mode, build: Option<u32>) -> Configuration {
        Configuration { mode, build }
    }

    fn failures() -> [Failure; 3] {
        [
            Failure::NotElevated,
            Failure::NoSudoParent,
            Failure::Probe(io::Error::other("x")),
        ]
    }

    #[test]
    fn inline_mode_names_the_launch_cause() {
        let inline = config(Mode::Inline, Some(26200));
        for (failure, text) in failures().iter().zip([
            NOT_ELEVATED,
            NO_PARENT,
            "the launch could not be checked: x",
        ]) {
            assert_eq!(reason(failure, inline, Some(true)), text);
            assert_eq!(reason(failure, inline, None), text);
        }
    }

    #[test]
    fn a_known_mode_other_than_inline_wins_over_the_launch_cause() {
        for (mode, text) in [
            (Mode::Disabled, OFF),
            (Mode::NewWindow, NEW_WINDOW),
            (Mode::InputDisabled, INPUT_DISABLED),
        ] {
            for failure in &failures() {
                assert_eq!(reason(failure, config(mode, Some(26200)), Some(true)), text);
                assert_eq!(reason(failure, config(mode, None), None), text);
            }
        }
    }

    #[test]
    fn the_build_and_the_executable_decide_whether_sudo_is_installed() {
        let failure = Failure::NoSudoParent;
        let old = format!("{NOT_INSTALLED}, this is build 22631");
        for (mode, build, installed, text) in [
            (Mode::Missing, Some(22631), None, old.as_str()),
            (Mode::Missing, Some(22631), Some(false), old.as_str()),
            (Mode::Missing, Some(26100), None, OFF),
            (Mode::Missing, None, None, OFF),
            (Mode::Missing, Some(26090), Some(true), OFF),
            (
                Mode::Inline,
                Some(26200),
                Some(false),
                "native sudo is not installed",
            ),
            (Mode::Missing, None, Some(false), NOT_INSTALLED),
            (Mode::Disabled, Some(22631), Some(false), old.as_str()),
            (Mode::Disabled, Some(22631), None, OFF),
        ] {
            assert_eq!(
                reason(&failure, config(mode, build), installed),
                text,
                "{mode:?} {build:?} {installed:?}"
            );
        }
    }

    #[test]
    fn an_unknown_mode_follows_the_launch_cause_and_is_never_off() {
        assert_eq!(
            reason(
                &Failure::NoSudoParent,
                config(Mode::Unrecognized(7), Some(26200)),
                Some(true)
            ),
            format!(
                "{NO_PARENT}; the native sudo mode 7 is unknown; inline is set with `sudo config --enable normal`"
            )
        );
        let unreadable = reason(
            &Failure::NotElevated,
            config(Mode::Unavailable(5), Some(26200)),
            Some(true),
        );
        assert!(
            unreadable.starts_with(&format!(
                "{NOT_ELEVATED}; the native sudo mode could not be read: "
            )),
            "{unreadable}"
        );
        assert!(
            unreadable.ends_with("; inline is set with `sudo config --enable normal`"),
            "{unreadable}"
        );
        for mode in [Mode::Unrecognized(7), Mode::Unavailable(5)] {
            for failure in &failures() {
                let text = reason(failure, config(mode, None), None);
                assert!(!text.contains("is off"), "{text}");
            }
        }
    }

    #[test]
    fn reasons_are_lowercase_and_never_name_the_program() {
        let modes = [
            Mode::Missing,
            Mode::Disabled,
            Mode::NewWindow,
            Mode::InputDisabled,
            Mode::Inline,
            Mode::Unrecognized(7),
            Mode::Unavailable(5),
        ];
        for mode in modes {
            for build in [None, Some(22631), Some(26200)] {
                for installed in [None, Some(false), Some(true)] {
                    for failure in &failures() {
                        let text = reason(failure, config(mode, build), installed);
                        // main shows os errors through error_reason, which lowercases them.
                        let shown = crate::ui::error_reason(&text);
                        assert!(!shown.contains("mudo"), "{shown}");
                        let prose: String = shown.split('`').step_by(2).collect();
                        assert!(!prose.chars().any(char::is_uppercase), "{shown}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_code_follows_the_cause_the_reason_names() {
        let modes = [
            Mode::Missing,
            Mode::Disabled,
            Mode::NewWindow,
            Mode::InputDisabled,
            Mode::Inline,
            Mode::Unrecognized(7),
            Mode::Unavailable(5),
        ];
        for mode in modes {
            for build in [None, Some(22631), Some(26200)] {
                for installed in [None, Some(false), Some(true)] {
                    for failure in &failures() {
                        let text = reason(failure, config(mode, build), installed);
                        let expected = if text.starts_with("native sudo is not installed") {
                            Code::WindowsSudoMissing
                        } else if text.starts_with("native sudo is off") {
                            Code::WindowsSudoOff
                        } else if text.starts_with("native sudo opens a new window") {
                            Code::WindowsSudoNewWindow
                        } else if text.starts_with("native sudo has input disabled") {
                            Code::WindowsSudoInputDisabled
                        } else if text.starts_with(NO_PARENT) {
                            Code::WindowsSudoNotParent
                        } else {
                            Code::NotSudo
                        };
                        assert_eq!(
                            code(failure, config(mode, build), installed),
                            expected,
                            "{text}"
                        );
                    }
                }
            }
        }
    }
}
