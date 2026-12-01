use std::path::PathBuf;

use super::*;
use crate::assessment::not_checked::{self, Coverage, Found, NotChecked};
use crate::assessment::target::TargetVolume;
use crate::storage::{Encryption, Layers, Protection, VolumeEncryption};
use crate::wipe::facts::JournalMode;

mod rows;

/// a linux target on `filesystem` whose layers were read and hold nothing.
fn linux(filesystem: &str, medium: Medium) -> TargetVolume {
    TargetVolume {
        filesystem: Some(filesystem.to_owned()),
        mount: Some(PathBuf::from("/home")),
        medium,
        layers: Some(Layers::default()),
        ..TargetVolume::unread(Os::Linux)
    }
}

fn file(volume: TargetVolume) -> TargetFacts {
    TargetFacts {
        kind: TargetKind::File,
        link: None,
        volume,
    }
}

fn tree(volume: TargetVolume) -> TargetFacts {
    TargetFacts {
        kind: TargetKind::Dir,
        ..file(volume)
    }
}

const ONE_FILE: FileFacts = FileFacts {
    files: 1,
    dataless: 0,
    compressed: 0,
};

fn files(files: u64, dataless: u64, compressed: u64) -> FileFacts {
    FileFacts {
        files,
        dataless,
        compressed,
    }
}

/// the level, the causes and the line of a target.
fn judged(target: &TargetFacts, files: &FileFacts) -> (Level, Vec<Cause>, String) {
    let verdict = decide(target, files);
    let line = verdict.line(target, files);
    assert_eq!(line.glyph, verdict.level().glyph());
    (verdict.level(), verdict.causes().to_vec(), line.text)
}

fn assert_judged(
    target: &TargetFacts,
    files: &FileFacts,
    level: Level,
    causes: &[Cause],
    text: &str,
) {
    let (got_level, got_causes, got_text) = judged(target, files);
    assert_eq!(
        (got_level, got_causes.as_slice(), got_text.as_str()),
        (level, causes, text),
        "{target:?}"
    );
}

#[test]
fn the_worst_row_wins_and_keeps_only_its_causes() {
    let mut cow_on_flash_lvm = linux("btrfs", Medium::Flash);
    cow_on_flash_lvm.layers = Some(Layers {
        lvm: true,
        ..Layers::default()
    });
    assert_eq!(
        decide(&file(cow_on_flash_lvm), &ONE_FILE).causes(),
        [Cause::CopyOnWrite]
    );
    let flash_lvm = TargetVolume {
        layers: Some(Layers {
            lvm: true,
            ..Layers::default()
        }),
        ..linux("ext4", Medium::Flash)
    };
    assert_eq!(decide(&file(flash_lvm), &ONE_FILE).causes(), [Cause::Flash]);
    let journal_lvm = TargetVolume {
        journal: Journal::Mode(JournalMode::FullData),
        layers: Some(Layers {
            lvm: true,
            ..Layers::default()
        }),
        ..linux("ext4", Medium::Unknown)
    };
    assert_eq!(
        decide(&file(journal_lvm), &ONE_FILE).causes(),
        [Cause::DataJournal]
    );
    let remote_compressed = TargetVolume {
        filesystem: Some("ntfs".to_owned()),
        remote: true,
        ..TargetVolume::unread(Os::Windows)
    };
    assert_eq!(
        decide(&tree(remote_compressed), &files(2, 0, 1)).causes(),
        [Cause::Compression]
    );
    let network_flash = linux("cifs", Medium::Flash);
    assert_eq!(
        decide(&file(network_flash), &ONE_FILE).causes(),
        [Cause::Network]
    );
    let placeholder_cow = TargetVolume {
        filesystem: Some("apfs".to_owned()),
        ..TargetVolume::unread(Os::Macos)
    };
    assert_eq!(
        decide(&file(placeholder_cow), &files(1, 1, 0)).causes(),
        [Cause::Placeholder]
    );
}

#[test]
fn causes_are_declared_row_by_row_with_one_level_each() {
    let all = [
        Cause::Link,
        Cause::Placeholder,
        Cause::CopyOnWrite,
        Cause::Overlay,
        Cause::Compression,
        Cause::Network,
        Cause::RemoteDrive,
        Cause::FuseOrUnknown,
        Cause::FsUnreadable,
        Cause::Flash,
        Cause::Memory,
        Cause::DataJournal,
        Cause::MediumUnknown,
        Cause::Lvm,
        Cause::DeviceLayer,
        Cause::JournalUnknown,
        Cause::Rotational,
    ];
    assert!(all.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(all.windows(2).all(|pair| pair[0].row() <= pair[1].row()));
    let rows: Vec<(u8, Level)> = all.iter().map(|c| (c.row(), c.level())).collect();
    for (row, level) in [
        (1, Level::LinkOnly),
        (2, Level::NameOnly),
        (3, Level::WillNotReach),
        (4, Level::Unknown),
        (5, Level::MayMiss),
        (6, Level::Unknown),
        (7, Level::InPlace),
    ] {
        assert!(rows.contains(&(row, level)), "row {row}");
        assert!(
            rows.iter().all(|(r, l)| *r != row || *l == level),
            "row {row}"
        );
    }
    let mut codes: Vec<_> = all.iter().map(|c| c.code()).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), all.len());
    for level in [
        Level::LinkOnly,
        Level::NameOnly,
        Level::WillNotReach,
        Level::Unknown,
        Level::MayMiss,
        Level::InPlace,
    ] {
        assert!(
            level
                .code()
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_')
        );
    }
}

/// the 0.3 invariant "never better than weak", in the new levels: no verdict is positive. the best,
/// `in_place`, is a neutral fact, never names a hard disk or says nothing else is needed, and its
/// not-checked list always names the earlier versions in free space.
#[test]
fn no_verdict_is_positive() {
    let in_place = file(TargetVolume {
        journal: Journal::Mode(JournalMode::Ordered),
        ..linux("ext4", Medium::Rotational)
    });
    let verdict = decide(&in_place, &ONE_FILE);
    assert_eq!(verdict.level(), Level::InPlace);
    let line = verdict.line(&in_place, &ONE_FILE);
    assert_eq!(line.glyph, Glyph::Fact);
    for os in [Os::Linux, Os::Macos, Os::Windows] {
        let items = not_checked::for_erase(&verdict, Coverage::default(), Found::default(), os);
        assert_eq!(items.first(), Some(&NotChecked::EarlierVersionsInFreeSpace));
    }
    let targets = [
        in_place.clone(),
        file(linux("ext4", Medium::Flash)),
        file(linux("ext4", Medium::Unknown)),
        file(linux("btrfs", Medium::Rotational)),
        file(linux("nfs", Medium::Unknown)),
        file(linux("tmpfs", Medium::Unknown)),
        TargetFacts {
            kind: TargetKind::Link,
            ..in_place
        },
    ];
    for target in &targets {
        let text = decide(target, &ONE_FILE).line(target, &ONE_FILE).text;
        for word in [
            "hard disk",
            "spinning",
            "nothing else",
            "unrecoverable",
            "safe",
            "effective",
            "gone",
        ] {
            assert!(!text.contains(word), "{text}");
        }
    }
}

#[test]
fn fact_lines_count_compressed_files_and_name_the_fscrypt_folder() {
    let fscrypt = TargetVolume {
        encryption: Encryption::Fscrypt,
        ..linux("ext4", Medium::Rotational)
    };
    let path = std::path::Path::new("/home/ann/private/notes.md");
    assert_eq!(
        fact_lines(path, &file(fscrypt.clone()), &ONE_FILE),
        ["fscrypt folder /home/ann/private: removing one file does not destroy its key"]
    );
    let dir = std::path::Path::new("/home/ann/private");
    assert_eq!(
        fact_lines(dir, &tree(fscrypt), &files(3, 0, 0)),
        ["fscrypt folder /home/ann/private: removing one file does not destroy its key"]
    );
    let ntfs = TargetVolume {
        filesystem: Some("ntfs".to_owned()),
        ..TargetVolume::unread(Os::Windows)
    };
    assert_eq!(
        fact_lines(dir, &tree(ntfs.clone()), &files(5, 0, 3)),
        ["3 files are compressed by ntfs"]
    );
    assert_eq!(
        fact_lines(dir, &tree(ntfs.clone()), &files(5, 0, 1)),
        ["1 file is compressed by ntfs"]
    );
    assert!(fact_lines(dir, &tree(ntfs), &files(5, 0, 0)).is_empty());
}

#[test]
fn the_walk_counts_feed_the_file_facts() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), b"a").unwrap();
    std::fs::write(dir.path().join("b"), b"b").unwrap();
    let summary =
        crate::preview::summarize(&[dir.path().to_path_buf()], true, &[], true, false).remove(0);
    let facts = FileFacts::of(&summary);
    assert_eq!(facts.files, 2);
    // nothing in a fresh temporary directory is dataless; compression depends on the volume.
    assert_eq!(facts.dataless, 0);
    assert!(facts.compressed <= 2);
    let target = super::super::target::observe(dir.path());
    let verdict = decide(&target, &facts);
    assert!(!verdict.causes().is_empty());
    assert_eq!(verdict.level(), verdict.causes()[0].level());
    let coverage = Coverage::of(&summary);
    assert_eq!(coverage, Coverage::default());
}
