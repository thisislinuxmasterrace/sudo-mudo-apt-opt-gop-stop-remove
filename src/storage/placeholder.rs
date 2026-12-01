//! cloud and offline placeholders: flags read from metadata the caller already holds, and what an
//! erase does with them on each system. a flag is never a reason to refuse an erase. no flag does
//! not prove the data is local.

use std::fs::Metadata;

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

#[cfg(test)]
mod tests {
    use super::*;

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
