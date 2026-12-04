import json
import re

from packaging_common import Release, render_main

# the PackageIdentifier rule of the winget manifest schema: two to eight parts of 1 to 32
# characters, joined by dots. the full program name in kebab case is one character too long.
PACKAGE_NAME = "SudoMudoAptOptGopStopRemove"
IDENTIFIER = re.compile(r'[^.\s\\/:*?"<>|\x01-\x1f]{1,32}(\.[^.\s\\/:*?"<>|\x01-\x1f]{1,32}){1,7}')


def renderer(release: Release) -> dict[str, str]:
    asset = release.asset("x86_64-pc-windows-msvc", "zip")
    identifier = f"{release.publisher}.{PACKAGE_NAME}"
    if len(identifier) > 128 or not IDENTIFIER.fullmatch(identifier):
        raise ValueError(f"invalid winget package identifier: {identifier}")
    license_url = f"{release.repository}/blob/{release.tag}/LICENSE"
    package = f"""PackageIdentifier: {json.dumps(identifier)}
PackageVersion: {json.dumps(release.version)}
"""

    return {
        f"{identifier}.yaml": f"""# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.1.6.0.schema.json
{package}DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.6.0
""",
        f"{identifier}.installer.yaml": f"""# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.1.6.0.schema.json
{package}MinimumOSVersion: 10.0.26100.0
InstallerType: zip
NestedInstallerType: portable
NestedInstallerFiles:
- RelativeFilePath: {json.dumps(f"{asset.stem}/mudo.exe")}
  PortableCommandAlias: mudo
Installers:
- Architecture: x64
  InstallerUrl: {json.dumps(asset.url)}
  InstallerSha256: {json.dumps(asset.sha256)}
ManifestType: installer
ManifestVersion: 1.6.0
""",
        f"{identifier}.locale.en-US.yaml": f"""# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultlocale.1.6.0.schema.json
{package}PackageLocale: en-US
Publisher: {json.dumps(release.publisher)}
PackageName: {json.dumps("sudo mudo apt opt gop stop remove")}
PackageUrl: {json.dumps(release.repository)}
License: {json.dumps(release.license)}
LicenseUrl: {json.dumps(license_url)}
ShortDescription: {json.dumps(release.description, ensure_ascii=False)}
ManifestType: defaultLocale
ManifestVersion: 1.6.0
""",
    }


if __name__ == "__main__":
    render_main(renderer)
