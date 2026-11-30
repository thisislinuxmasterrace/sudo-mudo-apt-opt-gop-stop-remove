"""repeat one parser property with fresh inputs for a measured interval."""

import argparse
import os
import re
import subprocess
import sys
import time


def run(binary, *args):
    try:
        result = subprocess.run(
            [binary, *args], capture_output=True, text=True,
            encoding="utf-8", errors="replace", timeout=30, check=False,
        )
    except subprocess.TimeoutExpired as error:
        raise SystemExit("a parser test batch exceeded 30 seconds") from error
    if result.returncode:
        sys.stderr.write(result.stdout + result.stderr)
        raise SystemExit(result.returncode)
    return result.stdout


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("property")
    parser.add_argument("duration", type=int, nargs="?", default=600)
    args = parser.parse_args()
    cases = int(os.environ.setdefault("PROPTEST_CASES", "4096"))
    if args.duration <= 0 or cases <= 0:
        parser.error("duration and case count must be positive")
    listed = run(args.binary, "--list", "--exact", args.property)
    if f"{args.property}: test" not in listed.splitlines():
        parser.error("the requested test does not exist")

    start = time.monotonic()
    batches = 0
    while time.monotonic() - start < args.duration:
        output = run(args.binary, "--exact", args.property, "--quiet")
        if not re.search(r"^test result: ok\. 1 passed; 0 failed; 0 ignored;", output, re.M):
            sys.stderr.write(output)
            raise SystemExit("the requested test did not run exactly once")
        batches += 1
    elapsed = int(time.monotonic() - start)
    print(f"{args.property}: {elapsed} seconds, {batches} batches of {cases} cases")


if __name__ == "__main__":
    main()
