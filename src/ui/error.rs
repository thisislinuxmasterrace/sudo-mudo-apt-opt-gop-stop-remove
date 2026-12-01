//! the one shape of an error: `error:` with what happened (the path first when there is one), then
//! `note:` with why, when that is not obvious, then `help:` with the fix. a full command to copy goes
//! on a line of its own. only the labels and commands are colored.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "a command inside the error line comes with the free-space and device errors"
    )
)]

use std::fmt;
use std::path::Path;

use super::paint::Paint;
use super::shown;
use super::stream::Output;
use super::wrap::{Piece, wrap};

/// one part of a message. paths and commands are kept whole when the message wraps.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Span {
    Text(String),
    Path(String),
    Command(String),
}

/// text with its paths and commands marked, so wrapping never breaks them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Message {
    spans: Vec<Span>,
}

impl Message {
    pub(crate) fn text(text: impl Into<String>) -> Self {
        Self::default().and_text(text)
    }

    /// a path, with control and bidi characters escaped.
    pub(crate) fn path(path: &Path) -> Self {
        Self::default().and_path(path)
    }

    /// a command to copy; the caller escapes what came from outside.
    pub(crate) fn command(command: impl Into<String>) -> Self {
        Self::default().and_command(command)
    }

    /// prose that follows; a leading space separates it from what came before, otherwise it sticks
    /// to it, as in `<path>: <reason>`.
    pub(crate) fn and_text(mut self, text: impl Into<String>) -> Self {
        self.spans.push(Span::Text(text.into()));
        self
    }

    pub(crate) fn and_path(mut self, path: &Path) -> Self {
        self.spans.push(Span::Path(shown(path)));
        self
    }

    pub(crate) fn and_command(mut self, command: impl Into<String>) -> Self {
        self.spans.push(Span::Command(command.into()));
        self
    }

    fn pieces(&self) -> impl Iterator<Item = Piece<'_>> {
        self.spans.iter().map(|span| match span {
            Span::Text(text) => Piece::words(text),
            Span::Path(path) => Piece::whole(path),
            Span::Command(command) => Piece::whole(command).painted(Paint::Cmd),
        })
    }
}

/// the plain text, for places without wrapping or color such as json.
impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for span in &self.spans {
            let (Span::Text(text) | Span::Path(text) | Span::Command(text)) = span;
            f.write_str(text)?;
        }
        Ok(())
    }
}

/// the fix: words, a full command to copy, or words that lead to a command on the next line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Help {
    fix: Option<Message>,
    command: Option<String>,
}

impl Help {
    pub(crate) fn fix(fix: Message) -> Self {
        Self {
            fix: Some(fix),
            command: None,
        }
    }

    /// the command alone stands right after `help:`.
    pub(crate) fn command(command: impl Into<String>) -> Self {
        Self {
            fix: None,
            command: Some(command.into()),
        }
    }

    /// after the words, the command goes on a line of its own.
    pub(crate) fn then_command(self, command: impl Into<String>) -> Self {
        Self {
            command: Some(command.into()),
            ..self
        }
    }

    /// the words and the command on one line, for places without layout such as json.
    pub(crate) fn plain(&self) -> String {
        let fix = self.fix.as_ref().map(Message::to_string);
        match (fix, &self.command) {
            (Some(fix), Some(command)) => format!("{fix} {command}"),
            (Some(fix), None) => fix,
            (None, Some(command)) => command.clone(),
            (None, None) => String::new(),
        }
    }
}

/// an error the run reports and the exit code it ends with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Error {
    pub(crate) code: u8,
    pub(crate) what: Message,
    pub(crate) note: Option<Message>,
    pub(crate) help: Option<Help>,
}

impl Error {
    pub(crate) fn new(code: u8, what: Message) -> Self {
        Self {
            code,
            what,
            note: None,
            help: None,
        }
    }

    pub(crate) fn with_note(self, note: Message) -> Self {
        Self {
            note: Some(note),
            ..self
        }
    }

    pub(crate) fn with_help(self, help: Help) -> Self {
        Self {
            help: Some(help),
            ..self
        }
    }

    /// the lines for `output`, each ending in a newline: colored and wrapped only as that stream allows.
    pub(crate) fn render(&self, output: &Output) -> String {
        self.lines(output.wrap_width(), output.color())
            .into_iter()
            .map(|line| line + "\n")
            .collect()
    }

    fn lines(&self, width: Option<usize>, color: bool) -> Vec<String> {
        let space = Piece::words(" ");
        let mut first = vec![Piece::whole("error:").painted(Paint::Err), space];
        first.extend(self.what.pieces());
        let mut lines = wrap(0, &first, width, color);
        if let Some(note) = &self.note {
            let mut pieces = vec![Piece::whole("note:"), space];
            pieces.extend(note.pieces());
            lines.extend(wrap(2, &pieces, width, color));
        }
        if let Some(help) = &self.help {
            let label = Piece::whole("help:").painted(Paint::Cmd);
            match (&help.fix, &help.command) {
                (Some(fix), command) => {
                    let mut pieces = vec![label, space];
                    pieces.extend(fix.pieces());
                    lines.extend(wrap(2, &pieces, width, color));
                    if let Some(command) = command {
                        let pieces = [Piece::whole(command).painted(Paint::Cmd)];
                        lines.extend(wrap(4, &pieces, width, color));
                    }
                }
                (None, Some(command)) => {
                    let pieces = [label, space, Piece::whole(command).painted(Paint::Cmd)];
                    lines.extend(wrap(2, &pieces, width, color));
                }
                (None, None) => {}
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::super::stream::{ColorChoice, Env};
    use super::*;

    const NAME: &str = "sudo mudo apt opt gop stop remove";

    fn plain(error: &Error, width: Option<usize>) -> String {
        error.lines(width, false).join("\n")
    }

    #[test]
    fn a_protected_path_with_the_one_bypass_hint() {
        let error = Error::new(
            1,
            Message::path(Path::new("/etc")).and_text(" is a protected system path"),
        )
        .with_help(Help::fix(Message::text(
            "add --i-know-what-i-am-doing to erase it anyway",
        )));
        assert_eq!(
            plain(&error, Some(80)),
            "error: /etc is a protected system path\n\
             \x20 help: add --i-know-what-i-am-doing to erase it anyway"
        );
        assert_eq!(error.code, 1);
    }

    #[test]
    fn words_then_a_command_on_its_own_line() {
        let error = Error::new(
            1,
            Message::path(Path::new("/mnt/usb"))
                .and_text(" is a mount point (another filesystem starts here)"),
        )
        .with_help(
            Help::fix(Message::text("erase what is inside it, or its free space:"))
                .then_command(format!("{NAME} free-space /mnt/usb")),
        );
        let expected = "error: /mnt/usb is a mount point (another filesystem starts here)\n\
                        \x20 help: erase what is inside it, or its free space:\n\
                        \x20   sudo mudo apt opt gop stop remove free-space /mnt/usb";
        assert_eq!(plain(&error, Some(80)), expected);
        // a pipe is never wrapped and gets the same lines.
        assert_eq!(plain(&error, None), expected);
    }

    #[test]
    fn a_lone_command_follows_the_label() {
        let error = Error::new(
            1,
            Message::path(Path::new("/home/ann/old-project")).and_text(" is a directory"),
        )
        .with_help(Help::command(format!("{NAME} -r old-project")));
        assert_eq!(
            plain(&error, Some(80)),
            "error: /home/ann/old-project is a directory\n\
             \x20 help: sudo mudo apt opt gop stop remove -r old-project"
        );
        // too narrow to share the line: the command moves down whole, two columns past the label.
        assert_eq!(
            plain(&error, Some(50)),
            "error: /home/ann/old-project is a directory\n\
             \x20 help:\n\
             \x20   sudo mudo apt opt gop stop remove -r old-project"
        );
    }

    #[test]
    fn a_long_note_wraps_at_50_and_80_columns() {
        let error = Error::new(
            1,
            Message::path(Path::new("/srv/data/key.pem"))
                .and_text(" has 2 other names (hard links)"),
        )
        .with_note(Message::text(
            "erasing the contents empties every name; as root this is done only when every \
             name is inside the same erased tree",
        ))
        .with_help(Help::fix(Message::text(
            "add --i-know-what-i-am-doing to erase it anyway",
        )));
        assert_eq!(
            plain(&error, Some(80)),
            "error: /srv/data/key.pem has 2 other names (hard links)\n\
             \x20 note: erasing the contents empties every name; as root this is done only when\n\
             \x20   every name is inside the same erased tree\n\
             \x20 help: add --i-know-what-i-am-doing to erase it anyway"
        );
        assert_eq!(
            plain(&error, Some(50)),
            "error: /srv/data/key.pem has 2 other names (hard\n\
             \x20 links)\n\
             \x20 note: erasing the contents empties every name;\n\
             \x20   as root this is done only when every name is\n\
             \x20   inside the same erased tree\n\
             \x20 help: add --i-know-what-i-am-doing to erase it\n\
             \x20   anyway"
        );
    }

    #[test]
    fn a_long_path_is_kept_whole_and_the_reason_moves_down() {
        let path = "/home/ann/proj/old-api/vendor/github.com/some-org/blobs/7f3a.pack";
        let error = Error::new(
            4,
            Message::path(Path::new(path)).and_text(": input/output error"),
        );
        assert_eq!(
            plain(&error, Some(50)),
            format!("error:\n  {path}:\n  input/output error")
        );
        assert_eq!(
            plain(&error, Some(80)),
            format!("error: {path}:\n  input/output error")
        );
    }

    #[test]
    fn paths_are_escaped_and_display_gives_plain_text() {
        let message = Message::text("cannot read ")
            .and_path(Path::new("bad\nname"))
            .and_text(", try ")
            .and_command("ls -b");
        assert_eq!(message.to_string(), "cannot read bad\\nname, try ls -b");
        assert_eq!(Message::command("x").to_string(), "x");
    }

    #[test]
    fn only_labels_and_commands_are_colored() {
        let error = Error::new(2, Message::text("this needs sudo, even for --help"))
            .with_note(Message::text(
                "an administrator console alone is not enough",
            ))
            .with_help(Help::command(format!("{NAME} --help")));
        let colored = Output::decide(ColorChoice::Always, &Env::default(), false, None);
        assert_eq!(
            error.render(&colored),
            format!(
                "\x1b[1;31merror:\x1b[0m this needs sudo, even for --help\n\
                 \x20 note: an administrator console alone is not enough\n\
                 \x20 \x1b[36mhelp:\x1b[0m \x1b[36m{NAME} --help\x1b[0m\n"
            )
        );
        let plain = Output::decide(ColorChoice::Never, &Env::default(), true, Some(80));
        assert_eq!(
            error.render(&plain),
            format!(
                "error: this needs sudo, even for --help\n\
                 \x20 note: an administrator console alone is not enough\n\
                 \x20 help: {NAME} --help\n"
            )
        );
    }

    #[test]
    fn an_error_without_note_or_help_is_one_line() {
        let error = Error::new(
            2,
            Message::text("--read-back works only when erasing files"),
        );
        assert_eq!(
            plain(&error, Some(80)),
            "error: --read-back works only when erasing files"
        );
        let empty_help = Error {
            help: Some(Help {
                fix: None,
                command: None,
            }),
            ..error.clone()
        };
        assert_eq!(
            empty_help.lines(Some(80), false),
            error.lines(Some(80), false)
        );
    }
}
