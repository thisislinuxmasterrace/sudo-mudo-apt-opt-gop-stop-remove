//! cloud and offline placeholders: flags read from metadata the caller already holds, and the text
//! about them. a flag is never a reason to refuse an erase. no flag does not prove the data is local.

use std::fs::Metadata;
use std::path::Path;

/// the placeholder flags an entry reports. macos sets `dataless`; windows sets the other three.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlaceholderFlags {
    pub(crate) dataless: bool,
    pub(crate) recall_on_open: bool,
    pub(crate) recall_on_data_access: bool,
    pub(crate) offline: bool,
}

impl PlaceholderFlags {
    pub(crate) fn is_empty(self) -> bool {
        self == Self::default()
    }

    /// the names of the reported flags, always in the same order.
    pub(crate) fn names(self) -> impl Iterator<Item = &'static str> {
        [
            (self.dataless, "dataless"),
            (self.recall_on_open, "recall_on_open"),
            (self.recall_on_data_access, "recall_on_data_access"),
            (self.offline, "offline"),
        ]
        .into_iter()
        .filter_map(|(set, name)| set.then_some(name))
    }
}

/// the flags in `meta`, without another lookup and without opening the entry.
#[cfg(any(target_os = "macos", windows))]
pub(crate) fn placeholder_of(meta: &Metadata) -> PlaceholderFlags {
    use super::facts::{Evidence, Placeholder};

    match super::facts::placeholder_in(meta) {
        Evidence::Unknown => PlaceholderFlags::default(),
        #[cfg(target_os = "macos")]
        Evidence::Reported {
            value: Placeholder::Dataless,
            ..
        } => PlaceholderFlags {
            dataless: true,
            ..PlaceholderFlags::default()
        },
        #[cfg(windows)]
        Evidence::Reported {
            value:
                Placeholder::Windows {
                    recall_on_open,
                    recall_on_data_access,
                    offline,
                },
            ..
        } => PlaceholderFlags {
            dataless: false,
            recall_on_open,
            recall_on_data_access,
            offline,
        },
    }
}

/// other systems report no placeholder flags.
#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn placeholder_of(_meta: &Metadata) -> PlaceholderFlags {
    PlaceholderFlags::default()
}

/// what an erase does with a flagged file on this system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaceholderKind {
    /// macos dataless files: nothing is local, so only the name is removed.
    NoLocalData,
    /// windows offline or recall-on-access files: the overwrite goes ahead and may download them first.
    MayRecall,
}

pub(crate) fn placeholder_kind() -> PlaceholderKind {
    if cfg!(target_os = "macos") {
        PlaceholderKind::NoLocalData
    } else {
        PlaceholderKind::MayRecall
    }
}

/// one warning for a whole run, `None` when no flagged file was found. `targets` holds each command-line
/// target with the number of flagged files under it; the first target with any is named, and the
/// message counts the flagged files under all of them.
pub(crate) fn placeholder_warning(
    kind: PlaceholderKind,
    targets: &[(&Path, u64)],
) -> Option<String> {
    let mut flagged = targets.iter().filter(|(_, count)| *count > 0);
    let (first, _) = flagged.next()?;
    let more = flagged.count();
    let total: u64 = targets.iter().map(|(_, count)| count).sum();
    let message = match (kind, total == 1) {
        (PlaceholderKind::NoLocalData, true) => "1 file is a cloud placeholder with no local data: only its name is removed, the cloud copy is not erased".to_owned(),
        (PlaceholderKind::NoLocalData, false) => format!(
            "{total} files are cloud placeholders with no local data: only their names are removed, the cloud copies are not erased"
        ),
        (PlaceholderKind::MayRecall, true) => "1 file is marked offline or recall on access: the overwrite may download it first, and the cloud copy is not erased".to_owned(),
        (PlaceholderKind::MayRecall, false) => format!(
            "{total} files are marked offline or recall on access: the overwrite may download them first, and the cloud copies are not erased"
        ),
    };
    Some(super::grouped_line(first, more, &message))
}

/// the `--explain` line for flagged entries.
pub(crate) fn placeholder_advice(kind: PlaceholderKind) -> &'static str {
    match kind {
        PlaceholderKind::NoLocalData => {
            "  - cloud placeholders (macos dataless files): their data is only in the cloud, so there is nothing local to overwrite and only the names are removed. the provider keeps the files, usually with old versions and a trash; delete them there too."
        }
        PlaceholderKind::MayRecall => {
            "  - files marked offline or recall on access: their data may be kept by a cloud or storage service. the overwrite may download them first and rewrites only the local copy. delete them in the service too, including its trash and version history."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_flagged_file_gives_no_warning() {
        for kind in [PlaceholderKind::NoLocalData, PlaceholderKind::MayRecall] {
            assert_eq!(placeholder_warning(kind, &[]), None);
            assert_eq!(
                placeholder_warning(kind, &[(Path::new("a"), 0), (Path::new("b"), 0)]),
                None
            );
        }
    }

    #[test]
    fn one_flagged_file_gets_the_singular_text() {
        let targets = [(Path::new("a"), 0), (Path::new("tree"), 1)];
        assert_eq!(
            placeholder_warning(PlaceholderKind::NoLocalData, &targets).unwrap(),
            "tree: 1 file is a cloud placeholder with no local data: only its name is removed, the cloud copy is not erased"
        );
        assert_eq!(
            placeholder_warning(PlaceholderKind::MayRecall, &targets).unwrap(),
            "tree: 1 file is marked offline or recall on access: the overwrite may download it first, and the cloud copy is not erased"
        );
    }

    #[test]
    fn several_flagged_files_name_the_first_target_and_count_the_files() {
        let targets = [
            (Path::new("clean"), 0),
            (Path::new("first"), 1),
            (Path::new("second"), 4),
            (Path::new("third"), 1),
        ];
        assert_eq!(
            placeholder_warning(PlaceholderKind::NoLocalData, &targets).unwrap(),
            "first and 2 more paths: 6 files are cloud placeholders with no local data: only their names are removed, the cloud copies are not erased"
        );
        assert_eq!(
            placeholder_warning(PlaceholderKind::MayRecall, &targets).unwrap(),
            "first and 2 more paths: 6 files are marked offline or recall on access: the overwrite may download them first, and the cloud copies are not erased"
        );
        assert_eq!(
            placeholder_warning(PlaceholderKind::NoLocalData, &[(Path::new("tree"), 3)]).unwrap(),
            "tree: 3 files are cloud placeholders with no local data: only their names are removed, the cloud copies are not erased"
        );
        assert_eq!(
            placeholder_warning(PlaceholderKind::MayRecall, &[(Path::new("tree"), 2)]).unwrap(),
            "tree: 2 files are marked offline or recall on access: the overwrite may download them first, and the cloud copies are not erased"
        );
        assert!(
            placeholder_warning(
                PlaceholderKind::MayRecall,
                &[(Path::new("a"), 1), (Path::new("b"), 1)]
            )
            .unwrap()
            .starts_with("a and 1 more path: 2 files are marked")
        );
    }

    #[test]
    fn the_text_never_claims_the_cloud_copy_is_gone() {
        for kind in [PlaceholderKind::NoLocalData, PlaceholderKind::MayRecall] {
            for count in [1, 2] {
                let text = placeholder_warning(kind, &[(Path::new("a"), count)]).unwrap();
                assert!(text.contains("not erased"), "{text}");
                assert!(!text.contains("unrecoverable"), "{text}");
            }
            assert!(placeholder_advice(kind).starts_with("  - "));
            assert!(!placeholder_advice(kind).contains("unrecoverable"));
        }
    }

    #[test]
    fn flag_names_keep_a_fixed_order() {
        let all = PlaceholderFlags {
            dataless: true,
            recall_on_open: true,
            recall_on_data_access: true,
            offline: true,
        };
        assert_eq!(
            all.names().collect::<Vec<_>>(),
            [
                "dataless",
                "recall_on_open",
                "recall_on_data_access",
                "offline"
            ]
        );
        assert!(PlaceholderFlags::default().is_empty());
        assert_eq!(PlaceholderFlags::default().names().count(), 0);
        let offline = PlaceholderFlags {
            offline: true,
            ..PlaceholderFlags::default()
        };
        assert!(!offline.is_empty());
        assert_eq!(offline.names().collect::<Vec<_>>(), ["offline"]);
    }

    #[test]
    fn a_plain_file_reports_no_flags() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, b"data").unwrap();
        let meta = std::fs::symlink_metadata(&file).unwrap();
        assert!(placeholder_of(&meta).is_empty());
    }
}
