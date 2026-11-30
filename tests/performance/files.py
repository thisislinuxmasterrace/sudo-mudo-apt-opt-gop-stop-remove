"""measure overwrite and dry-run traversal on disposable ext4 paths."""

import argparse
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


KIB = 1024
MIB = 1024 * KIB
SIZES = (4 * KIB, MIB, 64 * MIB, 1024 * MIB)
SAMPLES = 5
ROOT = Path("/var/tmp")
BLOCK = bytes(MIB)


def materialize(path, size, sparse):
    with path.open("xb") as file:
        if sparse:
            file.truncate(size)
            if size > 4 * KIB:
                file.write(BLOCK[: 4 * KIB])
                file.seek(size - 4 * KIB)
                file.write(BLOCK[: 4 * KIB])
        else:
            remaining = size
            while remaining:
                written = file.write(BLOCK[:remaining])
                remaining -= written
        file.flush()
        os.fsync(file.fileno())

    allocated = path.stat().st_blocks * 512
    if (sparse and allocated >= size) or (not sparse and allocated < size):
        raise RuntimeError(f"unexpected allocation for {path}: {allocated} bytes")
    return allocated


def invoke(binary, args, trace=()):
    deadline = 120
    if trace:
        deadline = 435
        trace = ("timeout", "--kill-after=10s", "420s", *trace)
    process = subprocess.run(
        ("sudo", "-n", "--", *trace, binary, "apt", "opt", "gop", "stop", "remove", *args),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
        timeout=deadline,
    )
    if process.returncode:
        raise RuntimeError(f"mudo exited {process.returncode}: {process.stderr}")
    return process.stderr


def elapsed(binary, args):
    start = time.perf_counter()
    invoke(binary, args)
    return time.perf_counter() - start


def report(label, samples):
    raw = " ".join(f"{sample:.6f}" for sample in samples)
    print(f"{label}: {raw} s (median {statistics.median(samples):.6f} s)", flush=True)


def require_gone(path):
    if path.exists() or path.is_symlink():
        raise RuntimeError(f"target still exists: {path}")


def bench_overwrite(binary, root):
    path = root / "file"
    for sparse in (False, True):
        layout = "sparse" if sparse else "dense"
        for size in SIZES:
            samples = []
            for _ in range(SAMPLES):
                allocated = materialize(path, size, sparse)
                samples.append(elapsed(binary, ("-fq", "-n", "1", path)))
                require_gone(path)
            report(f"overwrite {layout} {size} bytes ({allocated} allocated)", samples)

    materialize(path, 64 * MIB, False)
    print("overwrite syscall counts (dense 64 mib)")
    print(invoke(binary, ("-fq", "-n", "1", path), ("strace", "-f", "-c")), end="")
    require_gone(path)

    materialize(path, 64 * MIB, False)
    print("overwrite and verify sync placement (dense 64 mib)")
    trace = invoke(
        binary,
        ("-fq", "-n", "1", "--verify", "--zero", path),
        ("strace", "-f", "-qq", "-s", "0", "-e", "trace=write,read,pread64,fsync,fdatasync"),
    )
    lines = trace.splitlines()
    for index, line in enumerate(lines):
        if "fsync(" in line or "fdatasync(" in line:
            print("\n".join(lines[max(0, index - 1) : index + 2]))
    require_gone(path)


def make_tree(root):
    tree = root / "tree"
    tree.mkdir()
    for branch in range(100):
        directory = tree / f"branch-{branch:03}"
        directory.mkdir()
        for leaf in range(1000):
            (directory / f"file-{leaf:03}").touch()
    return tree


def bench_walk(binary, root):
    tree = make_tree(root)
    args = ("-fqr", "--dry-run", tree)
    invoke(binary, args)
    report("dry-run walk 100000 files", [elapsed(binary, args) for _ in range(SAMPLES)])
    print("selected walk syscall counts")
    trace = (
        "strace", "-f", "-c", "--seccomp-bpf", "-e",
        "trace=getdents64,openat2,statx,renameat2,unlinkat",
    )
    print(invoke(binary, args, trace), end="")
    if sum(1 for path in tree.rglob("*") if path.is_file()) != 100_000:
        raise RuntimeError("dry run changed the fixture")


def compare_verify(baseline, candidate, root):
    path = root / "file"
    args = ("-fq", "-n", "1", "--verify", path)
    binaries = (baseline, candidate)
    for size in (64 * MIB, 256 * MIB):
        samples = ([], [])
        for repeat in range(SAMPLES + 1):
            order = (0, 1) if repeat % 2 == 0 else (1, 0)
            for index in order:
                materialize(path, size, False)
                duration = elapsed(binaries[index], args)
                require_gone(path)
                if repeat:
                    samples[index].append(duration)
        report(f"verify baseline {size} bytes", samples[0])
        report(f"verify candidate {size} bytes", samples[1])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--compare-verify", type=Path, metavar="candidate")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    filesystem = subprocess.check_output(
        ("findmnt", "-n", "-o", "FSTYPE", "--target", ROOT), text=True
    ).strip()
    if filesystem != "ext4":
        raise RuntimeError(f"expected ext4 for {ROOT}, got {filesystem}")
    with tempfile.TemporaryDirectory(prefix="mudo-file-perf.", dir=ROOT) as root:
        if args.compare_verify is None:
            bench_overwrite(binary, Path(root))
            bench_walk(binary, Path(root))
        else:
            compare_verify(binary, args.compare_verify.resolve(strict=True), Path(root))


if __name__ == "__main__":
    main()
