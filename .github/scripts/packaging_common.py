"""read release metadata and render offline package files."""

import argparse
from dataclasses import dataclass
from pathlib import Path
import re
import tempfile
import tomllib
from urllib.parse import urlsplit


ROOT = Path(__file__).resolve().parents[2]
TAG = re.compile(
    r"v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)
DIGEST = re.compile(r"[0-9a-fA-F]{64}")


@dataclass(frozen=True)
class Asset:
    stem: str
    archive: str
    url: str
    sha256: str


@dataclass(frozen=True)
class Release:
    tag: str
    version: str
    name: str
    repository: str
    publisher: str
    description: str
    license: str
    assets: Path

    @classmethod
    def load(cls, tag, assets):
        if TAG.fullmatch(tag) is None:
            raise ValueError(f"invalid release tag: {tag}")
        with (ROOT / "Cargo.toml").open("rb") as cargo:
            package = tomllib.load(cargo)["package"]
        repository = package["repository"].rstrip("/")
        publisher = urlsplit(repository).path.split("/")[1]
        return cls(
            tag=tag,
            version=tag[1:],
            name=package["name"],
            repository=repository,
            publisher=publisher,
            description=package["description"],
            license=package["license"],
            assets=assets,
        )

    def asset(self, target, extension):
        stem = f"{self.name}-{self.tag}-{target}"
        archive = f"{stem}.{extension}"
        sidecar = self.assets / f"{archive}.sha256"
        fields = sidecar.read_text(encoding="utf-8-sig").split()
        if (
            not fields
            or DIGEST.fullmatch(fields[0]) is None
            or len(fields) > 2
            or (len(fields) == 2 and fields[1].removeprefix("*") != archive)
        ):
            raise ValueError(f"invalid checksum for {archive}: {sidecar}")
        return Asset(
            stem=stem,
            archive=archive,
            url=f"{self.repository}/releases/download/{self.tag}/{archive}",
            sha256=fields[0].lower(),
        )


def render_main(renderer):
    parser = argparse.ArgumentParser(description="render package files from local release checksums")
    parser.add_argument("tag")
    parser.add_argument("asset_dir", type=Path)
    parser.add_argument("out_dir", type=Path, help="new or empty output directory")
    args = parser.parse_args()
    try:
        files = renderer(Release.load(args.tag, args.asset_dir))
        args.out_dir.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=args.out_dir.parent) as temporary:
            staging = Path(temporary) / "files"
            staging.mkdir()
            for name, contents in files.items():
                (staging / name).write_text(contents, encoding="utf-8", newline="\n")
            if args.out_dir.exists():
                args.out_dir.rmdir()
            staging.rename(args.out_dir)
    except (OSError, ValueError) as error:
        parser.exit(1, f"error: {error}\n")
