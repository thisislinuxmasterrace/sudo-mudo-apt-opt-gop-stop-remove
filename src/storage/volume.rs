//! volume facts as assessments, json and advice show them, without platform types. macos and
//! windows fill them; linux and bsd leave them unknown.

// linux reports no volume protection; the variants exist for the shared reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
pub(crate) enum Protection {
    /// the whole volume is encrypted and protected.
    Enabled,
    Disabled,
    /// bitlocker: encrypted, but its protectors are suspended, so the key sits unprotected on the
    /// volume and anyone with the disk can read it.
    #[cfg_attr(
        not(any(windows, test)),
        allow(dead_code, reason = "only windows reports bitlocker")
    )]
    Suspended,
    /// bitlocker: encryption or decryption is running or paused, so part of the volume is plain.
    #[cfg_attr(
        not(any(windows, test)),
        allow(dead_code, reason = "only windows reports bitlocker")
    )]
    Converting,
    /// bitlocker: protected, but only the space in use was encrypted and the free space was never
    /// wiped, so blocks freed before then may hold plain data.
    #[cfg_attr(
        not(any(windows, test)),
        allow(dead_code, reason = "only windows reports bitlocker")
    )]
    UsedSpaceOnly,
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
    #[cfg_attr(
        not(any(windows, test)),
        allow(dead_code, reason = "only windows counts shadow copies")
    )]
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
}
