//! volume protection reported by macos and windows.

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
    /// only macos reports it; the details of every platform know what it means.
    FileVault,
    #[cfg_attr(
        not(any(windows, test)),
        expect(dead_code, reason = "only windows reports bitlocker")
    )]
    BitLocker,
}
