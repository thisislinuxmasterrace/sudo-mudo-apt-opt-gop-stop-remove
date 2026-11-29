//! read-only queries of locale-independent cim provider properties.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

use super::super::{Evidence, Protection, Source};

const VOLUME_ENV: &str = "MUDO_FACTS_VOLUME";
// starting powershell and the vss provider can exceed the usual probe timeout.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(8);
const COUNT_SHADOWS: &str = r#"
$ErrorActionPreference = 'Stop'
$volume = $env:MUDO_FACTS_VOLUME
$count = 0
foreach ($shadow in (Get-CimInstance -Namespace 'root/cimv2' -ClassName Win32_ShadowCopy)) {
    $name = $shadow.VolumeName
    if ([string]::IsNullOrWhiteSpace($name)) { exit 1 }
    if ($name.TrimEnd('\') -ieq $volume) { $count++ }
}
[Console]::WriteLine($count.ToString([Globalization.CultureInfo]::InvariantCulture))
"#;
const BITLOCKER_STATUS: &str = r#"
$ErrorActionPreference = 'Stop'
$volume = $env:MUDO_FACTS_VOLUME
$matches = @(Get-CimInstance -Namespace 'root/cimv2/Security/MicrosoftVolumeEncryption' -ClassName Win32_EncryptableVolume |
    Where-Object { $_.DeviceID -and $_.DeviceID.TrimEnd('\') -ieq $volume })
if ($matches.Count -ne 1) { exit 1 }
$status = Invoke-CimMethod -InputObject $matches[0] -MethodName GetProtectionStatus
if ($status.ReturnValue -ne 0 -or $null -eq $status.ProtectionStatus) { exit 1 }
[Console]::WriteLine($status.ProtectionStatus.ToString([Globalization.CultureInfo]::InvariantCulture))
"#;

pub(super) fn snapshots(guid: &str) -> Evidence<usize> {
    query(guid, COUNT_SHADOWS)
        .as_deref()
        .and_then(number)
        .map_or(Evidence::Unknown, |value| {
            Evidence::reported(value, Source::Vss)
        })
}

pub(super) fn protection(guid: &str) -> Evidence<Protection> {
    query(guid, BITLOCKER_STATUS)
        .as_deref()
        .map_or(Evidence::Unknown, protection_status)
}

fn protection_status(bytes: &[u8]) -> Evidence<Protection> {
    let state = match number(bytes) {
        Some(0) => Protection::Disabled,
        Some(1) => Protection::Enabled,
        _ => return Evidence::Unknown,
    };
    Evidence::reported(state, Source::BitLocker)
}

fn number(bytes: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(bytes).ok()?.trim_ascii();
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn query(guid: &str, script: &str) -> Option<Vec<u8>> {
    let (status, bytes) = crate::advisory::output_with_timeout(
        Command::new(powershell()?)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                script,
            ])
            .env(VOLUME_ENV, guid),
        PROVIDER_TIMEOUT,
    )
    .ok()?;
    status.success().then_some(bytes)
}

fn powershell() -> Option<PathBuf> {
    let mut root = [0u16; 512];
    // safety: root is writable for its advertised utf-16 capacity.
    let len = unsafe { GetSystemDirectoryW(root.as_mut_ptr(), root.len() as u32) } as usize;
    if len == 0 || len >= root.len() {
        return None;
    }
    Some(
        PathBuf::from(OsString::from_wide(&root[..len]))
            .join(r"WindowsPowerShell\v1.0\powershell.exe"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cim_fields_are_numeric_or_unknown() {
        for (text, expected) in [
            (b"0\r\n".as_slice(), Some(0)),
            (b"  83\n", Some(83)),
            (b"", None),
            (b"3\r\n2\r\n", None),
            (b"success: 3\n", None),
        ] {
            assert_eq!(number(text), expected);
        }
        assert_eq!(
            protection_status(b"0"),
            Evidence::reported(Protection::Disabled, Source::BitLocker)
        );
        assert_eq!(
            protection_status(b"1"),
            Evidence::reported(Protection::Enabled, Source::BitLocker)
        );
        for text in [b"2".as_slice(), b"3", b"unknown"] {
            assert_eq!(protection_status(text), Evidence::Unknown);
        }
    }
}
