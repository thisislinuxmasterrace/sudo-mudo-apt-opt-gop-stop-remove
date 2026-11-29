use std::fs::File;
use std::io;

use nix::NixPath;
use nix::fcntl::{OFlag, open, openat};
use nix::sys::stat::Mode;

fn directory_flags() -> OFlag {
    #[cfg(target_os = "linux")]
    let access = OFlag::O_PATH;
    #[cfg(not(target_os = "linux"))]
    let access = OFlag::O_RDONLY;
    access | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC
}

pub(crate) fn open_directory<P: ?Sized + NixPath>(path: &P) -> io::Result<File> {
    Ok(File::from(open(path, directory_flags(), Mode::empty())?))
}

pub(crate) fn open_parent(dir: &File) -> io::Result<File> {
    Ok(File::from(openat(
        dir,
        c"..",
        directory_flags(),
        Mode::empty(),
    )?))
}
