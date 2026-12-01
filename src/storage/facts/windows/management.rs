//! the read-only cim query of the shadow copies and the bitlocker state, one powershell process for
//! every volume asked about at once.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::super::volume_query::{self, Answer};
use super::super::{Evidence, Protection, Source};

// starting powershell and the vss provider can exceed the usual probe timeout.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(8);

/// the shadow-copy count and the bitlocker state of each volume guid path, in their order. a
/// process that fails, times out or prints too much leaves every answer unknown.
pub(super) fn details(volumes: &[String]) -> Vec<(Evidence<usize>, Evidence<Protection>)> {
    let answers = query(volumes).map_or_else(
        || vec![Answer::default(); volumes.len()],
        |bytes| volume_query::parse(volumes, &bytes),
    );
    answers
        .into_iter()
        .map(|answer| {
            (
                answer.shadow_copies.map_or(Evidence::Unknown, |count| {
                    Evidence::reported(count, Source::Vss)
                }),
                answer.protection.map_or(Evidence::Unknown, |state| {
                    Evidence::reported(state, Source::BitLocker)
                }),
            )
        })
        .collect()
}

fn query(volumes: &[String]) -> Option<Vec<u8>> {
    if volumes.is_empty() {
        return None;
    }
    // a hidden console of its own: powershell never draws on the user's console or changes its
    // input mode while the question waits for an answer. every standard handle is redirected.
    let (status, bytes) = crate::advisory::output_with_timeout(
        Command::new(powershell()?)
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                volume_query::SCRIPT,
            ])
            .env(volume_query::VOLUMES_ENV, volumes.join(";")),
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
    fn no_volume_starts_no_process() {
        assert!(details(&[]).is_empty());
    }
}
