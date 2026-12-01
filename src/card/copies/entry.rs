//! one copy as the card and the details lay it out: its line, the facts under it, and the actions,
//! each with a command to copy on its own line or after its text.

use crate::card::layout::{Line, Span, command, glyph, words};
use crate::ui::glyph::Glyph;

/// one copy or kind of copy: its line, the facts under it and what to do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) text: Vec<Span>,
    pub(super) details: Vec<Vec<Span>>,
    pub(super) actions: Vec<Action>,
}

/// `→ <text>`, and a command to copy on the line below it or after the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Action {
    text: String,
    command: Option<String>,
    /// the command goes on a line of its own, as every command in the card does.
    below: bool,
}

impl Action {
    pub(super) fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            command: None,
            below: false,
        }
    }

    pub(super) fn below(text: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            command: Some(command.into()),
            below: true,
        }
    }

    pub(super) fn inline(text: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            command: Some(command.into()),
            below: false,
            ..Self::text(text)
        }
    }

    fn lines(&self, indent: usize) -> Vec<Line> {
        let mut first = vec![glyph(Glyph::Action), words(format!(" {}", self.text))];
        match (&self.command, self.below) {
            (Some(text), true) => vec![
                Line::item(indent, first),
                Line::item(indent + 2, vec![command(text)]),
            ],
            (Some(text), false) => {
                first.extend([words(" "), command(text)]);
                vec![Line::item(indent, first)]
            }
            (None, _) => vec![Line::item(indent, first)],
        }
    }
}

impl Entry {
    pub(super) fn new(text: Vec<Span>) -> Self {
        Self {
            text,
            details: Vec::new(),
            actions: Vec::new(),
        }
    }

    pub(super) fn with(mut self, action: Action) -> Self {
        self.actions.push(action);
        self
    }

    pub(super) fn lines(&self, indent: usize) -> Vec<Line> {
        let mut lines = vec![Line::item(indent, self.text.clone())];
        for detail in &self.details {
            lines.push(Line::item(indent + 2, detail.clone()));
        }
        for action in &self.actions {
            lines.extend(action.lines(indent + 2));
        }
        lines
    }
}
