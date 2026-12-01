//! volume facts as assessments, json and advice show them, without platform types. macos and
//! windows fill them; linux and bsd leave them unknown.

// linux reports no volume protection; the variants exist for the shared reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
pub(crate) enum Protection {
    Enabled,
    Disabled,
}

/// which volume encryption a protection report names. each platform reports at most one of them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VolumeEncryption {
    #[cfg_attr(
        not(any(target_os = "macos", test)),
        expect(dead_code, reason = "only macos reports filevault")
    )]
    FileVault,
    #[cfg_attr(
        not(any(windows, test)),
        expect(dead_code, reason = "only windows reports bitlocker")
    )]
    BitLocker,
}

/// what a volume snapshot count counts: macos local snapshots or windows shadow copies.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
pub(crate) enum SnapshotKind {
    #[default]
    Local,
    Shadow,
}

/// it says nothing about one object: a snapshot count is for the whole volume.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct VolumeView {
    pub(crate) snapshots: Option<usize>,
    pub(crate) snapshot_kind: SnapshotKind,
    pub(crate) protection: Option<(VolumeEncryption, Protection)>,
}

impl VolumeView {
    pub(crate) const UNKNOWN: Self = Self {
        snapshots: None,
        snapshot_kind: SnapshotKind::Local,
        protection: None,
    };

    /// the json value of `facts.volume.protection`. off means key protection is reported off,
    /// not that the data is plaintext.
    #[cfg(any(target_os = "macos", windows, test))]
    pub(crate) fn protection_str(&self) -> &'static str {
        match self.protection {
            Some((VolumeEncryption::FileVault, Protection::Enabled)) => "filevault_on",
            Some((VolumeEncryption::FileVault, Protection::Disabled)) => "filevault_off",
            Some((VolumeEncryption::BitLocker, Protection::Enabled)) => "bitlocker_on",
            Some((VolumeEncryption::BitLocker, Protection::Disabled)) => "bitlocker_off",
            None => "unknown",
        }
    }
}
