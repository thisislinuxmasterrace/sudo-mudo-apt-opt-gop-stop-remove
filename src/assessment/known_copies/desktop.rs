//! attach verified desktop entries to the retained target, including repeat names.

use super::{CouldNotCheck, KnownCopies, KnownCopy, Pass, Path, Resolved, TargetFacts, TargetKind};

impl Pass {
    pub(super) fn add_desktop(
        &mut self,
        path: &Path,
        resolved: &Resolved,
        facts: &TargetFacts,
        known: &mut KnownCopies,
    ) {
        use crate::copies::desktop::{Matches, Search};

        if self.desktop.is_none() {
            self.desktop = Search::for_user();
        }
        let Some(search) = &mut self.desktop else {
            return;
        };
        let found = if resolved.verified {
            search.find_named(
                &resolved.real,
                &resolved.lexical,
                self.repeats.get(path).map_or(&[], Vec::as_slice),
                facts.volume.mount.as_deref(),
                facts.kind == TargetKind::Dir,
            )
        } else {
            Matches::unknown()
        };
        if found.trash_incomplete {
            known.could_not(CouldNotCheck::Trash);
        }
        if found.thumbnail_incomplete {
            known.could_not(CouldNotCheck::Thumbnail);
        }
        known
            .copies
            .extend(found.trash.into_iter().map(|entry| KnownCopy::TrashEntry {
                root: entry.root,
                parent: entry.parent,
                path: entry.path,
                date: entry.date,
            }));
        known.copies.extend(
            found
                .thumbnails
                .into_iter()
                .map(|(path, parent)| KnownCopy::Thumbnail { path, parent }),
        );
    }
}
