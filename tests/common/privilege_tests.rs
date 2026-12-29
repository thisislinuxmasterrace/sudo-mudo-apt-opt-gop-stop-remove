use std::process::Command;

#[test]
fn missing_sudo_skips_only_privileged_tests_and_fails_in_ci() {
    // a separate process isolates the cached probe and the empty search path.
    let empty = tempfile::tempdir().unwrap();
    let run = |test: &str, ci: bool| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", test])
            .env("PATH", empty.path())
            .env_remove("RUST_TEST_NOCAPTURE")
            .env_remove("MUDO_GOLDEN_BLESS")
            .env_remove("CI");
        if ci {
            command.env("CI", "1");
        }
        let out = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("running 1 test"), "{out:?}");
        out
    };

    let privileged = "sudo_requires_the_full_command_for_help_and_version";
    let local = run(privileged, false);
    assert!(local.status.success(), "{local:?}");
    assert!(
        String::from_utf8_lossy(&local.stderr).contains("skipped privileged tests in invocation"),
        "{local:?}"
    );

    let required = run(privileged, true);
    assert!(!required.status.success(), "{required:?}");
    assert!(
        String::from_utf8_lossy(&required.stdout).contains("cannot run privileged tests"),
        "{required:?}"
    );

    let direct = run("direct_invocation_refuses_help_version_and_erase", true);
    assert!(direct.status.success(), "{direct:?}");
}
