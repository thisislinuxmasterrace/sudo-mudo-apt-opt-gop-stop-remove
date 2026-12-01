#!/usr/bin/env python3
"""capture and compare the macos pipe output from the cli."""

import argparse
import difflib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


PREFIX = ["apt", "opt", "gop", "stop", "remove"]
FREE_SPACE = re.compile(
    r"(?m)^(  free space \(including blocks reserved for root\): )"
    r"[0-9]+(?:\.[0-9]+)? (?:bytes|kib|mib|gib|tib|pib)$"
)
TIMESTAMP = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z")
# the corpus keeps the program name as printed and drops the release number.
VERSION = re.compile(r" [0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?\n\Z")
# whether the runner's volume reports flash decides this warning. the json and log cases record the
# medium as captured; the warning is dropped from stderr like on linux and checked against that
# medium instead, so it is optional but consistent within a case.
FLASH = re.compile(
    r"(?m)^[^\n]*: on a flash \(non-rotational\) device,"
    r" the device may keep old data in blocks it remapped\n"
)
# the runner decides how many local snapshots its volume has: only known or null is recorded, and
# the reason that a count above 0 adds is dropped with it.
SNAPSHOT_COUNT = re.compile(r'"snapshots":[0-9]+')
SNAPSHOT_REASON = re.compile(
    r',"the volume has (?:local snapshots|shadow copies);'
    r' whether they keep old versions of this object is unknown"'
)


def strip_flash(text):
    """drop the flash warning lines, and the gap after a block that held nothing else."""
    stripped, count = FLASH.subn("", text)
    if count and stripped.startswith("\n"):
        stripped = stripped[1:]
    return stripped, count > 0


def volume_facts(text):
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
        timestamp = json.loads(line)["time"]
        if not TIMESTAMP.fullmatch(timestamp):
            raise ValueError(f"unexpected log timestamp: {timestamp}")
        records += line.replace(f'"time":"{timestamp}"', '"time":"<time>"', 1)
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
        "wipe-dry": ["--wipe-free", root, "--dry-run"],
        "wipe-decline": ["--wipe-free", root],
        "wipe-file": ["--wipe-free", file, "--dry-run"],
        "explain-wipe-file": ["--explain", "--wipe-free", file],
        "json-without-dry": ["--json", file],
        "json-with-wipe": ["--dry-run", "--json", "--wipe-free", root],
        "log-with-wipe": ["--log", log, "--wipe-free", root],
        "stdin-needs-force": ["--files-from", "-"],
        "no-paths": [],
        "unknown-option": ["--no-such-flag", file],
        "zero-passes": ["--passes", "0", file],
        "short-help": ["-h"],
        "help": ["--help"],
        "version": ["--version"],
    }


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

        args = [file] if case == "direct" else cases(file, tree, log, root)[case]
        command = [binary, *PREFIX] if case == "direct" else [sudo, "-n", binary, *PREFIX]
        if quiet:
            command.append("-q")
        result = subprocess.run(
            [*command, *args], input=b"n\n", capture_output=True, env=env, timeout=30
        )

        def normalize(data):
            return data.decode("utf-8").replace(tmp, "<tmp>")

        stdout, stderr = normalize(result.stdout), normalize(result.stderr)
        if case == "wipe-dry":
            stdout = FREE_SPACE.sub(r"\1<size>", stdout)
        if case == "wipe-decline":
            stderr = FREE_SPACE.sub(r"\1<size>", stderr)
        if case == "version":
            stdout = VERSION.sub(" <version>\n", stdout)
        if case == "existing-log" and log.read_bytes() != b"existing log":
            raise ValueError("the existing log changed")
        record = None if case == "existing-log" else read_log(log, normalize, sudo, env)
        stderr, flash = strip_flash(stderr)
        stdout = volume_facts(stdout)
        record = None if record is None else volume_facts(record)
        recorded = stdout + (record or "")
        if '"medium":' in recorded and flash != ('"medium":"flash"' in recorded):
            raise ValueError(f"{case}: the flash warning does not match the recorded medium")
        if result.returncode < 0:
            raise ValueError(f"{case} terminated by signal {-result.returncode}")
        return [result.returncode, stdout, stderr, record]


def collect(binary):
    env = environment()
    sudo = shutil.which("sudo")
    available = sudo and subprocess.run(
        [sudo, "-n", "/usr/bin/true"], capture_output=True, env=env, timeout=10
    ).returncode == 0
    names = ["direct"]
    if available:
        names.extend(cases(None, None, None, Path(".")))
    else:
        print("macos golden: non-interactive sudo unavailable", file=sys.stderr)
    report = {
        case: {
            mode: run_case(binary, sudo, case, quiet, env)
            for mode, quiet in (("pipe", False), ("quiet", True))
        }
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
