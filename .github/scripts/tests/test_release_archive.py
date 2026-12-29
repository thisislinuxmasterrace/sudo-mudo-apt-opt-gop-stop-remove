import hashlib
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
import zipfile


SCRIPT = Path(__file__).resolve().parents[1] / "release-archive.py"
ROOT = SCRIPT.parents[2]
NAME = "sudo-mudo-apt-opt-gop-stop-remove"
EPOCH = 1700000001
DOCS = (
    "man/man1/mudo.1",
    "completions/mudo.bash",
    "completions/_mudo",
    "completions/mudo.fish",
    "completions/_mudo.ps1",
)


def linked_files():
    """follow local markdown links and image sources, including links out of docs/."""
    files = {}
    pending = [ROOT / "README.md"]
    while pending:
        path = pending.pop()
        name = path.relative_to(ROOT).as_posix()
        if name in files:
            continue
        files[name] = path.read_bytes()
        if path.suffix == ".md":
            for link in re.findall(r'(?:\]\(|<img\s+src=")([^")]+)', files[name].decode()):
                target = link.split("#", 1)[0]
                if target and ":" not in target:
                    pending.append((path.parent / target).resolve())
    return files


class ReleaseArchive(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.linked = linked_files()

    def build(self, target, ref, binary, second=False, missing=None):
        root = self.root / ("second" if second else "first")
        files = {
            f"target/{target}/release/{binary}": b"\x00\xffexecutable",
            **self.linked,
            **{f"generated/{path}": path.encode() for path in DOCS},
        }
        for name in sorted(files, reverse=second):
            if name == missing:
                continue
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(files[name])
            path.chmod(0o600 if second else 0o755)
            stamp = EPOCH + (600 if second else -600)
            os.utime(path, (stamp, stamp))
        return subprocess.run(
            (sys.executable, "-B", SCRIPT, target, ref, str(EPOCH), "dist"),
            cwd=root,
            env={**os.environ, "TZ": "UTC+9" if second else "UTC-6"},
            capture_output=True,
            text=True,
            timeout=15,
        )

    def compare(self, target, ref, binary, extension):
        prefix = f"{NAME}-{ref.replace('/', '-')}-{target}"
        archive = f"{prefix}.{extension}"
        for second in (False, True):
            result = self.build(target, ref, binary, second)
            self.assertEqual(result.returncode, 0, result.stderr)
        first = self.root / "first" / "dist" / archive
        other = self.root / "second" / "dist" / archive
        self.assertEqual(first.read_bytes(), other.read_bytes())
        digest = hashlib.sha256(first.read_bytes()).hexdigest()
        for path in (first, other):
            checksum = path.with_name(archive + ".sha256")
            self.assertEqual(checksum.read_bytes(), f"{digest}  {archive}\n".encode())
        expected = {
            binary: (0o755, b"\x00\xffexecutable"),
            **{name: (0o644, data) for name, data in self.linked.items()},
            **{path: (0o644, path.encode()) for path in DOCS},
            **{path: (0o755, b"") for path in ("", "docs/", "docs/demo/", "man/", "man/man1/", "completions/")},
        }
        return first, {f"{prefix}/{name}": expected[name] for name in sorted(expected)}

    def check_tar(self, target, ref):
        path, expected = self.compare(target, ref, "mudo", "tar.gz")
        # no original filename, timestamp or optional fields in the gzip header.
        self.assertEqual(path.read_bytes()[3:8], bytes(5))
        with tarfile.open(path) as archive:
            actual = []
            for info in archive:
                self.assertEqual(info.mtime, EPOCH)
                self.assertEqual((info.uid, info.gid, info.uname, info.gname), (0, 0, "", ""))
                name = info.name + ("/" if info.isdir() else "")
                data = b"" if info.isdir() else archive.extractfile(info).read()
                actual.append((name, (info.mode, data)))
            self.assertEqual(actual, list(expected.items()))

    def test_linux_archive_with_build_metadata(self):
        self.check_tar("x86_64-unknown-linux-musl", "v1.2.3-rc.4+build.5")

    def test_macos_archive_with_a_long_branch_name(self):
        self.check_tar("aarch64-apple-darwin", "validation/" + "a" * 60)

    def test_windows_archive(self):
        path, expected = self.compare("x86_64-pc-windows-msvc", "v1.2.3", "mudo.exe", "zip")
        with zipfile.ZipFile(path) as archive:
            self.assertEqual(archive.namelist(), list(expected))
            for info in archive.infolist():
                self.assertEqual(info.date_time, time.gmtime(EPOCH - 1)[:6])
                self.assertEqual(info.create_system, 3)
                mode = info.external_attr >> 16
                self.assertEqual(stat.S_ISDIR(mode), info.is_dir())
                self.assertEqual((stat.S_IMODE(mode), archive.read(info)), expected[info.filename])

    def test_missing_completion_leaves_no_archive(self):
        missing = "generated/completions/mudo.fish"
        result = self.build("x86_64-unknown-linux-gnu", "v1.2.3", "mudo", missing=missing)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("mudo.fish", result.stderr)
        self.assertFalse((self.root / "first" / "dist").exists())

    def test_missing_guide_leaves_no_archive(self):
        missing = "docs/guarantees-and-limits.md"
        result = self.build("x86_64-unknown-linux-gnu", "v1.2.3", "mudo", missing=missing)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(Path(missing).name, result.stderr)
        self.assertFalse((self.root / "first" / "dist").exists())


if __name__ == "__main__":
    unittest.main()
