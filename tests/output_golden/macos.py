#!/usr/bin/env python3
"""capture and compare the macos output from the cli: pipes, and a terminal for the questions."""

import argparse
import difflib
import errno
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import subprocess
import sys
import tempfile
import termios
import time


PREFIX = ["apt", "opt", "gop", "stop", "remove"]
# a question is asked only when stdin and stderr are terminals, so in a pipe these cases stop with
# exit code 2. each one also runs with both on a terminal, where the answer is typed at the question.
TERMINAL_CASES = {"decline-terminal": "decline", "wipe-decline-terminal": "wipe-decline"}
ANSWER = b"n\n"
# the erase card and the free-space card end their questions alike.
QUESTIONS = (b"[y/N/?] ",)
# the free-space card describes the runner's volume: its free space, mount point, medium and
# snapshots. the corpus keeps the card's shape and its fixed lines; the facts and the verdict
# become placeholders, checked to be there.
SIZE = r"[0-9]+(?:\.[0-9]+)? (?:b|kib|mib|gib|tib)"
FREE_SPACE_CARD = re.compile(
    r"(?m)^  free space of <tmp>  " + SIZE + r"\n((?:    [^\n]*\n)+)\n  [^\n]* the fill [^\n]*\n"
)
FREE_SPACE_QUESTION = re.compile(
    r"(erase the free space of <tmp> \()" + SIZE + r"(\)\? \[y/N/\?\])"
)
TIMESTAMP = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z")
RUN_ID = re.compile(r"[0-9a-f]{32}")
HIDDEN = re.compile(r"\.[0-9a-f]{16}")
# the corpus keeps the program name as printed and drops the release number.
VERSION = re.compile(r" [0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?\n\Z")
# the runner decides how many local snapshots its volume has: only known or null is recorded, and
# the reason that a count above 0 adds is dropped with it.
SNAPSHOT_COUNT = re.compile(r'"snapshots":[0-9]+')
SNAPSHOT_REASON = re.compile(
    r',"the volume has (?:local snapshots|shadow copies);'
    r' whether they keep old versions of this object is unknown"'
)


# the time a result line names (` in 11 s`, ` in 23 min 18 s`, ` in 2 h 5 min`) depends on the
# runner, so it is left out of result lines, as on linux.
ELAPSED = re.compile(
    r"(?m)^((?:\x1b\[32m)?erased(?:\x1b\[0m)? [^\n]*?)"
    r" in [0-9]+ (?:h [0-9]+ min|min [0-9]+ s|s)(?![0-9A-Za-z])"
)


def without_times(text):
    return ELAPSED.sub(r"\1", text)


def free_space_card(text):
    def card(match):
        if " stays full while this runs: programs writing to it may fail\n" not in match.group(1):
            raise ValueError(f"the free-space card lost a fact: {match.group(0)}")
        return "  free space of <tmp>  <size>\n    <volume facts>\n\n  <fill verdict>\n"

    return FREE_SPACE_QUESTION.sub(r"\1<size>\2", FREE_SPACE_CARD.sub(card, text))


# the json document lists the snapshots as a copy only while the count is above 0, so the copy is
# dropped. its release number changes with every version, and the free space of the runner's volume
# with every run.
SNAPSHOT_COPY = re.compile(
    r',?\{"kind":"snapshots","scope":"volume","tool":"tmutil","count":[0-9]+,"fails":false\}'
)
TOOL_VERSION = re.compile(r'"tool_version":"[^"]*"')
FREE_BYTES = re.compile(r'"free_bytes":[0-9]+')


# the card lists the volume's local snapshots as a copy only while the count is above 0, and the
# erase then names them as still there. a block that holds nothing else reads like no copies, and the
# detectors that ran are left out of that line in both cases.
CARD_SNAPSHOTS = re.compile(
    r"(?m)^  copies of known kinds:\n    snapshots: the volume has [0-9]+ local snapshots?"
    r" that may keep old versions\n(?!    )"
)
NO_COPIES = re.compile(r"(?m)^  no copies of known kinds found \([^)\n]*\)$")
STILL_THERE = re.compile(
    r"(?m)^(?:warning: [^\n]*: )?still there: [0-9]+ local snapshots?\n"
)
# `check` prints the snapshots under the path, after the line that no copy of it was found.
CHECK_SNAPSHOTS = re.compile(
    r"(?m)^  snapshots: the volume has [0-9]+ local snapshots? that may keep old versions\n"
)


def card_snapshots(text):
    text = CHECK_SNAPSHOTS.sub("", text)
    text = CARD_SNAPSHOTS.sub("  no copies of known kinds found (<detectors>)\n", text)
    text = NO_COPIES.sub("  no copies of known kinds found (<detectors>)", text)
    return STILL_THERE.sub("", text)


def volume_facts(text):
    text = SNAPSHOT_COPY.sub("", text).replace('"copies":[,', '"copies":[')
    text = TOOL_VERSION.sub('"tool_version":"<version>"', text)
    text = FREE_BYTES.sub('"free_bytes":"<n>"', text)
    return SNAPSHOT_REASON.sub("", SNAPSHOT_COUNT.sub('"snapshots":"<n>"', text))


def environment():
    env = os.environ.copy()
    for name in ("SUDO_UID", "SUDO_GID", "SUDO_USER", "SUDO_COMMAND"):
        env.pop(name, None)
    env.update(LC_ALL="C", TERM="dumb", NO_COLOR="1")
    return env


def read_log(log, normalize, sudo, env):
    if not log.exists():
        return None
    data = subprocess.run(
        [sudo, "-n", "/bin/cat", log], capture_output=True, check=True, env=env, timeout=10
    ).stdout
    records = ""
    for line in normalize(data).splitlines(keepends=True):
        record = json.loads(line)
        # every record but `target` has a time; `start` also has the run id.
        if record["type"] != "target":
            timestamp = record["time"]
            if not TIMESTAMP.fullmatch(timestamp):
                raise ValueError(f"unexpected log timestamp: {timestamp}")
            line = line.replace(f'"time":"{timestamp}"', '"time":"<time>"', 1)
        # a `started` record names the random hidden name the file is written under.
        if record["type"] == "started":
            name = record["hidden"].rsplit("/", 1)[-1]
            if not HIDDEN.fullmatch(name):
                raise ValueError(f"unexpected hidden name: {name}")
            line = line.replace(f'/{name}"', '/.<hidden>"', 1)
        if record["type"] == "start":
            run_id = record["run_id"]
            if not RUN_ID.fullmatch(run_id):
                raise ValueError(f"unexpected log run id: {run_id}")
            line = line.replace(f'"run_id":"{run_id}"', '"run_id":"<run_id>"', 1)
        records += line
    return records


def cases(file, tree, log, root):
    return {
        "dry": ["--dry-run", file],
        "json": ["--dry-run", "--json", file],
        "exclude-json": ["-r", "--exclude", "child", "--dry-run", "--json", tree],
        "decline": ["--log", log, file],
        "erase-file": ["-f", "--log", log, file],
        "erase-tree": ["-rf", "--log", log, tree],
        "exclude": ["-rf", "--exclude", "child", "--log", log, tree],
        "existing-log": ["-f", "--log", log, file],
        "nested-log": ["-rf", "--log", log, tree],
        "missing": ["-f", file, root / "missing"],
        "directory": ["-f", tree],
        "root": ["-r", "--dry-run", "/"],
        "protected": ["-r", "--dry-run", "/System"],
        "wipe-dry": ["free-space", root, "--dry-run"],
        "wipe-decline": ["free-space", root],
        "wipe-file": ["free-space", file, "--dry-run"],
        "details-wipe-file": ["free-space", "-n", "-v", file],
        "check-none": ["check", file],
        "check-found": ["check", file],
        "check-erasing": ["check", "-y", file],
        "check-missing": ["check", root / "missing"],
        "json-without-dry": ["--json", file],
        "json-with-wipe": ["free-space", "--dry-run", "--json", root],
        "log-with-wipe": ["free-space", "--log", log, root],
        # refused by name before anything is opened: every mac has disk0.
        "device": ["--dry-run", "/dev/disk0"],
        "device-mixed": ["--dry-run", "/dev/null", file],
        "stdin-needs-force": ["--files-from", "-"],
        "no-paths": [],
        "unknown-option": ["--no-such-flag", file],
        "zero-passes": ["--passes", "0", file],
        "short-help": ["-h"],
        "help": ["--help"],
        "version": ["--version"],
    }


def run_on_terminal(command, env, timeout):
    """runs with stdin and stderr on a new pty and types the answer once the question shows; the
    terminal text, echo included, stands for stderr. a new session has no controlling terminal, so
    sudo reads this pty directly instead of putting a terminal of its own in between."""
    master, slave = os.openpty()
    attributes = termios.tcgetattr(slave)
    # no output processing, so lines end in "\n" as in a pipe.
    attributes[1] &= ~termios.OPOST
    termios.tcsetattr(slave, termios.TCSANOW, attributes)
    try:
        process = subprocess.Popen(
            command, stdin=slave, stdout=subprocess.PIPE, stderr=slave, env=env,
            start_new_session=True,
        )
    finally:
        os.close(slave)
    deadline = time.monotonic() + timeout
    streams = selectors.DefaultSelector()
    streams.register(master, selectors.EVENT_READ, "terminal")
    streams.register(process.stdout, selectors.EVENT_READ, "stdout")
    output = {"terminal": b"", "stdout": b""}
    answered = False
    try:
        while streams.get_map():
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                process.kill()
                raise TimeoutError(f"no end on the terminal: {output['terminal']!r}")
            for key, _ in streams.select(remaining):
                try:
                    chunk = os.read(key.fd, 4096)
                except OSError as error:
                    # the master reports eio once the last slave descriptor is closed.
                    if error.errno != errno.EIO:
                        raise
                    chunk = b""
                if not chunk:
                    streams.unregister(key.fileobj)
                    continue
                output[key.data] += chunk
                if not answered and output["terminal"].removesuffix(b"\x1b[0m").endswith(QUESTIONS):
                    os.write(master, ANSWER)
                    answered = True
    finally:
        os.close(master)
        process.stdout.close()
    return process.wait(timeout=10), output["stdout"], output["terminal"]


def run_case(binary, sudo, case, quiet, env):
    with tempfile.TemporaryDirectory(prefix="mudo-golden-", dir="/private/tmp") as tmp:
        root = Path(tmp)
        file = root / "data"
        tree = root / "tree"
        log = (tree if case == "nested-log" else root) / "erase.log"
        file.write_bytes(b"sensitive data")
        tree.mkdir()
        (tree / "child").write_bytes(b"sensitive data")
        if case == "existing-log":
            log.write_bytes(b"existing log")
        if case == "check-found":
            (root / "data~").write_bytes(b"sensitive data")

        base = TERMINAL_CASES.get(case, case)
        args = [file] if case == "direct" else cases(file, tree, log, root)[base]
        command = [binary, *PREFIX] if case == "direct" else [sudo, "-n", binary, *PREFIX]
        # `-q` goes after a mode word, which counts only as the first word.
        if args[:1] in (["free-space"], ["check"]):
            command.append(args.pop(0))
        if quiet:
            command.append("-q")
        if case in TERMINAL_CASES:
            returncode, raw_stdout, raw_stderr = run_on_terminal([*command, *args], env, 30)
        else:
            result = subprocess.run(
                [*command, *args], input=ANSWER, capture_output=True, env=env, timeout=30
            )
            returncode, raw_stdout, raw_stderr = result.returncode, result.stdout, result.stderr

        def normalize(data):
            return data.decode("utf-8").replace(tmp, "<tmp>")

        stdout, stderr = normalize(raw_stdout), without_times(normalize(raw_stderr))
        if base in ("wipe-dry", "wipe-decline"):
            stdout, stderr = free_space_card(stdout), free_space_card(stderr)
        if case == "version":
            stdout = VERSION.sub(" <version>\n", stdout)
        if case == "existing-log" and log.read_bytes() != b"existing log":
            raise ValueError("the existing log changed")
        record = None if case == "existing-log" else read_log(log, normalize, sudo, env)
        stdout = card_snapshots(volume_facts(stdout))
        stderr = card_snapshots(stderr)
        record = None if record is None else volume_facts(record)
        if returncode < 0:
            raise ValueError(f"{case} terminated by signal {-returncode}")
        return [returncode, stdout, stderr, record]


def collect(binary):
    env = environment()
    sudo = shutil.which("sudo")
    available = sudo and subprocess.run(
        [sudo, "-n", "/usr/bin/true"], capture_output=True, env=env, timeout=10
    ).returncode == 0
    names = ["direct"]
    if available:
        names.extend(cases(None, None, None, Path(".")))
        names.extend(TERMINAL_CASES)
    else:
        print("macos golden: non-interactive sudo unavailable", file=sys.stderr)

    def modes(case):
        if case in TERMINAL_CASES:
            return (("terminal", False), ("terminal-quiet", True))
        return (("pipe", False), ("quiet", True))

    report = {
        case: {mode: run_case(binary, sudo, case, quiet, env) for mode, quiet in modes(case)}
        for case in names
    }
    version = report["version"]["pipe"] if available else None
    if version and (version[0] != 0 or not version[1].endswith(" <version>\n")):
        raise ValueError(f"could not invoke the cli through sudo: {report['version']}")
    return report


def serialize(report):
    return json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("capture", "check"))
    parser.add_argument("binary", type=Path)
    parser.add_argument("corpus", type=Path)
    parser.add_argument(
        "--actual", type=Path, help="check: write the actual output here when it differs"
    )
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("this corpus requires macos")
    actual = collect(args.binary.resolve(strict=True))
    if args.mode == "capture":
        args.corpus.write_text(serialize(actual), encoding="utf-8")
        return
    expected = json.loads(args.corpus.read_text(encoding="utf-8"))
    complete = set(actual) != {"direct"}
    if not complete:
        expected = {"direct": expected["direct"]}
    if actual != expected:
        if args.actual and complete:
            args.actual.parent.mkdir(parents=True, exist_ok=True)
            args.actual.write_text(serialize(actual), encoding="utf-8")
            print(f"actual output in {args.actual}", file=sys.stderr)
        sys.stderr.writelines(difflib.unified_diff(
            serialize(expected).splitlines(keepends=True),
            serialize(actual).splitlines(keepends=True),
            fromfile=str(args.corpus),
            tofile="actual",
        ))
        raise SystemExit(1)


if __name__ == "__main__":
    main()
