# the windows checks, run elevated in the vm by runner.ps1: what the windows ci jobs run, plus the
# parts hosted runners skip because they have no native sudo. `run.sh` puts the binaries next to it.

param([string]$SharePath = '\\host.lan\Data')

$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$shell = (Get-Process -Id $PID).Path
$failed = [System.Collections.Generic.List[string]]::new()

$iterationsPath = Join-Path $here 'interrupt-iterations.txt'
if (Test-Path -LiteralPath $iterationsPath) {
    $iterations = [int](Get-Content -LiteralPath $iterationsPath -Raw)
    & $shell -NoProfile -File (Join-Path $here 'interrupt-torture.ps1') -DisposableVm `
        -Binary (Join-Path $here 'mudo.exe') -Iterations $iterations
    exit $LASTEXITCODE
}

function Invoke-Step([string]$Name, [scriptblock]$Body) {
    Write-Output "===== $Name"
    $global:LASTEXITCODE = 0
    try {
        & $Body
        if ($LASTEXITCODE -ne 0) { throw "exit code $LASTEXITCODE" }
        Write-Output "===== $($Name): ok"
    } catch {
        Write-Output "===== $($Name): failed ($($_.Exception.Message))"
        $failed.Add($Name)
    }
}

$release = Join-Path $here 'mudo.exe'
# the integration tests run the debug binary at the path the build compiled in; a unix-style
# absolute path resolves on the system drive.
$compiled = (Get-Content -LiteralPath (Join-Path $here 'debug-path.txt') -Raw).Trim()
$debug = $env:SystemDrive + $compiled.Replace('/', '\')
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $debug) | Out-Null
Copy-Item -LiteralPath (Join-Path $here 'mudo-debug.exe') -Destination $debug -Force

Write-Output "$([Environment]::OSVersion.VersionString)"
Invoke-Step 'unit tests' { & (Join-Path $here 'unit.exe') }
Invoke-Step 'invocation tests' { & (Join-Path $here 'invocation.exe') }
Invoke-Step 'native sudo' { & "$env:SystemRoot\System32\sudo.exe" $release apt opt gop stop remove --version }
Invoke-Step 'individual data stream refusal' {
    $stream = 'C:\work\c:notes'
    foreach ($case in @(
        @{ options = @('-n', '--json', $stream) }
        @{ options = @('-n', '--json', '--files-from', '-') }
        @{ options = @('free-space', '-n', '--json', $stream) }
        @{ options = @('check', '--json', $stream) }
    )) {
        $options = $case.options
        $text = $stream | & "$env:SystemRoot\System32\sudo.exe" $release apt opt gop stop remove @options 2>$null
        if ($LASTEXITCODE -ne 1) { throw "expected a path refusal for $options, got $LASTEXITCODE" }
        $report = $text | ConvertFrom-Json
        if ($report.errors.Count -ne 1 -or $report.errors[0].path -cne $stream -or
            $report.errors[0].message -notmatch 'individual data stream') {
            throw "the original stream path was not refused for $options"
        }
    }
    $global:LASTEXITCODE = 0
}
Invoke-Step 'golden output' {
    # the output goes to the job dir on the share: the runner deletes this local copy.
    $golden = Join-Path $SharePath 'windows.actual.json'
    if (Test-Path -LiteralPath (Join-Path $here 'golden-capture.txt')) {
        & $shell -NoProfile -File (Join-Path $here 'windows.ps1') -DisposableVm `
            -Binary $release -Corpus $golden -Capture
    } else {
        & $shell -NoProfile -File (Join-Path $here 'windows.ps1') -DisposableVm `
            -Binary $release -Corpus (Join-Path $here 'windows.json') -Actual $golden
    }
}
Invoke-Step 'remote wipe refusal' {
    $output = & "$env:SystemRoot\System32\sudo.exe" $release apt opt gop stop remove free-space $SharePath --dry-run 2>&1
    $output | Write-Output
    if ($LASTEXITCODE -ne 1 -or ($output -join "`n") -notmatch 'its free space belongs to the server') {
        throw 'remote wipe dry run was not refused'
    }
    $global:LASTEXITCODE = 0
}
Invoke-Step 'locked file scenarios' {
    & $shell -NoProfile -File (Join-Path $here 'locks.ps1') -Binary $release
}
Invoke-Step 'fat32 volumes' {
    & $shell -NoProfile -File (Join-Path $here 'fat32.ps1') -Binary $release -ScratchRoot $env:TEMP
}
Invoke-Step 'cloud placeholders' {
    & $shell -NoProfile -File (Join-Path $here 'placeholders.ps1') -Binary $release -ScratchRoot $env:TEMP
}
Invoke-Step 'efs details' {
    & $shell -NoProfile -File (Join-Path $here 'efs.ps1') -DisposableVm -Binary $release
}
Invoke-Step 'bitlocker states' {
    & $shell -NoProfile -File (Join-Path $here 'bitlocker.ps1') -Binary $release -ScratchRoot $env:TEMP
}

Remove-Item -LiteralPath $debug -Force -ErrorAction SilentlyContinue
Write-Output ''
if ($failed.Count -gt 0) {
    Write-Output "failed: $($failed -join ', ')"
    exit 1
}
Write-Output 'all windows checks passed'
