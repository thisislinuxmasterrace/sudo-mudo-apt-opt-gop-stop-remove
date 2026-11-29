use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_DATA, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS,
};
#[cfg(target_pointer_width = "64")]
use windows_sys::Win32::System::Registry::RRF_SUBKEY_WOW6464KEY;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum Mode {
    Missing,
    Disabled,
    NewWindow,
    InputDisabled,
    Inline,
    Unrecognized(u32),
    Unavailable(u32),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct Configuration {
    pub(crate) mode: Mode,
    pub(crate) build: Option<u32>,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "reserved for future user-facing reporting")
)]
pub(crate) fn configuration() -> Configuration {
    Configuration {
        mode: registry_mode(),
        build: os_build(),
    }
}

fn registry_mode() -> Mode {
    let key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Sudo\0"
        .encode_utf16()
        .collect();
    let name: Vec<u16> = "Enabled\0".encode_utf16().collect();
    let flags = RRF_RT_REG_DWORD;
    #[cfg(target_pointer_width = "64")]
    let flags = flags | RRF_SUBKEY_WOW6464KEY;
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // safety: the strings are nul-terminated and the output buffer holds size bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            flags,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    mode_from_registry(status, size, value)
}

fn mode_from_registry(status: u32, size: u32, value: u32) -> Mode {
    match status {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Mode::Missing,
        ERROR_SUCCESS if size != size_of::<u32>() as u32 => Mode::Unavailable(ERROR_INVALID_DATA),
        ERROR_SUCCESS => match value {
            0 => Mode::Disabled,
            1 => Mode::NewWindow,
            2 => Mode::InputDisabled,
            3 => Mode::Inline,
            other => Mode::Unrecognized(other),
        },
        error => Mode::Unavailable(error),
    }
}

fn os_build() -> Option<u32> {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // safety: version is writable and its size field matches the supplied structure.
    let status = unsafe { RtlGetVersion(&mut version) };
    (status == 0 && version.dwBuildNumber != 0).then_some(version.dwBuildNumber)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_MORE_DATA, ERROR_UNSUPPORTED_TYPE,
    };

    #[test]
    fn maps_dword_modes() {
        for (value, mode) in [
            (0, Mode::Disabled),
            (1, Mode::NewWindow),
            (2, Mode::InputDisabled),
            (3, Mode::Inline),
            (4, Mode::Unrecognized(4)),
            (u32::MAX, Mode::Unrecognized(u32::MAX)),
        ] {
            assert_eq!(mode_from_registry(ERROR_SUCCESS, 4, value), mode);
        }
    }

    #[test]
    fn handles_missing_values_and_registry_errors() {
        for error in [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND] {
            assert_eq!(mode_from_registry(error, 4, 0), Mode::Missing);
        }
        for error in [ERROR_ACCESS_DENIED, ERROR_MORE_DATA, ERROR_UNSUPPORTED_TYPE] {
            assert_eq!(mode_from_registry(error, 4, 0), Mode::Unavailable(error));
        }
        for size in [0, 3, 5] {
            assert_eq!(
                mode_from_registry(ERROR_SUCCESS, size, 0),
                Mode::Unavailable(ERROR_INVALID_DATA)
            );
        }
    }

    #[test]
    #[ignore = "requires native sudo configuration in a windows vm"]
    fn reads_live_configuration() {
        let expected_mode = match std::env::var("MUDO_EXPECT_SUDO_MODE").unwrap().as_str() {
            "Disabled" => Mode::Disabled,
            "NewWindow" => Mode::NewWindow,
            "InputDisabled" => Mode::InputDisabled,
            "Inline" => Mode::Inline,
            other => panic!("unexpected sudo mode: {other}"),
        };
        let expected_build: u32 = std::env::var("MUDO_EXPECT_SUDO_BUILD")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(
            configuration(),
            Configuration {
                mode: expected_mode,
                build: Some(expected_build),
            }
        );
    }
}
