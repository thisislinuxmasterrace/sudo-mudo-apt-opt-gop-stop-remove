# checks native sudo modes on a disposable windows vm and restores inline mode.

param(
    [Parameter(Mandatory)]
    [string]$Unit,
    [switch]$DisposableVm
)

$ErrorActionPreference = 'Stop'
if (-not $DisposableVm) { throw 'this test changes native sudo settings and requires a disposable vm' }
$Unit = (Resolve-Path -LiteralPath $Unit).Path
$sudo = Join-Path $env:SystemRoot 'System32\sudo.exe'
$test = 'invocation::windows_sudo::tests::reads_live_configuration'

function Test-SudoMode([string]$Option, [string]$Expected) {
    & $sudo config --enable $Option
    if ($LASTEXITCODE -ne 0) { throw "sudo configuration failed for $Option (exit $LASTEXITCODE)" }
    $env:MUDO_EXPECT_SUDO_MODE = $Expected
    Write-Output "checking $Option, build $env:MUDO_EXPECT_SUDO_BUILD"
    & $Unit --ignored --nocapture --exact $test
    if ($LASTEXITCODE -ne 0) { throw "configuration check failed for $Option" }
}

$env:MUDO_EXPECT_SUDO_BUILD = [string][Environment]::OSVersion.Version.Build
try {
    foreach ($entry in @(
        @{ Option = 'forceNewWindow'; Expected = 'NewWindow' }
        @{ Option = 'disableInput'; Expected = 'InputDisabled' }
        @{ Option = 'normal'; Expected = 'Inline' }
        @{ Option = 'disable'; Expected = 'Disabled' }
    )) {
        Test-SudoMode $entry.Option $entry.Expected
    }
} finally {
    try {
        Test-SudoMode 'normal' 'Inline'
    } finally {
        Remove-Item Env:MUDO_EXPECT_SUDO_MODE, Env:MUDO_EXPECT_SUDO_BUILD -ErrorAction SilentlyContinue
    }
}
