#!/usr/bin/env python3
"""run the packaged launcher with this recorder in place of each native executable."""

import fcntl
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import termios
import time


SIGNALS = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)


def record():
    if sys.argv[1:] == ["-0", "--files-from", "-"]:
        os.write(1, sys.stdin.buffer.read())
        return 37
    if sys.argv[1:] != ["signals"]:
        os.write(1, b"\0".join(map(os.fsencode, sys.argv[1:])))
        return 37

    # record the signal byte in the low-level handler, even if python is retrying a stdin read.
    signal.alarm(8)
    os.set_blocking(1, False)
    signal.set_wakeup_fd(1)
    for sig in SIGNALS:
        signal.signal(sig, lambda *_: None)
    os.write(1, b"t" if os.isatty(0) and os.isatty(2) else b"p")
    answer = sys.stdin.buffer.readline()
    os.write(1, answer)
    return 37


def check_argv(command):
    safe = [b"--", b"", b"-n", b"a b\n", "e\u0301\U0001f34e".encode(), b"\xef\xbb\xbf"]
    result = subprocess.run([*command, *safe], capture_output=True, timeout=5)
    assert result.returncode == 37 and result.stdout == b"\0".join(safe), result
    for suffix in (b"\xff", b"\xef\xbf\xbd"):
        result = subprocess.run([*command, b"--", b"name" + suffix], capture_output=True, timeout=5)
        assert result.returncode == 1 and not result.stdout, result
        assert b"--files-from" in result.stderr and b"-0" in result.stderr, result
    names = b"name\xff\0name\xef\xbf\xbd\0"
    result = subprocess.run(
        [*command, "-0", "--files-from", "-"], input=names, capture_output=True, timeout=5
    )
    assert result.returncode == 37 and result.stdout == names, result


def controlling_terminal():
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)


def check_suspend(child, terminal):
    os.write(terminal, b"\x1a")
    deadline = time.monotonic() + 3
    try:
        while time.monotonic() < deadline:
            pid, state = os.waitpid(child.pid, os.WNOHANG | os.WUNTRACED)
            if pid:
                assert os.WIFSTOPPED(state), state
                break
            time.sleep(0.01)
        else:
            raise AssertionError("ctrl+z did not suspend the launcher")
        os.write(terminal, b"answer\n")
        assert not select.select([child.stdout], [], [], 0.2)[0], "recorder still running"
    finally:
        os.kill(child.pid, signal.SIGCONT)


def check_signals(command, tty, group):
    if tty:
        writer, reader = os.openpty()
    else:
        reader, writer = os.pipe()
    try:
        with subprocess.Popen(
            [*command, "signals"],
            stdin=reader,
            stderr=reader if tty else subprocess.PIPE,
            stdout=subprocess.PIPE,
            start_new_session=True,
            preexec_fn=controlling_terminal if tty else None,
            bufsize=0,
        ) as child:
            def expect(expected):
                assert select.select([child.stdout], [], [], 3)[0], (tty, group, expected)
                actual = child.stdout.read(1)
                assert actual == expected, (tty, group, expected, actual)

            try:
                expect(b"t" if tty else b"p")
                for sig in SIGNALS:
                    (os.killpg if group else os.kill)(child.pid, sig)
                    expect(bytes([sig]))
                if tty and group:
                    os.write(writer, b"\x03")
                    expect(bytes([signal.SIGINT]))
                if tty and group and "-e" in command:
                    check_suspend(child, writer)
                else:
                    os.write(writer, b"answer\n")
                output, errors = child.communicate(timeout=3)
                assert child.returncode == 37 and output == b"answer\n", (tty, group, output, errors)
            finally:
                if child.poll() is None:
                    child.kill()
    finally:
        os.close(writer)
        os.close(reader)


if __name__ == "__main__":
    if Path(sys.argv[0]).name == "mudo":
        sys.exit(record())
    if sys.argv[1] == "argv":
        check_argv(sys.argv[2:])
    else:
        for tty in (False, True):
            for group in (True, False):
                check_signals(sys.argv[2:], tty, group)
