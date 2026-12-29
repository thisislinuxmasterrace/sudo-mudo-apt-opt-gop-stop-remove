//! what the erase of paths prints around the work: the card of a dry run and the copies a finished
//! erase left.

use crate::card::{self, Card, Mode, layout::Line};
use crate::ui::shown;
use crate::ui::stream::{Output, Stream};

/// lays out `lines` for `stream` and prints them.
pub(super) fn print_lines(stream: Stream, lines: &[Line]) {
    crate::ui::block(stream, &card::render(lines, &Output::probe(stream)));
}

/// the dry run's card on stdout, with the depth view under `-v`, ending in what happened: nothing.
pub(super) fn print_dry_run(card: &Card<'_>, verbose: bool) {
    if card.nothing_to_erase() {
        print_lines(Stream::Stdout, &card.nothing_to_erase_lines());
        return;
    }
    let mut lines = card.lines(Mode::or_detailed(Mode::NoQuestion, verbose));
    if verbose {
        lines.push(Line::Blank);
        lines.extend(card.depth());
    }
    lines.push(Line::Blank);
    lines.push(Line::text(0, "dry run: nothing was erased"));
    print_lines(Stream::Stdout, &lines);
}

/// after the erase: the copies it left, `still there:` per target. with `-q -y` the card was not
/// printed, so the copies are warnings and the run's `not checked:` line follows them.
pub(super) fn leftovers(card: &Card<'_>, quiet_yes: bool, failed: bool) {
    let heading = card.leftovers_label(failed);
    let left = card.still_there();
    let several = card.targets.len() > 1;
    for (path, items) in &left {
        let items = items.join(", ");
        if quiet_yes {
            let label = crate::ui::attention_label(heading);
            crate::ui::warning(&format!("{}: {label} {items}", shown(path)), false);
        } else if several {
            crate::ui::attention(heading, &format!("{}: {items}", shown(path)));
        } else {
            crate::ui::attention(heading, &items);
        }
    }
    if quiet_yes {
        crate::ui::message!(plain, "{}", card.not_checked_line());
    }
}
