import json
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]
with (SCRIPTS.parents[1] / "Cargo.toml").open("rb") as manifest:
    PACKAGE = tomllib.load(manifest)["package"]


class OfflinePackaging(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.assets = self.root / "assets"
        self.assets.mkdir()

    def sidecar(self, tag, target, extension, checked_name=None, digest="A" * 64):
        archive = f"{PACKAGE['name']}-{tag}-{target}.{extension}"
        path = self.assets / f"{archive}.sha256"
        path.write_bytes(f"{digest}  {checked_name or archive}\r\n".encode())
        return archive

    def render(self, channel, tag, output):
        return subprocess.run(
            (sys.executable, "-B", SCRIPTS / f"render-{channel}.py", tag, self.assets, output),
            capture_output=True,
            text=True,
            timeout=15,
        )

    def test_invalid_checksum_leaves_no_output(self):
        tag = "v9.8.7"
        self.sidecar(tag, "x86_64-pc-windows-msvc", "zip", "other.zip")
        output = self.root / "winget"
        result = self.render("winget", tag, output)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("invalid checksum", result.stderr)
        self.assertFalse(output.exists())

    def test_winget_does_not_replace_part_of_a_manifest_set(self):
        tag = "v9.8.7"
        self.sidecar(tag, "x86_64-pc-windows-msvc", "zip")
        output = self.root / "winget"
        output.mkdir()
        package_id = PACKAGE["repository"].split("/")[-2] + ".mudo"
        existing = output / f"{package_id}.yaml"
        existing.write_text("keep the existing version\n", encoding="utf-8")
        (output / f"{package_id}.installer.yaml").mkdir()
        result = self.render("winget", tag, output)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(existing.read_text(encoding="utf-8"), "keep the existing version\n")

        fresh = self.root / "new-winget"
        fresh.mkdir()
        result = self.render("winget", tag, fresh)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            {path.name for path in fresh.iterdir()},
            {f"{package_id}{suffix}.yaml" for suffix in ("", ".installer", ".locale.en-US")},
        )
        locale = (fresh / f"{package_id}.locale.en-US.yaml").read_text(encoding="utf-8")
        description = json.dumps(PACKAGE["description"], ensure_ascii=False)
        self.assertIn(f"ShortDescription: {description}\n", locale)
        self.assertIn('PackageName: "sudo mudo apt opt gop stop remove"\n', locale)

    def test_aur_prerelease_keeps_archive_tag_and_description(self):
        tag = "v9.8.7-rc-1"
        assets = {}
        for arch, digest in (("x86_64", "A" * 64), ("aarch64", "B" * 64)):
            archive = self.sidecar(tag, f"{arch}-unknown-linux-musl", "tar.gz", digest=digest)
            assets[arch] = (archive, digest.lower())
        output = self.root / "aur"
        result = self.render("aur", tag, output)
        self.assertEqual(result.returncode, 0, result.stderr)
        srcinfo = (output / ".SRCINFO").read_text(encoding="utf-8")
        self.assertIn("\tpkgver = 9.8.7pre.rc_1\n", srcinfo)
        self.assertIn(f"\tpkgdesc = {PACKAGE['description']}\n", srcinfo)
        pkgbuild = (output / "PKGBUILD").read_text(encoding="utf-8")
        for arch, (archive, digest) in assets.items():
            url = f"{PACKAGE['repository']}/releases/download/{tag}/{archive}"
            for key, value in ((f"source_{arch}", url), (f"sha256sums_{arch}", digest)):
                self.assertIn(f"\t{key} = {value}\n", srcinfo)
                self.assertIn(f"{key}=({value})\n", pkgbuild)


if __name__ == "__main__":
    unittest.main()
