# only in the isolated windows vm. the first use of efs can create a certificate for the vm user.
param(
    [Parameter(Mandatory)] [string]$Binary,
    [switch]$DisposableVm
)

$ErrorActionPreference = 'Stop'
if (-not $DisposableVm) { throw 'run the efs check only in a disposable windows vm' }
$Binary = (Resolve-Path -LiteralPath $Binary).ProviderPath
$sudo = Join-Path $env:SystemRoot 'System32\sudo.exe'
$temp = Get-Item -LiteralPath $env:TEMP -Force
$drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($temp.FullName))
if ($drive.DriveType -ne 'Fixed') { throw 'the temp directory must be on a local disk' }
for ($dir = $temp; $dir; $dir = $dir.Parent) {
    if ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "the temp path crosses a reparse point at $($dir.FullName)"
    }
}
if ($drive.DriveFormat -ne 'NTFS') {
    Write-Output "efs skipped because the temp directory is on $($drive.DriveFormat) instead of ntfs"
    exit 0
}

function Assert-Preview([string]$Path, [string[]]$Options, [string]$Expected) {
    $output = & $sudo $Binary apt opt gop stop remove -n @Options $Path 2>&1
    $text = $output -join [Environment]::NewLine
    if ($LASTEXITCODE -ne 0) { throw "dry run failed for $Path with $Options, exit $LASTEXITCODE. $text" }
    if ($Expected) {
        if ($text -cnotmatch [regex]::Escape($Expected)) { throw "expected '$Expected' in $text" }
    } elseif ($text -match '(?<![a-z])efs(?![a-z])') {
        throw "unexpected efs output for $Path with $Options. $text"
    }
}

$root = Join-Path $temp.FullName ('sudo-mudo-ntfs-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null
try {
    $plain = Join-Path $root 'plain.txt'
    $first = Join-Path $root 'one.txt'
    foreach ($path in $plain, $first) {
        [IO.File]::WriteAllText($path, 'disposable ntfs sentinel')
    }
    try {
        [IO.File]::Encrypt($first)
    } catch {
        $cause = $_.Exception.GetBaseException()
        # windows reports a missing efs driver, an unsupported volume or a disabled policy.
        if ($cause -is [NotSupportedException] -or ($cause.HResult -band 0xffff) -in 6004, 6010, 6014, 6015) {
            Write-Output "efs skipped because file encryption is unavailable. $($cause.Message)"
            return
        }
        throw
    }
    # the directory sets a default for new files. only the child adds to the count.
    $folder = Join-Path $root 'nested'
    New-Item -ItemType Directory -Path $folder | Out-Null
    & "$env:SystemRoot\System32\cipher.exe" /e $folder | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "cipher failed for $folder, exit $LASTEXITCODE" }
    $second = Join-Path $folder 'two.txt'
    [IO.File]::WriteAllText($second, 'disposable ntfs sentinel')
    foreach ($path in $first, $folder, $second) {
        if (-not ([IO.File]::GetAttributes($path) -band [IO.FileAttributes]::Encrypted)) {
            throw "windows did not mark $path as encrypted"
        }
    }
    Assert-Preview $first @('-v') '1 file marked as encrypted with efs (windows file encryption)'
    Assert-Preview $root @('-r', '-v') '2 files marked as encrypted with efs (windows file encryption)'
    Assert-Preview $root @('-r', '-v', '--exclude', 'one.txt') '1 file marked as encrypted with efs (windows file encryption)'
    Assert-Preview $root @('-r', '-v', '--exclude', 'one.txt', '--exclude', 'two.txt')
    Assert-Preview $plain @('-v')
    Assert-Preview $first @()
    Assert-Preview $first @('-q')
    Assert-Preview $first @('--json')
    foreach ($path in $plain, $first, $second) {
        if ([IO.File]::ReadAllText($path) -cne 'disposable ntfs sentinel') { throw "dry run changed $path" }
    }
    Write-Output 'efs counts appeared only in the details and respected exclusions'
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
