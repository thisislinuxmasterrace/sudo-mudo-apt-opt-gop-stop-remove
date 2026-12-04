//! the fact lines under a target: where the other names of hard-linked files are.

use super::*;

fn hard_link_fact(kind: TargetKind, summary: &Summary) -> String {
    let path = Path::new("/home/ann/old");
    let card = card(vec![target(
        path,
        summary,
        kind,
        volume("ext4", Medium::Rotational, "/home"),
        KnownCopies::default(),
    )]);
    let shown = text(&card, Mode::NoQuestion, None);
    shown
        .lines()
        .find(|line| line.contains("hard links"))
        .unwrap_or_else(|| panic!("{shown}"))
        .to_owned()
}

#[test]
fn hard_links_say_whether_their_other_names_are_erased_with_the_tree() {
    let inside = Summary {
        files: 2,
        dirs: 2,
        hard_linked: 2,
        hard_linked_inside: 2,
        ..Summary::default()
    };
    assert_eq!(
        hard_link_fact(TargetKind::Dir, &inside),
        "    · 2 files have other names inside this tree (hard links)"
    );
    let outside = Summary {
        hard_linked: 3,
        hard_linked_inside: 2,
        ..inside
    };
    assert_eq!(
        hard_link_fact(TargetKind::Dir, &outside),
        "    · 1 file has other names outside this tree (hard links), emptied too"
    );
    // under root without the override the erase keeps such a file, and the row says so.
    let refused = Summary {
        coverage_limited: true,
        ..outside
    };
    assert_eq!(
        hard_link_fact(TargetKind::Dir, &refused),
        "    · 1 file has other names outside this tree (hard links): kept without --i-know-what-i-am-doing"
    );
    let file = Summary {
        files: 1,
        hard_linked: 1,
        ..Summary::default()
    };
    assert_eq!(
        hard_link_fact(TargetKind::File, &file),
        "    · the file has other names (hard links); they lose its content too"
    );
}
