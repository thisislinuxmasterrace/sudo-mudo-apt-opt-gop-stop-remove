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

# the time a result line names (` in 11 s`, ` in 23 min 18 s`, ` in 2 h 5 min`) depends on the vm,
# so it is left out of result lines, as on linux.
function Remove-Elapsed([string]$Value) {
    return $Value -creplace '(?m)^((?:\x1b\[32m)?erased(?:\x1b\[0m)? [^\n]*?) in [0-9]+ (?:h [0-9]+ min|min [0-9]+ s|s)(?![0-9A-Za-z])', '$1'
}

# whether the vm's volume reports flash decides this warning. the json and log cases record the
# medium as captured; the warning is dropped from stderr like on linux and checked against that
# medium instead, so it is optional but consistent within a case.
$flashWarning = [regex]'(?m)^[^\n]*: on a flash \(non-rotational\) device, the device may keep old data in blocks it remapped\n'

# the vm decides how many shadow copies its volume has: only known or null is recorded, and the
# reason that a count above 0 adds is dropped with it.
# the json document lists the shadow copies as a copy only while the count is above 0, so the copy
# is dropped. its release number changes with every version, and the free space of the vm's volume
# with every run.
function Normalize-VolumeFacts([string]$Value) {
    $Value = $Value -creplace ',?\{"kind":"snapshots","scope":"volume","tool":"vss","count":[0-9]+,"fails":false\}', ''
    $Value = $Value.Replace('"copies":[,', '"copies":[')
    $Value = $Value -creplace '"tool_version":"[^"]*"', '"tool_version":"<version>"'
    $Value = $Value -creplace '"free_bytes":[0-9]+', '"free_bytes":"<n>"'
    $Value = $Value -creplace '"snapshots":[0-9]+', '"snapshots":"<n>"'
    return $Value -creplace ',"the volume has (local snapshots|shadow copies); whether they keep old versions of this object is unknown"', ''
}

# the card lists the shadow copies as a copy only while the count is above 0, and the erase then
# names them as still there. a block that holds nothing else reads like no copies, and the detectors
# that ran are left out of that line in both cases.
function Normalize-CardSnapshots([string]$Value) {
    $Value = $Value -creplace '(?m)^  copies of known kinds:\n    snapshots: drive [A-Z]: has [0-9]+ shadow cop(y|ies); any taken while (the file|these files) existed keep (it|them)\n(?!    )', "  no copies of known kinds found (<detectors>)`n"
    $Value = $Value -creplace '(?m)^  no copies of known kinds found \([^)\n]*\)$', '  no copies of known kinds found (<detectors>)'
    return $Value -creplace '(?m)^(warning: [^\n]*: )?still there: [0-9]+ shadow cop(y|ies)\n', ''
}

function Read-FixtureLog([string]$Path, [string]$Root) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    $value = Normalize-Text ([IO.File]::ReadAllText($Path)) $Root
    if ($value.Length -eq 0) { return $value }
    $time = [regex]'"time":"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z"'
    $runId = [regex]'"run_id":"[0-9a-f]{32}"'
    foreach ($line in $value.TrimEnd("`n").Split("`n")) {
        $record = $line | ConvertFrom-Json
        # every record but `target` has one time; `start` also has the run id.
        $times = if ($record.type -ceq 'target') { 0 } else { 1 }
        if ($time.Matches($line).Count -ne $times) { throw 'invalid log timestamp' }
        $ids = if ($record.type -ceq 'start') { 1 } else { 0 }
        if ($runId.Matches($line).Count -ne $ids) { throw 'invalid log run id' }
    }
    return $runId.Replace($time.Replace($value, '"time":"<time>"'), '"run_id":"<run_id>"')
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
        'wipe-file' { @('free-space', $File, '--dry-run') }
        'details-wipe-file' { @('free-space', '-n', '-v', $File) }
        'json-without-dry' { @('--json', $File) }
        'json-with-wipe' { @('free-space', '--dry-run', '--json', $Root) }
        'log-with-wipe' { @('free-space', '--log', $Log, $Root) }
        # refused by name before anything is opened.
        device { @('--dry-run', '\\.\PhysicalDrive0') }
        'device-mixed' { @('--dry-run', '\\.\PhysicalDrive0', $File) }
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
        $caseArguments = @(Get-CaseArguments $Case $root $file $tree $log)
        # -q goes after a mode word, which counts only as the first word.
        if ($caseArguments.Count -gt 0 -and $caseArguments[0] -eq 'free-space') {
            $arguments += 'free-space'
            $caseArguments = @($caseArguments | Select-Object -Skip 1)
        }
        if ($Quiet) { $arguments += '-q' }
        $arguments += $caseArguments
        $result = Invoke-Pipe $arguments
        $result.stdout = Normalize-Text $result.stdout $root
        $result.stderr = Remove-Elapsed (Normalize-Text $result.stderr $root)
        if ($Case -eq 'version') {
            # the corpus keeps the program name as printed and drops the release number.
            $result.stdout = $result.stdout -creplace ' [0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?\n\z', " <version>`n"
        }
        if ($Case -eq 'existing-log') {
            if ([IO.File]::ReadAllText($log) -cne 'existing log') { throw 'the existing log changed' }
            $result['log'] = $null
        } else { $result['log'] = Read-FixtureLog $log $root }
        $flash = $flashWarning.IsMatch($result.stderr)
        if ($flash) {
            $result.stderr = $flashWarning.Replace($result.stderr, '')
            # a block that held only the warning leaves its gap behind.
            if ($result.stderr.StartsWith("`n", [StringComparison]::Ordinal)) { $result.stderr = $result.stderr.Substring(1) }
        }
        $result.stdout = Normalize-CardSnapshots (Normalize-VolumeFacts $result.stdout)
        $result.stderr = Normalize-CardSnapshots $result.stderr
        if ($null -ne $result['log']) { $result['log'] = Normalize-VolumeFacts $result['log'] }
        $recorded = $result.stdout + [string]$result['log']
        # only the free-space run still prints the flash warning; the erase card names the medium in
        # its verdict instead. a printed warning must match the recorded medium.
        if ($flash -and $recorded.Contains('"medium":') -and -not $recorded.Contains('"medium":"flash"')) {
            throw "${Case}: the flash warning does not match the recorded medium"
        }
        return $result
    } finally {
        Remove-Item -LiteralPath $root -Recurse -Force
    }
}

$cases = @(
    'dry', 'json', 'exclude-json', 'erase-file', 'erase-tree', 'exclude', 'existing-log', 'nested-log',
    'missing', 'directory', 'wipe-file', 'details-wipe-file', 'json-without-dry', 'json-with-wipe', 'log-with-wipe',
    'device', 'device-mixed', 'stdin-needs-force', 'no-paths', 'unknown-option', 'zero-passes', 'short-help', 'help', 'version'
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
