"""repeat one parser property with fresh inputs for a measured interval."""

import argparse
import os
import re
import secrets
import subprocess
import sys
import time


def run(binary, *args, env=None):
    try:
        result = subprocess.run(
            [binary, *args], capture_output=True, text=True,
            encoding="utf-8", errors="replace", timeout=30, check=False, env=env,
        )
    except subprocess.TimeoutExpired as error:
        seed = f" (proptest seed: {env['PROPTEST_RNG_SEED']})" if env is not None else ""
        raise SystemExit(f"a parser test batch exceeded 30 seconds{seed}") from error
    if result.returncode:
        if env is not None:
            sys.stderr.write(f"proptest seed: {env['PROPTEST_RNG_SEED']}\n")
        sys.stderr.write(result.stdout + result.stderr)
        raise SystemExit(result.returncode)
    return result.stdout


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("property")
    parser.add_argument("duration", type=int, nargs="?", default=600)
    args = parser.parse_args()
    try:
        cases = int(os.environ.get("PROPTEST_CASES", "4096"))
    except ValueError:
        parser.error("case count must fit in a positive u32")
    if not 0 < cases < 2 ** 32:
        parser.error("case count must fit in a positive u32")
    if args.duration <= 0:
        parser.error("duration must be positive")
    listed = run(args.binary, "--list", "--exact", args.property)
    if f"{args.property}: test" not in listed.splitlines():
        parser.error("the requested test does not exist")

    start = time.monotonic()
    batches = 0
    environment = {**os.environ, "PROPTEST_CASES": str(cases)}
    while time.monotonic() - start < args.duration:
        environment["PROPTEST_RNG_SEED"] = str(secrets.randbits(64))
        output = run(args.binary, "--exact", args.property, "--quiet", env=environment)
        if not re.search(r"^test result: ok\. 1 passed; 0 failed; 0 ignored;", output, re.M):
            sys.stderr.write(output)
            raise SystemExit("the requested test did not run exactly once")
        batches += 1
    elapsed = int(time.monotonic() - start)
    print(f"{args.property}: {elapsed} seconds, {batches} batches of {cases} cases")


if __name__ == "__main__":
    main()
