//! trash and thumbnails match the named path, even if its contents have changed.

use super::*;

fn file<'a>(path: &'a str, summary: &'a Summary, copies: Vec<KnownCopy>) -> Target<'a> {
    target(
        Path::new(path),
        summary,
        TargetKind::File,
        volume("ext4", Medium::Rotational, "/home"),
        KnownCopies {
            copies,
            ..KnownCopies::default()
        },
    )
}

fn trash(path: &str, date: Option<&str>) -> KnownCopy {
    KnownCopy::TrashEntry {
        parent: (0, 1),
        root: PathBuf::from("/trash"),
        path: PathBuf::from(path),
        date: date.map(str::to_owned),
    }
}

fn thumbnail(path: &str) -> KnownCopy {
    KnownCopy::Thumbnail {
        parent: (0, 1),
        path: PathBuf::from(path),
    }
}

fn details(target: &Target<'_>) -> String {
    render(&crate::card::copies::depth_lines(target, 4), &output(None))
}

#[test]
fn only_the_selected_desktop_gaps_count_and_a_positive_match_wins() {
    let summary = file_summary(100);
    for (gap, kind, other) in [
        (CouldNotCheck::Trash, "trash", "thumbnail"),
        (CouldNotCheck::Thumbnail, "thumbnail", "trash"),
    ] {
        let mut item = file("/home/image", &summary, vec![]);
        item.report.could_not_check.push(gap);
        let mut card = card(vec![item]);
        let selected = [kind];
        let incomplete = card.check(&selected);
        assert_eq!(
            incomplete.ending(),
            Ending::NotFullyChecked(vec![gap.text().to_owned()])
        );
        assert!(render(&incomplete.quiet_lines(), &output(None)).contains(gap.text()));
        assert_eq!(card.check(&[other]).ending(), Ending::NoneFound);
        assert!(!card.anyway());
        card.targets[0]
            .copies
            .copies
            .push(thumbnail("/cache/a.png"));
        assert_eq!(
            card.check(&["trash", "thumbnail"]).ending(),
            Ending::Found(1)
        );
    }
}

#[test]
fn desktop_paths_are_escaped_in_details_check_and_leftovers() {
    let summary = file_summary(100);
    let card = card(vec![file(
        "/home/image",
        &summary,
        vec![
            trash("/trash/files/a\n\u{202e}b", Some("2026-03-12")),
            thumbnail("/cache/a\t\u{2067}b.png"),
        ],
    )]);
    let preview = text(&card, Mode::Question, Some(80));
    assert!(preview.contains("trash: an entry for this path, trashed on 2026-03-12\n"));
    assert!(preview.contains("thumbnail: a cached preview for this path\n"));
    assert!(!preview.contains("to erase"));
    assert!(card.question().text.contains("anyway?"));
    let escaped_trash = r"/trash/files/a\n\u{202e}b";
    let escaped_thumbnail = r"/cache/a\t\u{2067}b.png";
    assert_eq!(
        card.still_there()[0].1,
        [
            format!("{escaped_trash} (trash entry)"),
            format!("{escaped_thumbnail} (thumbnail)")
        ]
    );
    let check = card.check(&["trash", "thumbnail"]);
    assert_eq!(check.ending(), Ending::Found(1));
    for lines in [
        details(&card.targets[0]),
        render(&check.lines(false), &output(None)),
        render(&check.lines(true), &output(None)),
        render(&check.quiet_lines(), &output(None)),
    ] {
        assert!(lines.contains(&format!("{escaped_trash}, trashed on 2026-03-12")));
        assert!(lines.contains(escaped_thumbnail));
        assert!(!lines.contains("no copies of known kinds found"));
        assert!(!lines.contains(crate::cli::NAME));
        assert!(!lines.contains('→'));
    }
    let filtered = render(&card.check(&["thumbnail"]).quiet_lines(), &output(None));
    assert!(filtered.contains(escaped_thumbnail));
    assert!(!filtered.contains(escaped_trash));
    assert_eq!(card.check(&["git"]).ending(), Ending::NoneFound);
}

#[test]
fn a_trash_folder_is_not_an_entry_but_an_undated_entry_counts() {
    let summary = file_summary(10);
    let folder = KnownCopy::Trash {
        root: PathBuf::from("/trash"),
    };
    let inside = card(vec![file("/trash/files/name", &summary, vec![folder])]);
    assert!(details(&inside.targets[0]).contains("inside the trash folder /trash"));
    assert!(!inside.anyway());
    assert!(inside.still_there().is_empty());
    assert_eq!(inside.check(&["trash"]).ending(), Ending::NoneFound);

    let found = card(vec![file(
        "/home/name",
        &summary,
        vec![trash("/trash/files/name", None)],
    )]);
    assert!(found.anyway());
    assert!(text(&found, Mode::Question, None).contains("trash: an entry for this path\n"));
    assert!(!details(&found.targets[0]).contains("trashed on"));
    assert_eq!(found.check(&["trash"]).ending(), Ending::Found(1));
}

#[test]
fn the_card_counts_distinct_entries_across_targets_and_check_keeps_each_path() {
    let summary = file_summary(100);
    let mut many: Vec<_> = (0..1000)
        .map(|n| trash(&format!("/trash/files/{n}"), Some("2026-03-12")))
        .collect();
    many.push(thumbnail("/cache/one.png"));
    many.push(thumbnail("/cache/two.png"));
    let other = || file("/home/two", &summary, vec![trash("/trash/files/x", None)]);
    let card = card(vec![file("/home/one", &summary, many), other(), other()]);
    let preview = text(&card, Mode::Question, Some(80));
    assert!(preview.contains("trash: 1,001 entries for these paths\n"));
    assert!(preview.contains("thumbnails: 2 cached previews for these paths\n"));
    assert!(!preview.contains("trashed on"));
    assert!(preview.lines().count() <= 19);
    assert_eq!(
        card.still_there()[0].1,
        ["1,000 trash entries", "2 thumbnails"]
    );
    let check = card.check(&["trash"]);
    let quiet = render(&check.quiet_lines(), &output(None));
    assert_eq!(quiet.matches("/home/one: trash:").count(), 1000);
    assert!(!quiet.contains("/cache/"));
    assert_eq!(
        details(&card.targets[0]).matches("/trash/files/").count(),
        1000
    );
}

#[test]
fn only_the_erase_omits_copies_in_its_targets_and_respects_excludes() {
    let summary = file_summary(100);
    let image = file(
        "/home/image",
        &summary,
        vec![
            trash("/trash/files/z", None),
            trash("/trash/files/a", None),
            thumbnail("/cache/image.png"),
        ],
    );
    let partial = Summary {
        dirs: 1,
        excluded: 1,
        kept_dirs: 1,
        ..Summary::default()
    };
    let mut folder = file("/trash", &partial, vec![]);
    folder.report.facts.kind = TargetKind::Dir;
    let cache = file("/cache/image.png", &summary, vec![]);
    let real = [
        Path::new("/home/image"),
        Path::new("/trash"),
        Path::new("/cache/image.png"),
    ];
    let mut preview = card(vec![image, folder, cache]).for_erase(real.into_iter());
    assert_eq!(preview.targets[0].shown_copies().count(), 2);
    assert!(details(&preview.targets[0]).contains("/trash/files/a"));
    #[cfg(target_os = "linux")]
    let protected = Summary {
        dirs: 1,
        contains_protected: true,
        ..Summary::default()
    };
    #[cfg(target_os = "linux")]
    {
        preview.targets[1].summary = &protected;
        preview = preview.for_erase(real.into_iter());
        assert_eq!(preview.targets[0].shown_copies().count(), 2);
    }
    let whole = Summary {
        dirs: 1,
        ..Summary::default()
    };
    preview.targets[1].summary = &whole;
    let card = preview.for_erase(real.into_iter());
    assert!(!card.anyway());
    assert!(card.still_there().is_empty());
    assert!(details(&card.targets[0]).is_empty());
    assert!(text(&card, Mode::NoQuestion, None).contains("no copies of known kinds found"));
    #[cfg(unix)]
    let card = {
        let removals = card.watch_copies(&[]);
        let card = card.after_erase(&removals);
        // none of the other targets could be removed.
        assert_eq!(card.targets[0].shown_copies().count(), 3);
        assert_eq!(
            card.leftovers_label(true),
            "copies to check (original paths):"
        );
        assert_eq!(card.leftovers_label(false), "still there:");
        card
    };
    let check = card.for_check();
    assert_eq!(check.targets[0].shown_copies().count(), 3);
    assert_eq!(check.check(&["trash"]).ending(), Ending::Found(1));
    assert_eq!(check.check(&["thumbnail"]).ending(), Ending::Found(1));
}
