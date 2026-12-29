#!/usr/bin/env python3

from shlex import quote

from packaging_common import Release, render_main


def renderer(release: Release) -> dict[str, str]:
    # package identifiers keep the hyphenated project name, as on crates.io, npm, homebrew and scoop.
    name = f"{release.name}-bin"
    arches = ("x86_64", "aarch64")
    if any(char in release.description for char in "\r\n"):
        raise ValueError("the package description must fit on one line")
    assets = {
        arch: release.asset(f"{arch}-unknown-linux-musl", "tar.gz")
        for arch in arches
    }
    version, _, _ = release.version.partition("+")
    base, separator, prerelease = version.partition("-")
    # arch compares a letter directly after the last number below the final release.
    pkgver = f"{base}pre.{prerelease.replace('-', '_')}" if separator else base
    scalars = {
        "pkgdesc": release.description,
        "pkgver": pkgver,
        "pkgrel": "1",
        "url": release.repository,
    }
    arrays = {
        "arch": arches,
        "license": (release.license,),
        "depends": ("sudo",),
        "provides": (release.name,),
        "conflicts": (release.name,),
    }
    for arch, asset in assets.items():
        arrays[f"source_{arch}"] = (asset.url,)
        arrays[f"sha256sums_{arch}"] = (asset.sha256,)

    pkgbuild = [f"pkgname={quote(name)}"]
    pkgbuild.extend(f"{key}={quote(value)}" for key, value in scalars.items())
    for key, values in arrays.items():
        pkgbuild.append(f"{key}=({' '.join(quote(value) for value in values)})")
    pkgbuild.extend(["", "package() {", "  local archive_root", '  case "$CARCH" in'])
    for arch, asset in assets.items():
        pkgbuild.append(f"    {arch}) archive_root={quote(asset.stem)} ;;")
    pkgbuild.extend([
        '    *) printf \'unsupported architecture: %s\\n\' "$CARCH" >&2; return 1 ;;',
        "  esac",
        '  cd "$srcdir/$archive_root" || return 1',
    ])
    install_files = (
        ("755", "mudo", "usr/bin/mudo"),
        ("644", "LICENSE", f"usr/share/licenses/{name}/LICENSE"),
        ("644", "man/man1/mudo.1", "usr/share/man/man1/mudo.1"),
        ("644", "completions/mudo.bash", "usr/share/bash-completion/completions/mudo"),
        ("644", "completions/_mudo", "usr/share/zsh/site-functions/_mudo"),
        ("644", "completions/mudo.fish", "usr/share/fish/vendor_completions.d/mudo.fish"),
    )
    for mode, source, destination in install_files:
        pkgbuild.append(f'  install -Dm{mode} {source} "$pkgdir/{destination}" || return 1')
    pkgbuild.append("}")

    srcinfo = [f"pkgbase = {name}"]
    for key, value in scalars.items():
        srcinfo.append(f"\t{key} = {value}")
    for key, values in arrays.items():
        srcinfo.extend(f"\t{key} = {value}" for value in values)
    srcinfo.extend(["", f"pkgname = {name}"])

    return {"PKGBUILD": "\n".join(pkgbuild) + "\n", ".SRCINFO": "\n".join(srcinfo) + "\n"}


if __name__ == "__main__":
    render_main(renderer)
