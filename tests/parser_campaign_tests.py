import contextlib
import io
import os
from pathlib import Path
import runpy
import subprocess
import sys
import unittest
from unittest.mock import patch


class ParserCampaign(unittest.TestCase):
    def test_invalid_case_counts_are_rejected_before_running_libtest(self):
        script = Path(__file__).with_name("parser-campaign.py")
        for cases in ("4294967296", "0", "invalid"):
            with self.subTest(cases=cases):
                result = subprocess.run(
                    (sys.executable, script, "unused-test-binary", "test", "1"),
                    env={**os.environ, "PROPTEST_CASES": cases},
                    capture_output=True,
                    text=True,
                    timeout=5,
                )
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("case count must fit in a positive u32", result.stderr)

    def test_batches_use_fresh_seeds_and_canonical_case_counts(self):
        script = Path(__file__).with_name("parser-campaign.py")
        main = runpy.run_path(str(script))["main"]
        observed = []

        def fake_libtest(_binary, *args, env=None):
            if "--list" in args:
                return "parser_property: test\n"
            observed.append((env["PROPTEST_CASES"], env["PROPTEST_RNG_SEED"]))
            return "test result: ok. 1 passed; 0 failed; 0 ignored;\n"

        with (
            patch.object(sys, "argv", [str(script), "libtest", "parser_property", "1"]),
            patch.dict(os.environ, {"PROPTEST_CASES": "1_000", "PROPTEST_RNG_SEED": "0"}),
            patch.dict(main.__globals__, {"run": fake_libtest}),
            patch("time.monotonic", side_effect=[0, 0.1, 0.2, 1, 1]),
            patch("secrets.randbits", side_effect=[11, 12]),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            main()
        self.assertEqual(observed, [("1000", "11"), ("1000", "12")])


if __name__ == "__main__":
    unittest.main()
