# compares native sudo pipe streams on a windows vm.

param(
    [Parameter(Mandatory)][string]$Binary,
    [Parameter(Mandatory)][string]$Corpus,
    [string]$Actual,
    [switch]$Capture,
    [switch]$DisposableVm
)

$ErrorActionPreference = 'Stop'
if (-not $DisposableVm) { throw 'run the golden corpus on a disposable windows vm' }
$Binary = (Resolve-Path -LiteralPath $Binary).Path
$sudo = Join-Path $env:SystemRoot 'System32\sudo.exe'
if (-not (Test-Path -LiteralPath $sudo -PathType Leaf)) { throw 'native sudo is unavailable' }

function Invoke-Pipe([string[]]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new($sudo)
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = [Text.UTF8Encoding]::new($false, $true)
    $start.StandardErrorEncoding = [Text.UTF8Encoding]::new($false, $true)
    foreach ($arg in $Arguments) { $start.ArgumentList.Add($arg) }
    $process = [Diagnostics.Process]::Start($start)
    try {
        $process.StandardInput.Close()
        $out = $process.StandardOutput.ReadToEndAsync()
        $err = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(30000)) {
            $process.Kill($true)
            throw 'native sudo did not exit within 30 seconds'
        }
        if (-not [Threading.Tasks.Task]::WaitAll(@($out, $err), 5000)) {
            throw 'native sudo output remained open after exit'
        }
        return [ordered]@{ exit = $process.ExitCode; stdout = $out.Result; stderr = $err.Result }
    } finally { $process.Dispose() }
}

function Normalize-Text([string]$Value, [string]$Root) {
    $Value = $Value.Replace($Root, '<tmp>', [StringComparison]::OrdinalIgnoreCase)
    $Value = $Value.Replace($Root.Replace('\', '\\'), '<tmp>', [StringComparison]::OrdinalIgnoreCase)
    $Value = $Value.Replace($Binary, '<binary>', [StringComparison]::OrdinalIgnoreCase)
    return $Value.Replace("`r`n", "`n")
}

function Read-FixtureLog([string]$Path, [string]$Root) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    $value = Normalize-Text ([IO.File]::ReadAllText($Path)) $Root
    if ($value.Length -eq 0) { return $value }
    $time = [regex]'"time":"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z"'
    foreach ($line in $value.TrimEnd("`n").Split("`n")) {
        if ($time.Matches($line).Count -ne 1) { throw 'invalid log timestamp' }
        $line | ConvertFrom-Json | Out-Null
    }
    return $time.Replace($value, '"time":"<time>"')
}

function Get-CaseArguments([string]$Case, [string]$Root, [string]$File, [string]$Tree, [string]$Log) {
    switch ($Case) {
        dry { @('--dry-run', $File) }
        json { @('--dry-run', '--json', $File) }
        'exclude-json' { @('-r', '--exclude', 'child', '--dry-run', '--json', $Tree) }
        'erase-file' { @('-f', '--log', $Log, $File) }
        'erase-tree' { @('-rf', '--log', $Log, $Tree) }
        exclude { @('-rf', '--exclude', 'child', '--log', $Log, $Tree) }
        'existing-log' { @('-f', '--log', $Log, $File) }
        'nested-log' { @('-rf', '--log', $Log, $Tree) }
        missing { @('-f', $File, (Join-Path $Root 'missing')) }
        directory { @('-f', $Tree) }
        'wipe-file' { @('--wipe-free', $File, '--dry-run') }
        'json-without-dry' { @('--json', $File) }
        'json-with-wipe' { @('--dry-run', '--json', '--wipe-free', $Root) }
        'log-with-wipe' { @('--log', $Log, '--wipe-free', $Root) }
        'stdin-needs-force' { @('--files-from', '-') }
        'no-paths' { @() }
        'unknown-option' { @('--no-such-flag', $File) }
        'zero-passes' { @('--passes', '0', $File) }
        'short-help' { @('-h') }
        help { @('--help') }
        version { @('--version') }
        default { throw "unknown case: $Case" }
    }
}

function Invoke-Case([string]$Case, [bool]$Quiet) {
    $root = Join-Path ([IO.Path]::GetTempPath()) "mudo-golden-$([guid]::NewGuid().ToString('N'))"
    $file = Join-Path $root 'data'
    $tree = Join-Path $root 'tree'
    $log = if ($Case -eq 'nested-log') { Join-Path $tree 'erase.log' } else { Join-Path $root 'erase.log' }
    [IO.Directory]::CreateDirectory($tree) | Out-Null
    try {
        [IO.File]::WriteAllText($file, 'sensitive data')
        [IO.File]::WriteAllText((Join-Path $tree 'child'), 'sensitive data')
        if ($Case -eq 'existing-log') { [IO.File]::WriteAllText($log, 'existing log') }
        $arguments = @($Binary, 'apt', 'opt', 'gop', 'stop', 'remove')
        if ($Quiet) { $arguments += '-q' }
        $arguments += @(Get-CaseArguments $Case $root $file $tree $log)
        $result = Invoke-Pipe $arguments
        $result.stdout = Normalize-Text $result.stdout $root
        $result.stderr = Normalize-Text $result.stderr $root
        if ($Case -eq 'version') {
            # the corpus keeps the program name as printed and drops the release number.
            $result.stdout = $result.stdout -creplace ' [0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?\n\z', " <version>`n"
        }
        if ($Case -eq 'existing-log') {
            if ([IO.File]::ReadAllText($log) -cne 'existing log') { throw 'the existing log changed' }
            $result['log'] = $null
        } else { $result['log'] = Read-FixtureLog $log $root }
        return $result
    } finally {
        Remove-Item -LiteralPath $root -Recurse -Force
    }
}

$cases = @(
    'dry', 'json', 'exclude-json', 'erase-file', 'erase-tree', 'exclude', 'existing-log', 'nested-log',
    'missing', 'directory', 'wipe-file', 'json-without-dry', 'json-with-wipe', 'log-with-wipe',
    'stdin-needs-force', 'no-paths', 'unknown-option', 'zero-passes', 'short-help', 'help', 'version'
)
$oldColor = $env:NO_COLOR
$oldTerm = $env:TERM
$report = [ordered]@{}
try {
    $env:NO_COLOR = $null
    $env:TERM = 'xterm'
    foreach ($case in $cases) {
        $report[$case] = [ordered]@{
            pipe = Invoke-Case $case $false
            'pipe-quiet' = Invoke-Case $case $true
        }
    }
} finally {
    $env:NO_COLOR = $oldColor
    $env:TERM = $oldTerm
}

if ($report.version.pipe.exit -ne 0 -or -not $report.version.pipe.stdout.EndsWith(" <version>`n", [StringComparison]::Ordinal)) {
    throw "native sudo did not produce the cli version: $($report.version.pipe | ConvertTo-Json -Compress)"
}
if (($report.dry.pipe.stdout + $report.dry.pipe.stderr) -match '\x1b\[[0-9;]*m') {
    throw 'pipe dry run unexpectedly captured color'
}

$json = (($report | ConvertTo-Json -Depth 10) + "`n").Replace("`r`n", "`n")
if ($Capture) {
    [IO.File]::WriteAllText([IO.Path]::GetFullPath($Corpus), $json)
} else {
    $expected = [IO.File]::ReadAllText([IO.Path]::GetFullPath($Corpus)).Replace("`r`n", "`n")
    if ($json -cne $expected) {
        if (-not $Actual) { throw "the windows output differs from $Corpus" }
        [IO.File]::WriteAllText([IO.Path]::GetFullPath($Actual), $json)
        throw "the windows output differs from $Corpus; actual output in $Actual"
    }
}
