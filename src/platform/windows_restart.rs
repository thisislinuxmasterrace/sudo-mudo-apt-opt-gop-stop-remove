//! the restart manager: the processes that hold a file open, and closing the listed ones for
//! `--kill-holders` only while no other process holds the file.

use std::fs;
use std::io;
use std::iter::once;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, Prefix};
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RM_UNIQUE_PROCESS, RmEndSession, RmForceShutdown,
    RmGetList, RmRegisterResources, RmShutdown, RmStartSession,
};

const RM_LIST_ATTEMPTS: usize = 3;

/// a process that holds a file open, as reported by the restart manager. `start` is its creation
/// time, so a reused pid is not mistaken for the process that was listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    pub name: String,
    pub start: u64,
}

/// processes holding `path` open, according to the restart manager. read-only.
pub fn holders(path: &Path) -> io::Result<Vec<Holder>> {
    Ok(registered_session(path)?
        .file_holders()?
        .iter()
        .map(holder_from)
        .collect())
}

/// the read-only restart manager session used to list and recheck the file's holders.
pub struct HolderSession(RmSession);

/// lists the processes holding `path` open and keeps the session for `HolderSession::shut_down`.
pub fn holder_session(path: &Path) -> io::Result<(Vec<Holder>, HolderSession)> {
    let session = registered_session(path)?;
    let listed = session.file_holders()?.iter().map(holder_from).collect();
    Ok((listed, HolderSession(session)))
}

impl HolderSession {
    /// close the confirmed holders in a session that has no file resources registered.
    pub fn shut_down(&self, shown: &[Holder]) -> io::Result<()> {
        let current = self.0.file_holders()?;
        let holders = current.iter().map(holder_from).collect::<Vec<_>>();
        if !only_shown(shown, &holders) {
            return Err(io::Error::other(
                "a process that was not listed holds the file now, none were closed and the file is kept",
            ));
        }
        if current.is_empty() {
            return Ok(());
        }
        // restart manager refreshes the list during shutdown, so register only the
        // approved process identities, without the file whose holders can change.
        let processes = current.iter().map(|info| info.Process).collect::<Vec<_>>();
        let shutdown = RmSession::start()?;
        shutdown.register_processes(&processes)?;
        if !only_shown(&holders, &list_holders(&shutdown)?) {
            return Err(io::Error::other(
                "a process that was not listed holds the file now, none were closed and the file is kept",
            ));
        }
        rm_force_shutdown(&shutdown)
    }
}

fn list_holders(session: &RmSession) -> io::Result<Vec<Holder>> {
    Ok(session.process_list()?.iter().map(holder_from).collect())
}

/// true when every process in `current` is also in `shown`, matched by pid and start time.
pub(super) fn only_shown(shown: &[Holder], current: &[Holder]) -> bool {
    current.iter().all(|now| {
        shown
            .iter()
            .any(|s| s.pid == now.pid && s.start == now.start)
    })
}

/// a restart manager session, ended on drop.
struct RmSession(u32);

impl RmSession {
    /// starts a session. sessions are never joined, so the key is not used.
    fn start() -> io::Result<Self> {
        let mut handle = 0u32;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        // safety: handle and key are writable; key has CCH_RM_SESSION_KEY + 1 wide chars, as required.
        let code = unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) };
        check_rm(code)?;
        Ok(Self(handle))
    }

    /// registers one file. `wide_path` must be nul-terminated.
    fn register(&self, wide_path: &[u16]) -> io::Result<()> {
        let files = [wide_path.as_ptr()];
        // safety: files holds one pointer to a nul-terminated string that outlives the call;
        // no applications or services are passed (null pointers with count 0).
        let code = unsafe {
            RmRegisterResources(self.0, 1, files.as_ptr(), 0, ptr::null(), 0, ptr::null())
        };
        check_rm(code)
    }

    fn register_processes(&self, processes: &[RM_UNIQUE_PROCESS]) -> io::Result<()> {
        let count = u32::try_from(processes.len()).map_err(io::Error::other)?;
        // safety: processes holds count initialized entries and the unused resource lists are empty.
        let code = unsafe {
            RmRegisterResources(
                self.0,
                0,
                ptr::null(),
                count,
                processes.as_ptr(),
                0,
                ptr::null(),
            )
        };
        check_rm(code)
    }

    fn file_holders(&self) -> io::Result<Vec<RM_PROCESS_INFO>> {
        let mut holders = self.process_list()?;
        let current_pid = std::process::id();
        // the read-only guard can hold an attribute handle while restart manager lists the file.
        holders.retain(|info| info.Process.dwProcessId != current_pid);
        Ok(holders)
    }

    /// returns the processes using the registered resources. queries the size first and
    /// retries if the list grew in between.
    fn process_list(&self) -> io::Result<Vec<RM_PROCESS_INFO>> {
        let mut capacity = 0u32;
        let mut reasons = 0u32;
        for _ in 0..RM_LIST_ATTEMPTS {
            let mut list = vec![RM_PROCESS_INFO::default(); capacity as usize];
            let mut needed = 0u32;
            let mut written = capacity;
            let buf = if list.is_empty() {
                ptr::null_mut()
            } else {
                list.as_mut_ptr()
            };
            // safety: buf is either null with written == 0, or points to `written` writable entries;
            // needed and reasons are valid out pointers.
            let code = unsafe { RmGetList(self.0, &mut needed, &mut written, buf, &mut reasons) };
            match code {
                ERROR_SUCCESS => {
                    list.truncate(written as usize);
                    return Ok(list);
                }
                ERROR_MORE_DATA => capacity = needed,
                _ => return Err(io::Error::from_raw_os_error(code as i32)),
            }
        }
        Err(io::Error::from_raw_os_error(ERROR_MORE_DATA as i32))
    }
}

impl Drop for RmSession {
    fn drop(&mut self) {
        // safety: the handle came from a successful RmStartSession and is ended only here.
        // the result is ignored: drop cannot report it, and the session is local.
        unsafe { RmEndSession(self.0) };
    }
}

/// starts a session that has `path` registered.
fn registered_session(path: &Path) -> io::Result<RmSession> {
    let wide = rm_path(path)?;
    let session = RmSession::start()?;
    session.register(&wide)?;
    Ok(session)
}

/// force-stops the applications using the session's resources.
fn rm_force_shutdown(session: &RmSession) -> io::Result<()> {
    // safety: session.0 is a live session; no status callback is passed.
    let code = unsafe { RmShutdown(session.0, RmForceShutdown as u32, None) };
    check_rm(code)
}

/// converts a restart manager entry. the app name is a fixed buffer, read up to its first nul.
fn holder_from(info: &RM_PROCESS_INFO) -> Holder {
    let len = info
        .strAppName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.strAppName.len());
    let created = info.Process.ProcessStartTime;
    Holder {
        pid: info.Process.dwProcessId,
        name: String::from_utf16_lossy(&info.strAppName[..len]),
        start: (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
    }
}

/// restart manager calls return the error code directly and do not set GetLastError.
fn check_rm(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

/// canonical path for restart manager. the `\\?\` prefix is dropped for drive paths
/// because the restart manager expects the plain dos form.
fn rm_path(path: &Path) -> io::Result<Vec<u16>> {
    let canonical = fs::canonicalize(path)?;
    let start = match canonical.components().next() {
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::VerbatimDisk(_)) => 4,
        _ => 0,
    };
    let wide: Vec<u16> = canonical.as_os_str().encode_wide().collect();
    Ok(wide[start..].iter().copied().chain(once(0)).collect())
}
