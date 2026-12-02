//! erasing whole block devices: disks and partitions. only linux erases them; macos and windows
//! refuse a device with code 1 and name their own way to erase a whole drive. the checks that keep
//! an erase away from a device in use are in `linux`, the other ways to erase a drive in `advice`.

use std::path::PathBuf;
use std::process::ExitCode;

use crate::cli::Cli;
use crate::document::{self, Code};
use crate::erase::Options;
use crate::run::refusal::plain;
use crate::storage::BadLink;

mod advice;
mod elsewhere;
#[cfg(target_os = "linux")]
pub(crate) mod linux;
mod refusal;

pub(crate) use refusal::refuse_paths;

/// what to do when the typed path cannot be asked for: `-y` does not answer it.
pub(crate) const NO_TERMINAL: &str = "run it from a terminal: a device is erased only after its path is typed, and -y does not skip that";

/// why the paths make no run at all.
#[derive(Debug)]
pub(crate) enum PathsRefused {
    /// a link that names no device the run may use.
    Link(PathBuf, BadLink),
    /// devices named together with files.
    Mixed,
}

/// true when the paths name devices. a run that mixes devices with other paths is refused, and so is a
/// symbolic link to a block device: the error is returned for the caller to print, before anything is done.
pub(crate) fn is_device_run(paths: &[PathBuf]) -> Result<bool, PathsRefused> {
    let mut devices = 0;
    for path in paths {
        if crate::storage::names_device(path)
            .map_err(|link| PathsRefused::Link(path.clone(), link))?
        {
            devices += 1;
        }
    }
    match devices {
        0 => Ok(false),
        count if count == paths.len() => Ok(true),
        _ => Err(PathsRefused::Mixed),
    }
}

/// erases the devices in `paths`, which `is_device_run` has already found to be all devices.
pub fn run(paths: &[PathBuf], cli: &Cli, opts: &Options) -> ExitCode {
    document::set_mode(document::Mode::Device, cli.dry_run);
    let unsupported = if cli.recursive {
        Some("-r cannot be used with devices: a device is erased as a whole")
    } else if cli.read_back {
        Some("--read-back is not supported for devices yet")
    } else {
        None
    };
    if let Some(text) = unsupported {
        crate::ui::refusal(Code::Device, None, &plain(text));
        return crate::run::stopped();
    }
    erase_devices(paths, cli, opts)
}

#[cfg(target_os = "linux")]
fn erase_devices(paths: &[PathBuf], cli: &Cli, opts: &Options) -> ExitCode {
    linux::erase(paths, cli, opts)
}

#[cfg(not(target_os = "linux"))]
fn erase_devices(paths: &[PathBuf], _cli: &Cli, _opts: &Options) -> ExitCode {
    elsewhere::refuse(paths)
}
