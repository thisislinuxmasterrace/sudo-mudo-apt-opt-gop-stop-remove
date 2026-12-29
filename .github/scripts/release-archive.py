"""package a release binary and generated docs with the commit timestamp."""

import argparse
import gzip
import hashlib
import io
from pathlib import Path
import stat
import tarfile
import tempfile
import time
import zipfile


def entries(target, prefix, binary):
    files = {
        binary: Path("target") / target / "release" / binary,
        "LICENSE": Path("LICENSE"),
        "README.md": Path("README.md"),
    }
    for path in (
        "man/man1/mudo.1",
        "completions/mudo.bash",
        "completions/_mudo",
        "completions/mudo.fish",
        "completions/_mudo.ps1",
    ):
        files[path] = Path("generated") / path
    directories = {"", "completions/", "man/", "man/man1/"}
    for path in sorted(files.keys() | directories):
        data = b"" if path in directories else files[path].read_bytes()
        mode = 0o755 if path in directories or path == binary else 0o644
        yield f"{prefix}/{path}", mode, data


def write_tar(path, members, epoch):
    # keep both the output name and the wall clock out of the gzip header.
    with path.open("wb") as raw, gzip.GzipFile(
        filename="", mode="wb", fileobj=raw, mtime=0, compresslevel=9
    ) as compressed:
        with tarfile.open(fileobj=compressed, mode="w", format=tarfile.PAX_FORMAT) as archive:
            for name, mode, data in members:
                info = tarfile.TarInfo(name)
                info.mtime = epoch
                info.mode = mode
                info.size = len(data)
                if name.endswith("/"):
                    info.type = tarfile.DIRTYPE
                archive.addfile(info, io.BytesIO(data))


def write_zip(path, members, epoch):
    # zip timestamps start in 1980 and have two-second resolution.
    timestamp = time.gmtime(max(epoch, 315532800))[:6]
    with zipfile.ZipFile(path, "w") as archive:
        for name, mode, data in members:
            info = zipfile.ZipInfo(name, timestamp)
            info.create_system = 3  # unix permissions, even on a windows runner
            if name.endswith("/"):
                info.external_attr = ((stat.S_IFDIR | mode) << 16) | 0x10
                archive.writestr(info, data)
            else:
                info.external_attr = (stat.S_IFREG | mode) << 16
                archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target")
    parser.add_argument("ref")
    parser.add_argument("epoch", type=int)
    parser.add_argument("out_dir", type=Path, help="new output directory")
    args = parser.parse_args()
    # branch names of manual runs can contain slashes.
    ref = args.ref.replace("/", "-")
    prefix = f"sudo-mudo-apt-opt-gop-stop-remove-{ref}-{args.target}"
    if Path(prefix).name != prefix or "\\" in prefix:
        parser.error("invalid archive name")
    windows = "-windows-" in args.target
    binary = "mudo.exe" if windows else "mudo"
    extension = "zip" if windows else "tar.gz"
    write = write_zip if windows else write_tar
    try:
        with tempfile.TemporaryDirectory(dir=args.out_dir.parent) as temp:
            staging = Path(temp) / "dist"
            staging.mkdir()
            archive = staging / f"{prefix}.{extension}"
            write(archive, entries(args.target, prefix, binary), args.epoch)
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            checksum = staging / f"{archive.name}.sha256"
            checksum.write_bytes(f"{digest}  {archive.name}\n".encode())
            staging.rename(args.out_dir)
    except (OSError, ValueError, OverflowError) as error:
        parser.exit(1, f"error: {error}\n")


if __name__ == "__main__":
    main()
