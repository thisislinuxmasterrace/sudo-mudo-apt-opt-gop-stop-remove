# disposable cloud placeholder checks: files of a sync root registered here with the cloud filter
# api, in the states a sync service leaves them, which windows may show other processes as plain
# files. local placeholders must keep their bytes and the dehydrated one must stay offline.
# run only in the isolated windows vm as administrator.
param(
    [Parameter(Mandatory)] [string]$Binary,
    [Parameter(Mandatory)] [string]$ScratchRoot
)

$ErrorActionPreference = 'Stop'
$Binary = (Resolve-Path -LiteralPath $Binary).ProviderPath
$sudo = Join-Path $env:SystemRoot 'System32\sudo.exe'
if (-not (Test-Path -LiteralPath $sudo -PathType Leaf)) { throw 'native windows sudo is unavailable' }
$ScratchRoot = (Resolve-Path -LiteralPath $ScratchRoot).ProviderPath
$root = Join-Path $ScratchRoot ('sudo-mudo-sync-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class MudoCloudFilter {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct Registration {
        public uint StructSize;
        public string ProviderName;
        public string ProviderVersion;
        public IntPtr SyncRootIdentity;
        public uint SyncRootIdentityLength;
        public IntPtr FileIdentity;
        public uint FileIdentityLength;
        public Guid ProviderId;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Policies {
        public uint StructSize;
        public ushort HydrationPrimary;
        public ushort HydrationModifier;
        public ushort PopulationPrimary;
        public ushort PopulationModifier;
        public uint InSync;
        public uint HardLink;
        public uint PlaceholderManagement;
    }

    [DllImport("cldapi.dll", CharSet = CharSet.Unicode)]
    static extern int CfRegisterSyncRoot(string path, ref Registration registration, ref Policies policies, uint flags);

    [DllImport("cldapi.dll", CharSet = CharSet.Unicode)]
    public static extern int CfUnregisterSyncRoot(string path);

    [DllImport("cldapi.dll")]
    static extern int CfConvertToPlaceholder(IntPtr file, byte[] identity, uint identityLength, uint flags, out long usn, IntPtr overlapped);

    public static int Register(string path) {
        var registration = new Registration {
            ProviderName = "sudo mudo test",
            ProviderVersion = "1",
            ProviderId = Guid.NewGuid(),
        };
        registration.StructSize = (uint)Marshal.SizeOf(typeof(Registration));
        // full hydration and population: no callbacks are needed for what this test does.
        var policies = new Policies { HydrationPrimary = 2, PopulationPrimary = 3 };
        policies.StructSize = (uint)Marshal.SizeOf(typeof(Policies));
        return CfRegisterSyncRoot(path, ref registration, ref policies, 0);
    }

    // flags: 1 marks the placeholder in sync, 2 dehydrates it.
    public static int Convert(Microsoft.Win32.SafeHandles.SafeFileHandle file, string identity, uint flags) {
        byte[] bytes = System.Text.Encoding.UTF8.GetBytes(identity);
        long usn;
        return CfConvertToPlaceholder(file.DangerousGetHandle(), bytes, (uint)bytes.Length, flags, out usn, IntPtr.Zero);
    }
}
'@

function New-Placeholder([string]$Name, [uint32]$Flags) {
    $path = Join-Path $root $Name
    [System.IO.File]::WriteAllText($path, "placeholder sentinel $Name")
    $stream = [System.IO.File]::Open($path, 'Open', 'ReadWrite', 'None')
    try {
        $result = [MudoCloudFilter]::Convert($stream.SafeFileHandle, $Name, $Flags)
    } finally {
        $stream.Dispose()
    }
    if ($result -ne 0) { throw ('CfConvertToPlaceholder failed for {0}: 0x{1:x8}' -f $Name, $result) }
    return $path
}

function Get-OfflineFlags([string]$Path) {
    # windows can hide the offline bit from powershell but still show recall on data access.
    $attributes = (Get-Item -LiteralPath $Path -Force).Attributes
    return [int]$attributes -band ([int][IO.FileAttributes]::Offline -bor 0x00400000)
}

function Assert-Sentinel([string]$Path) {
    if ((Get-OfflineFlags $Path) -ne 0) { throw "$Path went offline" }
    $name = Split-Path -Leaf $Path
    $expected = [Text.Encoding]::UTF8.GetBytes("placeholder sentinel $name")
    $actual = [IO.File]::ReadAllBytes($Path)
    if ([Convert]::ToBase64String($actual) -cne [Convert]::ToBase64String($expected)) {
        throw "$name changed after the refusal"
    }
}

$failures = 0
function Assert-Refused([string]$Path, [string]$Expected) {
    $before = (Get-Item -LiteralPath $Path -Force).Attributes
    $output = & $sudo $Binary apt opt gop stop remove -y $Path 2>&1
    $code = $LASTEXITCODE
    $global:LASTEXITCODE = 0
    $text = $output -join "`n"
    Write-Output "----- $(Split-Path -Leaf $Path) ($before): exit $code"
    $output | ForEach-Object { Write-Output "  $_" }
    if ($code -ne 4 -or -not (Test-Path -LiteralPath $Path)) {
        Write-Output "[FAIL] $(Split-Path -Leaf $Path) was not refused"
        $script:failures++
    } elseif ($text -notmatch [regex]::Escape($Expected)) {
        Write-Output "[FAIL] $(Split-Path -Leaf $Path) refusal does not say: $Expected"
        $script:failures++
    } else {
        Write-Output "[PASS] $(Split-Path -Leaf $Path) refused"
    }
}

$registered = $false
try {
    $result = [MudoCloudFilter]::Register($root)
    if ($result -ne 0) { throw ('CfRegisterSyncRoot failed: 0x{0:x8}' -f $result) }
    $registered = $true

    $plain = Join-Path $root 'plain.txt'
    [System.IO.File]::WriteAllText($plain, 'a plain file inside the sync root')
    $hydrated = New-Placeholder 'hydrated.txt' 1
    $pinned = New-Placeholder 'pinned.txt' 1
    & attrib.exe +P $pinned
    if ($LASTEXITCODE -ne 0) { throw "attrib +P failed: $LASTEXITCODE" }
    $dehydrated = New-Placeholder 'dehydrated.txt' 3

    # an in-sync placeholder with its data: a reparse point without an offline flag.
    Assert-Refused $hydrated 'refusing to erase it'
    Assert-Sentinel $hydrated
    Assert-Refused $pinned 'refusing to erase it'
    Assert-Sentinel $pinned
    # reading this placeholder would fetch it, so compare only its offline flags.
    $offline = Get-OfflineFlags $dehydrated
    if ($offline -eq 0) { throw 'the dehydrated fixture is not offline' }
    Assert-Refused $dehydrated 'cloud or offline placeholder'
    if ((Get-OfflineFlags $dehydrated) -ne $offline) { throw 'the refusal changed the offline flags' }
    $card = (& $sudo $Binary apt opt gop stop remove -n $dehydrated 2>&1) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "the dry run failed: $card" }
    $global:LASTEXITCODE = 0
    if ((Get-OfflineFlags $dehydrated) -ne $offline) { throw 'the dry run changed the offline flags' }
    if ($card -notmatch [regex]::Escape('cloud: 1 file is a cloud placeholder, which is not erased')) {
        Write-Output $card
        Write-Output '[FAIL] the card does not name the refused placeholder'
        $failures++
    } else {
        Write-Output '[PASS] the card names the refused placeholder'
    }

    $output = & $sudo $Binary apt opt gop stop remove -y $plain 2>&1
    $code = $LASTEXITCODE
    $global:LASTEXITCODE = 0
    Write-Output "----- plain.txt: exit $code"
    if ($code -ne 0 -or (Test-Path -LiteralPath $plain)) {
        $output | ForEach-Object { Write-Output "  $_" }
        Write-Output '[FAIL] a plain file in the sync root was not erased'
        $failures++
    } else {
        Write-Output '[PASS] plain.txt erased'
    }
} finally {
    if ($registered) { [MudoCloudFilter]::CfUnregisterSyncRoot($root) | Out-Null }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Output "placeholder failures: $failures"
if ($failures -gt 0) { exit 1 }
