//! the question at the end of the card: the action with its size, `anyway`, and for a large run
//! the name or entry count to type.

use super::Card;
use crate::assessment::target::TargetKind;
use crate::preview::human_bytes;
use crate::ui::count_grouped;

/// a run above either limit asks for a typed name or entry count instead of `y`.
const STRICT_ENTRIES: u64 = 1000;
const STRICT_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// the question at the end of the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Question {
    /// without the space the answer follows.
    pub(crate) text: String,
    /// a large run is confirmed by typing this instead of `y`.
    pub(crate) typed: Option<Typed>,
}

/// what a large run asks to be typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Typed {
    /// the name of the one target, or the entry count with its commas.
    pub(crate) expected: String,
    /// an entry count, which may be typed without commas.
    pub(crate) number: bool,
}

impl Card<'_> {
    /// entries the erase would remove, over the whole run.
    pub(crate) fn entries(&self) -> u64 {
        self.targets
            .iter()
            .map(|target| target.summary.objects())
            .sum()
    }

    /// every entry the run meets, the fifos, sockets and devices the erase refuses included: the
    /// total of the lines that end the run, so their erased and kept counts add up to it.
    pub(crate) fn all_entries(&self) -> u64 {
        self.targets
            .iter()
            .map(|target| target.summary.objects() + target.summary.other)
            .sum()
    }

    /// bytes the erase would write, over the whole run.
    pub(crate) fn bytes(&self) -> u64 {
        self.targets.iter().map(|target| target.summary.bytes).sum()
    }

    /// `erase 1 file (2.1 mib)`, `erase 3 files and 1 directory (1,295 entries, 2.4 gib)`: the
    /// targets by kind, with the entries and the size when there are directories.
    pub(crate) fn action(&self) -> String {
        let of = |kind| {
            self.targets
                .iter()
                .filter(|target| target.kind() == kind)
                .count() as u64
        };
        let kinds: Vec<String> = [
            (of(TargetKind::File), "file", "files"),
            (of(TargetKind::Dir), "directory", "directories"),
            (of(TargetKind::Link), "link", "links"),
            (of(TargetKind::Other), "other entry", "other entries"),
        ]
        .into_iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| count_grouped(n, one, many))
        .collect();
        let named = match kinds.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
            None => "nothing".to_owned(),
        };
        let size = human_bytes(self.bytes());
        let amount = if of(TargetKind::Dir) > 0 {
            format!(
                " ({}, {size})",
                count_grouped(self.entries(), "entry", "entries")
            )
        } else if self.bytes() > 0 || of(TargetKind::File) > 0 {
            format!(" ({size})")
        } else {
            String::new()
        };
        format!("erase {named}{amount}")
    }

    /// the last line before the answer: the action and its size, `anyway` after a copy tied to a
    /// target, and for a run of more than 1000 entries or 10 gib what to type. one target with a
    /// plain ascii name is confirmed by that name; several targets, or a name that cannot be
    /// typed reliably everywhere, by the entry count, which confirms the whole run at once.
    pub(crate) fn question(&self) -> Question {
        let anyway = if self.anyway() { " anyway" } else { "" };
        let action = self.action();
        if self.entries() <= STRICT_ENTRIES && self.bytes() <= STRICT_BYTES {
            return Question {
                text: format!("{action}{anyway}? [y/N/?]"),
                typed: None,
            };
        }
        let name = match self.targets.as_slice() {
            [only] => only
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| typeable(name))
                .map(str::to_owned),
            _ => None,
        };
        let typed = match name {
            Some(name) => Typed {
                expected: name,
                number: false,
            },
            None => Typed {
                expected: crate::ui::grouped(self.entries()),
                number: true,
            },
        };
        Question {
            text: format!("{action}{anyway}? type {} to confirm [?]:", typed.expected),
            typed: Some(typed),
        }
    }
}

/// a name that is typed as it is shown: printable ascii without spaces at either end, which the
/// answer loses, and not `?`, which asks for the depth view. other names are confirmed by the
/// entry count: utf-8 is unreliable in the cooked input of some terminals, a windows console among
/// them.
pub(super) fn typeable(name: &str) -> bool {
    name != "?"
        && !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ')
        && !name.starts_with(' ')
        && !name.ends_with(' ')
}
