use std::io::ErrorKind::{NotFound, PermissionDenied};
use std::io::Write;
use std::process::Command;
use std::sync::OnceLock;

use nix::unistd::geteuid;

pub fn skip(reason: &str) -> bool {
    assert!(
        std::env::var_os("CI").is_none()
            && std::env::var_os("MUDO_GOLDEN_BLESS").is_none_or(|value| value.is_empty()),
        "cannot run privileged tests: {reason}"
    );
    // libtest captures eprintln! and counts early returns as passes.
    static REPORTED: OnceLock<()> = OnceLock::new();
    REPORTED.get_or_init(|| {
        writeln!(
            std::io::stderr().lock(),
            "skipped privileged tests in {}: {reason}",
            env!("CARGO_CRATE_NAME")
        )
        .unwrap();
    });
    false
}

// probe sudo separately. failures of the program under test must always reach its assertions.
fn probe_sudo() -> Option<String> {
    match Command::new("sudo").args(["-n", "true"]).output() {
        Ok(out) if out.status.success() => None,
        Ok(out) if out.status.code() == Some(1) => Some(format!(
            "sudo -n true failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Ok(out) => panic!("sudo -n true ended unexpectedly: {}", out.status),
        Err(err) if matches!(err.kind(), NotFound | PermissionDenied) => {
            Some(format!("cannot start sudo -n true: {err}"))
        }
        Err(err) => panic!("cannot start sudo -n true: {err}"),
    }
}

pub fn sudo() -> bool {
    static UNAVAILABLE: OnceLock<Option<String>> = OnceLock::new();
    UNAVAILABLE
        .get_or_init(probe_sudo)
        .as_deref()
        .is_none_or(skip)
}

// mounting, changing ownership and signaling the elevated child need root in the test itself.
pub fn root() -> bool {
    sudo() && running_as_root()
}

pub fn running_as_root() -> bool {
    geteuid().is_root() || skip("the test process needs root")
}

// resource limits are set before exec, so these tests start the binary directly.
pub fn runner() -> bool {
    (geteuid().is_root() && std::env::var_os("SUDO_UID").is_some())
        || skip("the test process must run through sudo")
}
