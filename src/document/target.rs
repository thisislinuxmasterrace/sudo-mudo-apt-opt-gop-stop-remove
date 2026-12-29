//! the `targets[]` items and `totals` of the document: one item per command-line target, written
//! from the same per-target report the card uses, and the result of its erase once it ran.

use std::path::Path;

use crate::assessment::known_copies::{GitCopy, GitScope, KnownCopies, KnownCopy};
use crate::assessment::not_checked::CouldNotCheck;
use crate::assessment::report::TargetReport;
use crate::assessment::target::{TargetFacts, TargetKind};
use crate::json;
use crate::preview::Summary;

/// one target: its fields, written when the run looked at it, and the result once the erase ran.
/// `result` stays null in a dry run and for a target the run never reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    fields: String,
    pub(super) result: Option<TargetResult>,
}

/// what the run did with one target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TargetResult {
    /// a file, a tree or a device.
    Erase(RunResult),
    /// the free space of a volume: the bytes the fill wrote.
    FreeSpace { written: u64 },
}

impl Target {
    /// a file or tree target: what the walk counted, the verdict, the facts, the copies of known
    /// kinds and what was not checked.
    pub(crate) fn erase(report: &TargetReport, summary: &Summary, known: &KnownCopies) -> Self {
        Self::looked_at(report, summary, known, &KnownCopy::fails)
    }

    /// a target of `check`: the same fields, with `fails` set by the kinds it fails on.
    pub(crate) fn check(
        report: &TargetReport,
        summary: &Summary,
        known: &KnownCopies,
        fails: &dyn Fn(&KnownCopy) -> bool,
    ) -> Self {
        Self::looked_at(report, summary, known, fails)
    }

    fn looked_at(
        report: &TargetReport,
        summary: &Summary,
        known: &KnownCopies,
        fails: &dyn Fn(&KnownCopy) -> bool,
    ) -> Self {
        let mut out = String::new();
        json::push_path_fields(&mut out, &report.path);
        out.push_str(",\"kind\":");
        json::push_str(&mut out, kind_code(report.facts.kind));
        out.push_str(",\"counts\":{");
        push_counts(
            &mut out,
            &[
                ("files", summary.files),
                ("dirs", summary.dirs),
                ("links", summary.links),
                ("other", summary.other),
                ("bytes", summary.bytes),
            ],
        );
        out.push_str("},\"coverage\":{\"complete\":");
        out.push_str(json::bool_str(!summary.incomplete()));
        out.push(',');
        push_counts(
            &mut out,
            &[
                ("excluded", summary.excluded),
                ("kept_dirs", summary.kept_dirs),
                ("skipped_mounts", summary.skipped),
                ("refused", summary.refused),
                ("unreadable", summary.unreadable),
                ("special", summary.other),
            ],
        );
        out.push_str(",\"depth_limited\":");
        out.push_str(json::bool_str(summary.depth_limited));
        out.push_str("},");
        json::push_u64_field(&mut out, "hard_linked", summary.hard_linked);
        out.push_str(",\"verdict\":{\"level\":");
        json::push_str(&mut out, report.verdict.level().code());
        out.push_str(",\"causes\":");
        push_codes(
            &mut out,
            report.verdict.causes().iter().map(|cause| cause.code()),
        );
        out.push_str("},\"facts\":");
        push_facts(&mut out, report);
        out.push_str(",\"copies\":[");
        for (index, copy) in known.copies.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            push_copy_failing(&mut out, copy, fails(copy));
        }
        out.push_str("],\"not_checked\":");
        push_codes(&mut out, report.not_checked_codes().into_iter());
        out.push_str(",\"could_not_check\":");
        push_codes(&mut out, report.could_not_check_codes().into_iter());
        Self {
            fields: out,
            result: None,
        }
    }

    /// a whole disk or partition, in the simplest form that is true for it: what it is and its size.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn device(path: &Path, partition: bool, bytes: u64) -> Self {
        let mut out = String::new();
        json::push_path_fields(&mut out, path);
        out.push_str(",\"kind\":");
        json::push_str(&mut out, if partition { "partition" } else { "device" });
        out.push_str(",\"counts\":{");
        push_counts(&mut out, &[("bytes", bytes)]);
        out.push('}');
        Self {
            fields: out,
            result: None,
        }
    }

    /// the directory whose volume a free-space erase fills, with the free bytes it measured.
    pub(crate) fn free_space(
        path: &Path,
        free_bytes: Option<u64>,
        trash: Option<&crate::copies::TrashUsage>,
        gaps: &[CouldNotCheck],
    ) -> Self {
        let mut out = String::new();
        json::push_path_fields(&mut out, path);
        out.push_str(",\"kind\":\"free_space\",\"free_bytes\":");
        match free_bytes {
            Some(bytes) => json::push_u64(&mut out, bytes),
            None => out.push_str("null"),
        }
        if let Some(trash) = trash {
            out.push_str(",\"trash\":{");
            push_counts(
                &mut out,
                &[("files", trash.files), ("logical_bytes", trash.bytes)],
            );
            out.push_str(",\"incomplete\":");
            out.push_str(json::bool_str(trash.incomplete));
            out.push('}');
        }
        if !gaps.is_empty() {
            out.push_str(",\"could_not_check\":");
            push_codes(&mut out, gaps.iter().map(|gap| gap.code()));
        }
        Self {
            fields: out,
            result: None,
        }
    }

    /// the fields without the braces and the result, which the log's `target` record repeats.
    pub(crate) fn fields(&self) -> &str {
        &self.fields
    }

    pub(super) fn write(&self, out: &mut String) {
        out.push('{');
        out.push_str(&self.fields);
        out.push_str(",\"result\":");
        match &self.result {
            Some(TargetResult::Erase(result)) => result.write(out),
            Some(TargetResult::FreeSpace { written }) => {
                out.push('{');
                json::push_u64_field(out, "written", *written);
                out.push('}');
            }
            None => out.push_str("null"),
        }
        out.push('}');
    }
}

/// what the erase did with the entries of one target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunResult {
    /// regular files overwritten and removed.
    pub(crate) erased: u64,
    /// entries removed by name only: directories, links and other entries without data.
    pub(crate) removed: u64,
    /// entries left in place: directories that hold excluded entries, skipped mount points.
    pub(crate) kept: u64,
    pub(crate) failed: u64,
    /// windows files whose contents were erased and whose name goes at the next reboot.
    pub(crate) names_at_reboot: u64,
    /// with read-back: files whose bytes matched, and files kept because they did not.
    pub(crate) read_back: Option<(u64, u64)>,
}

impl RunResult {
    fn write(&self, out: &mut String) {
        out.push('{');
        push_counts(
            out,
            &[
                ("erased", self.erased),
                ("removed", self.removed),
                ("kept", self.kept),
                ("failed", self.failed),
                ("names_at_reboot", self.names_at_reboot),
            ],
        );
        out.push_str(",\"read_back\":");
        match self.read_back {
            Some((matched, mismatched)) => {
                out.push('{');
                push_counts(out, &[("match", matched), ("mismatch", mismatched)]);
                let requested =
                    crate::verify::REQUESTS_CACHE_DROP && (matched > 0 || mismatched > 0);
                out.push_str(if requested {
                    ",\"cache_dropped\":true}"
                } else {
                    ",\"cache_dropped\":false}"
                });
            }
            None => out.push_str("null"),
        }
        out.push('}');
    }
}

/// the sum over every target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) targets: u64,
    pub(crate) files: u64,
    pub(crate) dirs: u64,
    pub(crate) links: u64,
    pub(crate) bytes: u64,
}

impl Totals {
    pub(crate) fn of(targets: usize, total: &Summary) -> Self {
        Self {
            targets: targets as u64,
            files: total.files,
            dirs: total.dirs,
            links: total.links,
            bytes: total.bytes,
        }
    }

    pub(super) fn write(&self, out: &mut String) {
        out.push('{');
        push_counts(
            out,
            &[
                ("targets", self.targets),
                ("files", self.files),
                ("dirs", self.dirs),
                ("links", self.links),
                ("bytes", self.bytes),
            ],
        );
        out.push('}');
    }
}

fn kind_code(kind: TargetKind) -> &'static str {
    match kind {
        TargetKind::Link => "link",
        TargetKind::File => "file",
        TargetKind::Dir => "dir",
        TargetKind::Other => "other",
    }
}

fn push_counts(out: &mut String, counts: &[(&str, u64)]) {
    for (index, (key, value)) in counts.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        json::push_u64_field(out, key, *value);
    }
}

fn push_codes<'a>(out: &mut String, codes: impl Iterator<Item = &'a str>) {
    out.push('[');
    for (index, code) in codes.enumerate() {
        if index > 0 {
            out.push(',');
        }
        json::push_str(out, code);
    }
    out.push(']');
}

fn push_optional(out: &mut String, key: &str, value: Option<&str>) {
    out.push('"');
    out.push_str(key);
    out.push_str("\":");
    match value {
        Some(value) => json::push_str(out, value),
        None => out.push_str("null"),
    }
}

/// the volume facts of the target: unknown stays unknown, and a link has none of its own.
fn push_facts(out: &mut String, report: &TargetReport) {
    let volume = &report.facts.volume;
    out.push('{');
    push_optional(out, "filesystem", volume.filesystem.as_deref());
    out.push(',');
    match &volume.mount {
        Some(mount) => json::push_named_path(out, "mount", mount),
        None => out.push_str("\"mount\":null"),
    }
    out.push_str(",\"medium\":");
    json::push_str(out, volume.medium.as_str());
    out.push_str(",\"compression\":");
    json::push_str(out, volume.compression.as_str());
    out.push_str(",\"encryption\":");
    json::push_str(out, volume.encryption_code());
    out.push(',');
    push_optional(out, "protection", volume.protection_code());
    out.push(',');
    push_optional(out, "trim", trim_code(&report.path, &report.facts));
    out.push(',');
    push_optional(out, "journal", volume.journal_code());
    out.push_str(",\"lvm\":");
    out.push_str(json::bool_str(volume.lvm()));
    out.push_str(",\"key\":");
    super::key::push(out, &report.key);
    out.push('}');
}

/// what the linux discard facts allow for the target's mount, `None` where they are not read.
fn trim_code(path: &Path, facts: &TargetFacts) -> Option<&'static str> {
    use crate::explain::Trim;

    Some(match crate::assessment::target::trim(path, facts)? {
        Trim::Refused => "refused",
        Trim::Online => "online",
        Trim::MayFail => "may_fail",
        Trim::Plain => "plain",
    })
}

/// a copy whose `fails` says whether it would make the question say `anyway`.
#[cfg(test)]
pub(super) fn push_copy(out: &mut String, copy: &KnownCopy) {
    push_copy_failing(out, copy, copy.fails());
}

/// a copy; `fails` is what made the question say `anyway`, or `check` exit 5.
fn push_copy_failing(out: &mut String, copy: &KnownCopy, fails: bool) {
    out.push_str("{\"kind\":");
    json::push_str(out, copy.kind());
    match copy {
        KnownCopy::Git(git) => push_git(out, git),
        KnownCopy::EditorBackup { path } | KnownCopy::Thumbnail { path, .. } => {
            out.push(',');
            json::push_path_fields(out, path);
        }
        KnownCopy::Sync { root, provider } => {
            out.push(',');
            json::push_named_path(out, "root", root);
            out.push_str(",\"provider\":");
            json::push_str(out, provider.code());
        }
        KnownCopy::Trash { root } => {
            out.push(',');
            json::push_named_path(out, "root", root);
        }
        KnownCopy::TrashEntry {
            root, path, date, ..
        } => {
            out.push(',');
            json::push_named_path(out, "root", root);
            out.push(',');
            json::push_path_fields(out, path);
            out.push(',');
            push_optional(out, "trashed_on", date.as_deref());
        }
        KnownCopy::Cloud { count, state } => {
            out.push(',');
            json::push_u64_field(out, "count", *count);
            out.push_str(",\"state\":");
            json::push_str(out, state.code());
        }
        KnownCopy::SharedBlocks { count } => {
            out.push(',');
            json::push_u64_field(out, "count", *count);
        }
        KnownCopy::Snapshots { tool, scope, count } => {
            out.push_str(",\"scope\":");
            json::push_str(out, scope.code());
            out.push_str(",\"tool\":");
            json::push_str(out, tool);
            out.push(',');
            json::push_u64_field(out, "count", *count as u64);
        }
    }
    out.push_str(",\"fails\":");
    out.push_str(json::bool_str(fails));
    out.push('}');
}

/// a git copy: what git said, `null` where it was not asked or could not tell, and for a tree the
/// number of its paths that are tracked or in the history.
fn push_git(out: &mut String, git: &GitCopy) {
    out.push(',');
    json::push_named_path(out, "root", &git.root);
    for (key, value) in [
        ("tracked", git.tracked),
        ("staged", git.staged),
        ("in_history", git.in_history),
        ("erased_with_target", Some(git.erased_with_target)),
    ] {
        out.push_str(",\"");
        out.push_str(key);
        out.push_str("\":");
        out.push_str(value.map_or("null", json::bool_str));
    }
    if let GitScope::Tree { files } = git.scope {
        out.push_str(",\"files\":");
        match files {
            Some(files) => json::push_u64(out, files),
            None => out.push_str("null"),
        }
    }
    out.push_str(",\"remote\":");
    json::push_str(out, git.remote.code());
}
