//! read-only queries of locale-independent cim provider properties.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

use super::super::{Evidence, Protection, Source};

const VOLUME_ENV: &str = "MUDO_FACTS_VOLUME";
// starting powershell and the vss provider can exceed the usual probe timeout.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(8);
const LIST_SHADOW_VOLUMES: &str = r#"
$ErrorActionPreference = 'Stop'
foreach ($shadow in (Get-CimInstance -Namespace 'root/cimv2' -ClassName Win32_ShadowCopy)) {
    [Console]::WriteLine([string]$shadow.VolumeName)
}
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

/// the shadow-copy listing covers every volume, so it is read once per run and counted per volume.
static SHADOW_LISTING: OnceLock<Option<Vec<u8>>> = OnceLock::new();

pub(super) fn snapshots(guid: &str) -> Evidence<usize> {
    SHADOW_LISTING
        .get_or_init(|| query(guid, LIST_SHADOW_VOLUMES))
        .as_deref()
        .and_then(|bytes| snapshot_count(guid, bytes))
        .map_or(Evidence::Unknown, |value| {
            Evidence::reported(value, Source::Vss)
        })
}

fn snapshot_count(guid: &str, bytes: &[u8]) -> Option<usize> {
    let guid = super::volume_guid_text(guid)?;
    std::str::from_utf8(bytes)
        .ok()?
        .lines()
        .try_fold(0, |count, line| {
            let volume = super::volume_guid_text(line.strip_suffix('\\').unwrap_or(line))?;
            Some(count + usize::from(volume.eq_ignore_ascii_case(guid)))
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
    fn vss_requires_each_provider_row_to_name_a_volume() {
        let selected = r"\\?\Volume{12345678-abcd-1234-1234-123456789abc}";
        let other = r"\\?\Volume{87654321-abcd-1234-1234-123456789abc}";
        let valid = format!("{}\\\r\n{other}\r\n", selected.to_ascii_uppercase());
        assert_eq!(snapshot_count(selected, valid.as_bytes()), Some(1));
        assert_eq!(snapshot_count(selected, b""), Some(0));
        assert_eq!(
            snapshot_count(selected, format!("{other}\r\n").as_bytes()),
            Some(0)
        );
        for invalid in ["", "invalid", r"\\?\Volume{not-a-guid}"] {
            let records = format!("{valid}{invalid}\r\n");
            assert_eq!(snapshot_count(selected, records.as_bytes()), None);
        }
    }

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
