#!/usr/bin/env python3
"""exercise interrupt handling on dedicated ext4 or vfat loop mounts in a guest."""

import argparse
from collections import Counter
from dataclasses import dataclass
import json
import os
from pathlib import Path
import random
import re
import selectors
import signal
import stat
import subprocess
import sys
import tempfile
import time


NAME = "signal-target:"
SCENARIOS = ("file", "tree", "read-back", "logged-files", "logged-tree", "many", "wipe")
SIGNALS = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)
MIB = 1024 * 1024
PAYLOAD = b"\x55" * MIB
SENTINEL = b"interrupt campaign sentinel\n"
MAX_OUTPUT = 256 * 1024
MAX_FAILURES = 8


class Failure(Exception):
    pass


def require(condition, message):
    if not condition:
        raise Failure(message)


def query(*args):
    return subprocess.run(
        args, capture_output=True, text=True, check=True, timeout=5,
    ).stdout


def check_environment(binary, mount, filesystem):
    require(sys.platform == "linux" and os.geteuid() == 0, "requires linux and root")
    require(query("systemd-detect-virt", "--vm").strip() in {"kvm", "qemu"},
            "requires a kvm or qemu guest")
    require(binary.is_absolute() and binary.is_file() and os.access(binary, os.X_OK),
            "mudo must be an absolute executable file")
    mounts = json.loads(query(
        "findmnt", "--json", "--mountpoint", str(mount),
        "--output", "target,fstype,source,fsroot",
    ))["filesystems"]
    require(len(mounts) == 1, "expected one dedicated mount")
    entry = mounts[0]
    require(entry["target"] == str(mount) and entry["fstype"] == filesystem
            and entry["fsroot"] == "/" and re.fullmatch(r"/dev/loop[0-9]+", entry["source"]),
            f"{mount}: expected a dedicated {filesystem} loop mount")


@dataclass
class Fixture:
    root: Path
    targets: list[Path]
    objects: dict[Path, int | None]
    options: list[str]
    log: Path | None
    # bytes the `later` profile lets the one pass write into a single target before the signal.
    later_bytes: int
    free_bytes: int


def make_fixture(root, scenario, profile):
    (root / "sentinel.bin").write_bytes(SENTINEL)
    objects = {}
    # one pass of random data: the log records every written file as overwritten.
    options = ["-f", "-v"]
    log = root / "erase.jsonl" if scenario.startswith("logged-") else None
    if log:
        options.extend(("--log", str(log)))
    if scenario == "read-back":
        options.append("--read-back")

    def file(path, size):
        with path.open("xb") as output:
            remaining = size
            while remaining:
                written = output.write(PAYLOAD[:remaining])
                remaining -= written
        objects[path] = size

    # one pass writes each file once: the active file is large enough that the pass is still running
    # when the signal arrives, and small enough that two of them fit on the 96 mib filesystem.
    active_size = {"control": 64 * 1024, "ready": 8 * MIB, "active": 16 * MIB,
                   "later": 24 * MIB, "retry": 32 * MIB}[profile]
    if scenario == "wipe":
        # the mode word comes first after the five words.
        options.insert(0, "free-space")
        options.append(str(root))
        targets = []
    elif scenario in {"tree", "logged-tree"}:
        options.append("-r")
        tree = root / "tree"
        sub = tree / "sub"
        sub.mkdir(parents=True)
        objects.update({tree: None, sub: None})
        file(sub / "main.bin", active_size)
        file(sub / "small.bin", 24 * 1024)
        file(tree / "side.bin", 48 * 1024)
        targets = [tree]
    else:
        count = {"logged-files": 4, "many": 24}.get(scenario, 1)
        targets = [root / f"file-{index:02}.bin" for index in range(count)]
        for index, path in enumerate(targets):
            size = (active_size if index == 0 or (index == 1 and profile == "later")
                    else (16 + index) * 1024)
            file(path, size + index)
    options.extend(map(str, targets))
    space = os.statvfs(root)
    return Fixture(root, targets, objects, options, log, active_size // 2,
                   space.f_bfree * space.f_frsize)


@dataclass
class Run:
    code: int
    delivered: bool
    output: str


def signal_caught(proc, sig):
    try:
        status = (proc / "status").read_text()
    except (FileNotFoundError, ProcessLookupError):
        return False
    mask = re.search(r"^SigCgt:\s+([0-9a-f]+)$", status, re.MULTILINE)
    return mask is not None and bool(int(mask[1], 16) & (1 << (sig - 1)))


def written_bytes(proc):
    """bytes the process has passed to write calls so far, or None once it is gone."""
    try:
        io = (proc / "io").read_text()
    except (FileNotFoundError, ProcessLookupError):
        return None
    count = re.search(r"^wchar:\s+([0-9]+)$", io, re.MULTILINE)
    return None if count is None else int(count[1])


def same_process(proc, binary, root):
    try:
        return (os.path.samestat((proc / "exe").stat(), binary)
                and os.path.samestat((proc / "cwd").stat(), root))
    except (FileNotFoundError, ProcessLookupError):
        return False


def invoke(binary, fixture, sig, profile, delay):
    command = [
        "sudo", "-n", "sh", "-c", "printf 'signal-target:%s\\n' \"$$\" >&2; exec \"$@\"",
        "sh", str(binary), "apt", "opt", "gop", "stop", "remove", *fixture.options,
    ]
    binary_stat = binary.stat()
    root_stat = fixture.root.stat()
    child = subprocess.Popen(
        command, cwd=fixture.root, start_new_session=True, stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    proc = None
    pidfd = None
    confirmed = delivered = False
    ready_at = None
    output = bytearray()
    pending = b""
    active = False
    eof = False
    pass_prefix = b"  pass 1/"
    # with one target, `later` signals inside the one pass, once part of the file is written; with
    # several, it signals in the pass of the second target.
    # the count is absolute: before the pass the process has written only its few lines of stderr,
    # and a baseline read when the pass line arrives could already include much of the file.
    later_inside = profile == "later" and len(fixture.targets) == 1
    pass_started = False
    target_number = 2 if profile == "later" and len(fixture.targets) > 1 else 1
    # `-v` names each file once it is erased: the target being written is one past the targets
    # named so far.
    current_target = 1
    target_lines = tuple(b"erased " + bytes(target) + b" (" for target in fixture.targets)
    deadline = time.monotonic() + 45
    completed = False
    try:
        with selectors.DefaultSelector() as selector:
            selector.register(child.stdout, selectors.EVENT_READ)
            while not (eof and child.poll() is not None):
                now = time.monotonic()
                require(now < deadline, "mudo invocation timed out")
                if proc is not None and pidfd is not None:
                    confirmed = confirmed or same_process(proc, binary_stat, root_stat)
                    if later_inside and pass_started and not active:
                        written = written_bytes(proc)
                        active = written is not None and written >= fixture.later_bytes
                    if (sig is not None and not delivered and confirmed
                            and (profile == "ready" or active) and signal_caught(proc, sig)):
                        if ready_at is None:
                            ready_at = now + delay
                        if now >= ready_at:
                            try:
                                signal.pidfd_send_signal(pidfd, sig)
                            except ProcessLookupError:
                                pass
                            else:
                                delivered = True
                wake = min(deadline, now + 0.002)
                if ready_at is not None and ready_at > now:
                    wake = min(wake, ready_at)
                for key, _ in selector.select(max(0, wake - time.monotonic())):
                    block = os.read(key.fd, 8192)
                    if not block:
                        selector.unregister(key.fileobj)
                        eof = True
                        continue
                    output.extend(block)
                    require(len(output) <= MAX_OUTPUT, "mudo output exceeded capture limit")
                    lines = (pending + block).replace(b"\r", b"\n").split(b"\n")
                    pending = lines.pop()
                    for line in lines:
                        if proc is None and re.fullmatch(rb"signal-target:[1-9][0-9]*", line):
                            pid = int(line[len(NAME):])
                            proc = Path(f"/proc/{pid}")
                            try:
                                pidfd = os.pidfd_open(pid)
                            except ProcessLookupError:
                                pass
                        if line.startswith(target_lines):
                            current_target += 1
                        if line.startswith(pass_prefix) and (
                                not fixture.targets or current_target == target_number):
                            if later_inside:
                                pass_started = True
                            else:
                                active = True
        require(proc is not None, "sudo did not report the command pid")
        completed = True
        return Run(child.returncode, delivered, output.decode(errors="replace"))
    except (Failure, OSError) as error:
        tail = bytes(output[-1200:]).decode(errors="replace")
        raise Failure(f"{error}; output tail={tail!r}") from error
    finally:
        try:
            if not completed:
                if pidfd is not None and (confirmed or same_process(proc, binary_stat, root_stat)):
                    try:
                        signal.pidfd_send_signal(pidfd, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                try:
                    child.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=3)
        finally:
            child.stdout.close()
            if pidfd is not None:
                os.close(pidfd)


def remaining_objects(fixture, run):
    sentinel = fixture.root / "sentinel.bin"
    meta = sentinel.lstat()
    require(stat.S_ISREG(meta.st_mode) and meta.st_size == len(SENTINEL)
            and sentinel.read_bytes() == SENTINEL, "sentinel changed")
    kept = set()
    hidden = []
    for path in fixture.root.rglob("*"):
        if path in {sentinel, fixture.log}:
            continue
        meta = path.lstat()
        size = None if stat.S_ISDIR(meta.st_mode) else meta.st_size
        require(size is None or stat.S_ISREG(meta.st_mode), f"unexpected entry type: {path}")
        if path in fixture.objects:
            require(size == fixture.objects[path], f"wrong type or size: {path}")
            kept.add(path)
        else:
            hidden.append((path, size))
    for path, size in hidden:
        candidates = [
            original for original, expected in fixture.objects.items()
            if original not in kept and original.parent == path.parent and expected == size
        ]
        require(run.code == 4 and size is not None and len(candidates) == 1
                and re.fullmatch(r"\.[0-9a-f]{16}", path.name)
                and any(line.endswith(f"the entry is left as {path}")
                        for line in run.output.splitlines()),
                f"unaccounted entry: {path}")
        kept.add(candidates[0])
    return kept


def invalid_json_constant(value):
    raise Failure(f"invalid json constant: {value}")


def check_log(fixture, run, kept):
    if fixture.log is None:
        return False
    path = fixture.log
    if path.exists() or path.is_symlink():
        meta = path.lstat()
        require(stat.S_ISREG(meta.st_mode) and meta.st_size <= MAX_OUTPUT, "invalid log file")
        data = path.read_bytes()
    else:
        raise Failure("erase log is missing")
    require(not data or data.endswith(b"\n"), "incomplete json log line")
    seen = set()
    successes = set()
    errors = 0
    tree_untouched = False
    between_targets = any(
        line.startswith("interrupted: erased ") and line.endswith(" and the paths after it are untouched")
        for line in run.output.splitlines()
    )
    # an interrupt before anything in a path was changed ends with exit code 3 on the first path and
    # with `not erased` on a later one. its record, if any, names an entry that was left as it was.
    untouched_stop = run.code == 3 or between_targets
    records = [json.loads(line, parse_constant=invalid_json_constant) for line in data.splitlines()]
    require(all(isinstance(record, dict) and type(record.get("schema_version")) is int
                and record["schema_version"] == 2 for record in records),
            "invalid json log record")
    # schema 2: `start`, a `target` before the entries of each target, and `end` with the exit
    # code, since every run here ends by returning one.
    kinds = [record.get("type") for record in records]
    require(kinds[:1] == ["start"] and kinds[-1:] == ["end"]
            and kinds.count("start") == 1 and kinds.count("end") == 1
            and set(kinds) <= {"start", "target", "entry", "end"},
            "log records are not start, targets, entries and end")
    require(records[-1].get("exit_code") == run.code, "log end does not carry the exit code")
    target_paths = [record.get("path") for record in records if record.get("type") == "target"]
    require(target_paths == [str(target) for target in fixture.targets[:len(target_paths)]],
            "log target records do not follow the targets")
    for record in records:
        if record.get("type") != "entry":
            continue
        require(isinstance(record.get("path"), str)
                and (record.get("detail") is None or isinstance(record.get("detail"), str))
                and isinstance(record.get("time"), str)
                and re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z",
                                 record["time"]),
                "invalid json log entry")
        original = Path(record["path"])
        require(original in fixture.objects and original not in seen
                and record["path"] == str(original), f"unrelated or duplicate log entry: {original}")
        seen.add(original)
        size = fixture.objects[original]
        # an interrupt in the hard-link inventory, or at the top directory before the walk, is
        # logged on the target directory, leaves the whole tree untouched and aborts the run.
        if (original in fixture.targets and size is None and run.code == 3
                and record.get("kind") == "dir" and record.get("size") == 0
                and record.get("overwritten") is False and record.get("result") == "failed"
                and record.get("detail") == "interrupted"
                and kept == fixture.objects.keys()):
            require_unmodified_files(fixture)
            tree_untouched = True
            errors += 1
            continue
        require(record.get("kind") == ("dir" if size is None else "file")
                and type(record.get("size")) is int and record["size"] == (size or 0),
                f"log metadata mismatch: {original}")
        # a written file is `erased` and overwritten, a directory `removed` without an overwrite.
        if record.get("result") == ("removed" if size is None else "erased"):
            require(record.get("overwritten") is (size is not None),
                    f"log overwrite mismatch: {original}")
            require(original not in kept, f"log reports removing a retained entry: {original}")
            successes.add(original)
        else:
            # the file an interrupt stopped may be partly written, so its overwrite is unknown.
            require(run.code in {3, 4} and record.get("result") == "failed"
                    and record.get("detail") == "interrupted" and original in kept
                    and record.get("overwritten") is (False if size is None else None),
                    f"unexpected log outcome: {original}")
            if untouched_stop and size is not None:
                require_unmodified_file(original)
            errors += 1
    require(errors == int(run.code == 4 and not between_targets)
            or (untouched_stop and errors == 1),
            "log interruption record does not match the reported stage")
    require(successes == fixture.objects.keys() - kept, "removed entries missing from log")
    return tree_untouched


def require_unmodified_files(fixture):
    for path, size in fixture.objects.items():
        if size is not None:
            require_unmodified_file(path)


def require_unmodified_file(path):
    with path.open("rb") as source:
        while block := source.read(MIB):
            require(block == PAYLOAD[:len(block)], f"aborted erase changed {path}")


def validate(fixture, run, sig, scenario):
    kept = remaining_objects(fixture, run)
    lines = run.output.splitlines()
    if run.code == 0:
        require(not kept, "success left erase targets behind")
        if scenario == "wipe":
            total = re.search(
                rf"^erased the free space of {re.escape(str(fixture.root))}: ([0-9]+(?:\.[0-9]+)?) "
                r"(bytes?|kib|mib|gib) written(?: in [0-9a-z ]+)?; temporary files removed$",
                run.output, re.MULTILINE,
            )
            require(total is not None, "wipe success diagnostic missing")
            unit = {"byte": 1, "bytes": 1, "kib": 1024, "mib": MIB, "gib": 1024 * MIB}[total[2]]
            written = float(total[1]) * unit
            require(written > 0 and written >= fixture.free_bytes - 2 * MIB,
                    "wipe success did not account for the fixture's free space")
        else:
            # the result counts what the question named: `erased 4 files (...)`, `erased 1 directory (...)`.
            result = re.compile(r"^erased [0-9,]+ (file|files|directory|directories) \(")
            require(any(result.match(line) for line in lines), "erase success diagnostic missing")
    elif run.code == 3:
        require(sig is not None and run.delivered and "nothing was erased" in lines,
                "exit 3 without a delivered signal and abort diagnostic")
        require(kept == fixture.objects.keys(), "aborted erase removed an entry")
        require_unmodified_files(fixture)
    elif run.code == 4:
        if scenario == "wipe":
            diagnostic = (f"interrupted: {fixture.root}: free space was partly wiped, "
                          "the temporary files are removed")
            reported = diagnostic in lines
        else:
            reported = any(line.startswith("interrupted: erased ") for line in lines)
        require(sig is not None and run.delivered and reported,
                "exit 4 without a delivered signal and matching interrupt diagnostic")
        require(scenario == "wipe" or kept, "interrupt left no erase targets")
    else:
        raise Failure(f"unexpected exit {run.code}")
    return check_log(fixture, run, kept)


def campaign(binary, scratch, filesystem, iterations, seed):
    rng = random.Random(seed)
    stats = {}
    interrupted = set()
    required = set()
    failures = 0
    case_number = 0
    print(f"filesystem={filesystem} seed={seed} iterations={iterations}", flush=True)

    def run_case(scenario, sig, profile, delay=0):
        nonlocal case_number, failures
        case_number += 1
        name = sig.name.lower() if sig else "control"
        counts = stats.setdefault((scenario, name), Counter())
        counts["cases"] += 1
        run = None
        try:
            with tempfile.TemporaryDirectory(prefix=f"case-{case_number}-", dir=scratch) as case:
                fixture = make_fixture(Path(case), scenario, profile)
                run = invoke(binary, fixture, sig, profile, delay)
                counts["delivered"] += run.delivered
                counts[f"exit-{run.code}"] += 1
                if validate(fixture, run, sig, scenario):
                    counts["tree-untouched"] += 1
                if run.code in {3, 4}:
                    interrupted.add((scenario, sig))
        except (Failure, OSError, ValueError, subprocess.SubprocessError) as error:
            failures += 1
            counts["failed"] += 1
            print(f"case={case_number} seed={seed} scenario={scenario} signal={name} "
                  f"profile={profile} delay={delay:.6f}: {error}", file=sys.stderr)
            if run:
                print(f"exit={run.code} delivered={run.delivered} output={run.output[-1200:]!r}",
                      file=sys.stderr)

    for scenario in SCENARIOS:
        run_case(scenario, None, "control")
    pairs = [(scenario, sig) for scenario in SCENARIOS for sig in SIGNALS]
    schedule = []
    for _ in range(iterations):
        if failures >= MAX_FAILURES:
            break
        if not schedule:
            schedule = rng.sample(pairs, len(pairs))
        scenario, sig = schedule.pop()
        required.add((scenario, sig))
        profile = rng.choice(("ready", "active", "later"))
        run_case(scenario, sig, profile, rng.uniform(0, 0.004))

    for scenario, sig in sorted(required):
        if failures >= MAX_FAILURES:
            break
        for profile in ("retry", "later"):
            if (scenario, sig) in interrupted or failures >= MAX_FAILURES:
                break
            run_case(scenario, sig, profile)

    for (scenario, name), counts in sorted(stats.items()):
        summary = " ".join(f"{key}={value}" for key, value in sorted(counts.items()))
        print(f"{scenario} {name}: {summary}")
    missing = sorted(required - interrupted)
    if missing:
        pairs = ", ".join(f"{scenario}/{sig.name.lower()}" for scenario, sig in missing)
        print(f"no validated interruption: {pairs}", file=sys.stderr)
    print(f"cases={case_number} failures={failures} uncovered={len(missing)}")
    return int(bool(failures or missing))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mudo", type=Path)
    parser.add_argument("mountpoint", type=Path)
    parser.add_argument("filesystem", choices=("ext4", "vfat"))
    parser.add_argument("iterations", type=int)
    parser.add_argument("seed", type=int)
    args = parser.parse_args()
    require(args.iterations > 0, "iteration count must be positive")
    mount = args.mountpoint.resolve(strict=True)
    check_environment(args.mudo, mount, args.filesystem)
    with tempfile.TemporaryDirectory(prefix="mudo-interrupt-", dir=mount) as scratch:
        return campaign(args.mudo, Path(scratch), args.filesystem, args.iterations, args.seed)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (Failure, OSError, ValueError, subprocess.SubprocessError) as error:
        sys.exit(f"interrupt campaign: {error}")
