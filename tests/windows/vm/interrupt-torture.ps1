# run only in the disposable windows vm with native sudo enabled.
param(
    [Parameter(Mandatory)] [string]$Binary,
    [Parameter(Mandatory)] [switch]$DisposableVm,
    [ValidateRange(1, 2147483647)] [int]$Iterations = 4,
    [int]$Seed = 9357
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $DisposableVm) { throw 'the disposable vm switch is required' }
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'an elevated token is required'
}
$system32 = Join-Path $env:SystemRoot 'System32'
$sudo = Join-Path $system32 'sudo.exe'
if (([Environment]::Is64BitOperatingSystem -and -not [Environment]::Is64BitProcess) -or
    -not (Test-Path -LiteralPath $sudo -PathType Leaf)) { throw 'native system32 sudo is unavailable' }
$Binary = (Get-Item -LiteralPath $Binary).FullName
if (-not (Test-Path -LiteralPath $Binary -PathType Leaf) -or $Binary -notmatch '\.exe$' -or
    $Binary -match '["\r\n]') { throw 'binary must be a windows executable path' }
Add-Type -Path @(
    (Join-Path $PSScriptRoot 'interrupt-console.cs')
    (Join-Path $PSScriptRoot 'interrupt-console-native.cs')
)

$id = [guid]::NewGuid().ToString('N')
$temp = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath())
if ($temp -notmatch '^[a-z]:\\[^"\r\n]*$' -or $temp -match '[^\x20-\x7e]') {
    throw 'a local ascii temp path is required for diskpart'
}
$scratch = Join-Path $temp "mudo-interrupt-$id"
$image = Join-Path $scratch 'campaign.vhd'
$label = "mudo-$($id.Substring(0, 12))"
$diskNumber = $null
$drive = $null
$volumeId = $null
$caseFailures = [System.Collections.Generic.List[string]]::new()
$stats = [ordered]@{ baseline = 0; delivered = 0; missed = 0; complete = 0; aborted = 0;
    interrupted = 0; diagnostic = 0; console = 0; failed = 0 }
$scenarios = 'file', 'tree', 'read-back', 'many', 'log', 'wipe'
$events = 'ctrl-c', 'ctrl-break', 'close'
$eventDeliveries = @{ 'ctrl-c' = 0; 'ctrl-break' = 0; close = 0 }
$interruptedPairs = @{}
$rng = [Random]::new($Seed)
$payload = [byte[]]::new(1MB)
[Random]::new(173).NextBytes($payload)

function Get-ImageDisk {
    $info = Get-DiskImage -ImagePath $image
    $disks = @($info | Get-Disk)
    if (-not $info.Attached -or $disks.Count -ne 1 -or $disks[0].Size -ne 256MB -or
        $disks[0].BusType -ne 'File Backed Virtual' -or
        ($null -ne $diskNumber -and $disks[0].Number -ne $diskNumber)) {
        throw 'image disk identity mismatch'
    }
    $disks[0]
}

function Assert-ImageVolume {
    $disk = Get-ImageDisk
    $partition = Get-Partition -DriveLetter $drive
    $volume = Get-Volume -DriveLetter $drive
    if ($partition.DiskNumber -ne $disk.Number -or $volume.FileSystem -ne 'NTFS' -or
        $volume.FileSystemLabel -cne $label -or -not $volumeId -or $volume.UniqueId -ne $volumeId) {
        throw 'image volume identity mismatch'
    }
}

function Assert-PlainDirectory([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force
    if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "unexpected directory identity: $Path"
    }
}

function Write-Payload([string]$Path, [int]$Blocks, [int]$Tail = 0) {
    $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    try {
        for ($i = 0; $i -lt $Blocks; $i++) { $stream.Write($payload, 0, $payload.Length) }
        $stream.Write($payload, 0, $Tail)
        $stream.Flush($true)
    } finally { $stream.Dispose() }
}

function Get-PlainEntries([string]$Path) {
    foreach ($item in Get-ChildItem -LiteralPath $Path -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "unexpected reparse point: $($item.FullName)"
        }
        $item
        if ($item.PSIsContainer) { Get-PlainEntries $item.FullName }
    }
}

function Assert-Log([string]$Path, [hashtable]$Before, [string[]]$Removed, [int]$ExpectedErrors, [bool]$MayLackEnd) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { throw 'erase log is missing' }
    $content = [IO.File]::ReadAllText($Path, [Text.UTF8Encoding]::new($false, $true))
    $successful = @{}
    $seen = @{}
    $errors = 0
    # schema 2: `start`, a `target` before the entries of each target, and `end` once the run returns
    # its exit code. windows ends a run on a console close as soon as its handler returns, which can
    # come before `end`, also after `interrupted:` was printed.
    $types = @()
    if ($content.Length -ne 0) {
        if (-not $content.EndsWith("`n")) { throw 'erase log ends in a partial line' }
        foreach ($line in $content.Substring(0, $content.Length - 1).Split("`n")) {
            if ([string]::IsNullOrWhiteSpace($line)) { throw 'empty erase log line' }
            $record = ConvertFrom-Json -InputObject $line
            if ($record.schema_version -ne 2) { throw "unexpected erase log record: $line" }
            $types += [string]$record.type
            if ($record.type -cne 'entry') {
                if ($record.type -cnotin @('start', 'target', 'end')) { throw "unexpected erase log record: $line" }
                continue
            }
            if ($null -eq $record.time -or -not $Before.ContainsKey($record.path) -or
                ($null -ne $record.detail -and $record.detail -isnot [string]) -or $seen.ContainsKey($record.path) -or
                $record.kind -cne 'file' -or $record.size -ne $Before[$record.path].Size) {
                throw "unexpected erase log record: $line"
            }
            $seen[$record.path] = $true
            if ($record.result -ceq 'erased' -and $record.overwritten -eq $true -and $record.path -in $Removed) {
                $successful[$record.path] = $true
            } elseif ($ExpectedErrors -ne 0 -and $record.result -ceq 'failed' -and
                      $record.detail -ceq 'interrupted' -and $null -eq $record.overwritten -and
                      $record.path -notin $Removed) {
                $errors++
            } else {
                throw "erase log outcome disagrees with the fixture: $line"
            }
        }
    }
    $ends = @($types | Where-Object { $_ -ceq 'end' }).Count
    if ($types.Count -eq 0 -or $types[0] -cne 'start' -or $ends -gt 1 -or
        ($ends -eq 1 -and $types[-1] -cne 'end') -or (-not $MayLackEnd -and $ends -ne 1)) {
        throw "erase log records are not start, targets, entries and end: $($types -join ',')"
    }
    if ($errors -gt 1 -or ($ExpectedErrors -ge 0 -and $errors -ne $ExpectedErrors) -or
        $successful.Count -ne $Removed.Count) {
        throw 'erase log does not match the recorded interruption and removed targets'
    }
}

function Invoke-Case([string]$Scenario, [string]$EventName, [int]$Iteration, [int]$DelayMs) {
    Assert-ImageVolume
    Assert-PlainDirectory $campaign
    $case = Join-Path $campaign "$Scenario-$EventName-$Iteration"
    $data = Join-Path $case 'data'
    $log = Join-Path $case 'erase.jsonl'
    $sentinel = Join-Path $case 'sentinel.txt'
    $result = $null
    $arguments = @()
    New-Item -ItemType Directory -Path $case | Out-Null
    try {
        New-Item -ItemType Directory -Path $data | Out-Null
        [IO.File]::WriteAllText($sentinel, "disposable interrupt sentinel $id")
        $sentinelHash = (Get-FileHash -LiteralPath $sentinel).Hash
        # one pass of random data writes each file once: the payloads are large enough that an event
        # delayed by up to 25 ms still lands while the pass runs.
        $options = @('-f', '-v')
        $targets = @()
        switch ($Scenario) {
            'tree' {
                $tree = Join-Path $data 'tree'
                $nested = Join-Path $tree 'inner\deep'
                New-Item -ItemType Directory -Path $nested | Out-Null
                Write-Payload (Join-Path $tree 'first.bin') 48
                Write-Payload (Join-Path $nested 'second.bin') 48
                $options += '-r'
                $targets += $tree
            }
            { $_ -in 'many', 'log' } {
                for ($i = 0; $i -lt 24; $i++) {
                    $target = Join-Path $data ('target-{0:d2}.bin' -f $i)
                    Write-Payload $target $(if ($i -eq 0) { 48 } else { 1 }) $i
                    $targets += $target
                }
                if ($Scenario -eq 'log') { $options += '--log', $log }
            }
            # the mode word comes first after the five words.
            'wipe' { $options = @('free-space') + $options; $targets += $data }
            default {
                $target = Join-Path $data 'payload.bin'
                Write-Payload $target 96
                $targets += $target
                if ($Scenario -eq 'read-back') { $options += '--read-back' }
            }
        }
        $before = @{}
        foreach ($entry in Get-PlainEntries $data) {
            $before[$entry.FullName] = @{
                Size = if ($entry.PSIsContainer) { -1 } else { $entry.Length }
                Hash = if ($entry.PSIsContainer) { '' } else { (Get-FileHash -LiteralPath $entry.FullName).Hash }
            }
        }
        Assert-ImageVolume
        Assert-PlainDirectory $case
        Assert-PlainDirectory $data
        foreach ($target in $targets) {
            if ($target -cne $data -and -not $before.ContainsKey($target)) {
                throw "target outside the case fixtures: $target"
            }
        }
        if ($Scenario -eq 'wipe' -and ($targets.Count -ne 1 -or $targets[0] -cne $data -or
                $before.Count -ne 0)) { throw 'unexpected wipe target' }
        $freeBefore = if ($Scenario -eq 'wipe') { (Get-Volume -DriveLetter $drive).SizeRemaining }
        $arguments = @($Binary, 'apt', 'opt', 'gop', 'stop', 'remove') + $options + $targets
        $result = [InterruptConsole]::Run($sudo, [string[]]$arguments, $EventName, $DelayMs, 120000)
        $output = [string]$result.Output
        $childExit = $result.MudoExit
        $sudoExit = $result.SudoExit
        $delivered = $result.Delivered
        if ($EventName -eq 'none' -and $delivered) { throw 'unexpected event delivery in baseline' }
        if ($EventName -ne 'none') {
            if ($delivered) { $stats.delivered++; $eventDeliveries[$EventName]++ }
            else { $stats.missed++ }
        }

        Assert-ImageVolume
        $sentinelItem = Get-Item -LiteralPath $sentinel -Force
        if ($sentinelItem.PSIsContainer -or ($sentinelItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            (Get-FileHash -LiteralPath $sentinel).Hash -ne $sentinelHash) { throw 'sentinel changed' }
        Assert-PlainDirectory $case
        Assert-PlainDirectory $data
        $allowed = @($data, $sentinel)
        if ($Scenario -eq 'log') { $allowed += $log }
        foreach ($entry in Get-ChildItem -LiteralPath $case -Force) {
            if ($entry.FullName -cnotin $allowed -or ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw "unexpected entry outside the target directory: $($entry.FullName)"
            }
        }
        $after = @{}
        $hidden = @()
        foreach ($entry in Get-PlainEntries $data) {
            if ($entry.Name -like '.fill-*') { throw "fill residue: $($entry.FullName)" }
            $size = if ($entry.PSIsContainer) { -1 } else { $entry.Length }
            if (-not $before.ContainsKey($entry.FullName)) {
                if ($entry.Name -cnotmatch '^\.[a-f0-9]{16}$' -or
                    (-not $output.Contains("the entry is left as $($entry.FullName)") -and
                     -not $output.Contains("the entry is left as \\?\$($entry.FullName)"))) {
                    throw "unreported remaining entry: $($entry.FullName)"
                }
                $hidden += $entry
            } elseif ($before[$entry.FullName].Size -ne $size) {
                throw "retained entry changed type or length: $($entry.FullName)"
            } else {
                $after[$entry.FullName] = $true
            }
        }
        foreach ($entry in $hidden) {
            $size = if ($entry.PSIsContainer) { -1 } else { $entry.Length }
            $parent = [IO.Path]::GetDirectoryName($entry.FullName)
            $candidates = @($before.Keys | Where-Object {
                -not $after.ContainsKey($_) -and $before[$_].Size -eq $size -and
                [IO.Path]::GetDirectoryName($_) -eq $parent
            })
            if ($candidates.Count -ne 1) { throw "unmatched hidden entry: $($entry.FullName)" }
            $after[$candidates[0]] = $true
        }
        $removed = @($before.Keys | Where-Object { -not $after.ContainsKey($_) })
        $complete = if ($Scenario -eq 'wipe') {
            if ((Get-Volume -DriveLetter $drive).SizeRemaining -lt ($freeBefore - 2MB)) {
                throw 'free space was not restored after wipe'
            }
            $match = [regex]::Match($output, 'erased the free space of .+: ([0-9]+(?:\.[0-9]+)?) (bytes?|kib|mib|gib) written')
            if ($match.Success) {
                $units = @{ byte = 1; bytes = 1; kib = 1KB; mib = 1MB; gib = 1GB }
                $count = [double]::Parse($match.Groups[1].Value, [cultureinfo]::InvariantCulture)
                $written = $count * $units[$match.Groups[2].Value]
                $written -gt 0 -and $written -ge ($freeBefore - 2MB) -and $after.Count -eq 0
            } else { $false }
        } else { $after.Count -eq 0 }
        $interruptMessage = $output -match '(?m)\binterrupted: '
        $consoleExit = $sudoExit -in @(-1073741510, 3221225786) -or $childExit -in @(-1073741510, 3221225786)
        $exit = if ($null -ne $childExit) { $childExit } else { $sudoExit }
        if ($consoleExit -and $delivered -and ($null -eq $childExit -or $childExit -in @(-1073741510, 3221225786))) {
            $outcome = 'console'
        } elseif ($exit -eq 0 -and $complete -and ($sudoExit -eq 0 -or ($consoleExit -and $delivered))) {
            $outcome = 'complete'
        } elseif ($exit -eq 3 -and $delivered -and $output -match '(?m)^nothing was erased\r?$' -and
            $removed.Count -eq 0 -and $after.Count -eq $before.Count) {
            foreach ($path in $before.Keys) {
                if ($before[$path].Hash -ne '' -and
                    (Get-FileHash -LiteralPath $path).Hash -ne $before[$path].Hash) {
                    throw "aborted run changed fixture: $path"
                }
            }
            $outcome = 'aborted'
        } elseif ($exit -eq 4 -and $delivered -and $interruptMessage) {
            $outcome = if ($null -ne $childExit) { 'interrupted' } else { 'diagnostic' }
        } else { throw "unexpected erase outcome: complete=$complete removed=$($removed.Count)" }

        if ($Scenario -eq 'log' -and ($outcome -notin @('aborted', 'console') -or
            $removed.Count -ne 0 -or (Test-Path -LiteralPath $log))) {
            $expectedErrors = if ($interruptMessage) {
                [int]($output -notmatch 'and the paths after it are untouched')
            } elseif ($outcome -eq 'console') { -1 } else { 0 }
            Assert-Log $log $before $removed $expectedErrors ($outcome -eq 'console')
        }
        if ($outcome -in @('aborted', 'interrupted', 'diagnostic', 'console')) {
            $interruptedPairs["$Scenario/$EventName"] = $true
        }
        if ($EventName -eq 'none') { $stats.baseline++ } else { $stats[$outcome]++ }
        Write-Output "scenario=$Scenario event=$EventName iteration=$Iteration delay-ms=$DelayMs delivered=$delivered sudo-exit=$sudoExit mudo-exit=$childExit outcome=$outcome removed=$($removed.Count) remaining=$($after.Count) complete=$complete interrupt-message=$interruptMessage console-exit=$consoleExit"
    } catch {
        $codes = if ($null -ne $result) {
            $tail = [string]$result.Output
            if ($tail.Length -gt 2400) { $tail = $tail.Substring($tail.Length - 2400) }
            "sudo-exit=$($result.SudoExit) mudo-exit=$($result.MudoExit) delivered=$($result.Delivered)`n$tail"
        } else { 'controller result unavailable' }
        throw "seed=$Seed scenario=$Scenario event=$EventName iteration=$Iteration delay-ms=$DelayMs args=$($arguments -join ' | '): $_`n$codes"
    } finally {
        Assert-ImageVolume
        Assert-PlainDirectory $case
        @(Get-PlainEntries $case) | Out-Null
        Remove-Item -LiteralPath $case -Recurse -Force
    }
}

for ($parent = Get-Item -LiteralPath $temp -Force; $null -ne $parent; $parent = $parent.Parent) {
    Assert-PlainDirectory $parent.FullName
}
New-Item -ItemType Directory -Path $scratch | Out-Null
$previousDirectory = [Environment]::CurrentDirectory
Push-Location -LiteralPath $scratch
try {
    [Environment]::CurrentDirectory = $scratch
    $commands = Join-Path $scratch 'create.txt'
    if (Test-Path -LiteralPath $image) { throw 'campaign image already exists' }
    @('create vdisk file="{0}" maximum=256 type=expandable' -f $image; 'exit') |
        Set-Content -LiteralPath $commands -Encoding Ascii
    & (Join-Path $system32 'diskpart.exe') /s $commands
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $image -PathType Leaf)) {
        throw "campaign image creation failed: $LASTEXITCODE"
    }
    Mount-DiskImage -ImagePath $image | Out-Null
    $disk = Get-ImageDisk
    $diskNumber = $disk.Number
    if ($disk.PartitionStyle -ne 'RAW') { throw 'new campaign image is not raw' }
    $disk | Initialize-Disk -PartitionStyle MBR | Out-Null
    $disk = Get-ImageDisk
    $partition = New-Partition -DiskNumber $disk.Number -UseMaximumSize -AssignDriveLetter
    $drive = $partition.DriveLetter
    $disk = Get-ImageDisk
    if ($drive -notmatch '^[a-z]$' -or (Get-Partition -DriveLetter $drive).DiskNumber -ne $disk.Number) {
        throw 'assigned partition identity mismatch'
    }
    $volume = $partition | Format-Volume -FileSystem NTFS -NewFileSystemLabel $label -Confirm:$false
    $volumeId = $volume.UniqueId
    Assert-ImageVolume
    $campaign = Join-Path "${drive}:\" "mudo-interrupt-$id"
    New-Item -ItemType Directory -Path $campaign | Out-Null
    :cases foreach ($scenario in $scenarios) {
        try { Invoke-Case $scenario 'none' 0 0 } catch { $stats.failed++; $caseFailures.Add([string]$_) }
        foreach ($eventName in $events) {
            for ($iteration = 1; $iteration -le $Iterations; $iteration++) {
                if ($stats.failed -ge 8) { break cases }
                try { Invoke-Case $scenario $eventName $iteration ($rng.Next(0, 26)) }
                catch { $stats.failed++; $caseFailures.Add([string]$_) }
            }
        }
    }
    Write-Output "seed=$Seed iterations=$Iterations $((@($stats.Keys | ForEach-Object { "$_=$($stats[$_])" })) -join ' ')"
    foreach ($eventName in $events) {
        Write-Output "event=$eventName deliveries=$($eventDeliveries[$eventName])"
        if ($eventDeliveries[$eventName] -eq 0) { $caseFailures.Add("no delivery for $eventName") }
    }
    if ($Iterations -ge 4 -and $stats.interrupted -eq 0) {
        $caseFailures.Add('no verified interrupted child exit at the requested run length')
    }
    if ($Iterations -ge 4) {
        foreach ($scenario in $scenarios) {
            foreach ($eventName in $events) {
                if (-not $interruptedPairs.ContainsKey("$scenario/$eventName")) {
                    $caseFailures.Add("no validated interruption for $scenario/$eventName")
                }
            }
        }
    }
    if ($caseFailures.Count -ne 0) {
        $examples = ($caseFailures | Select-Object -First 8) -join "`n"
        throw "$($caseFailures.Count) campaign failures`n$examples"
    }
} finally {
    [Environment]::CurrentDirectory = $previousDirectory
    Pop-Location
    Assert-PlainDirectory $scratch
    if (Test-Path -LiteralPath $image) {
        if ((Get-DiskImage -ImagePath $image).Attached) {
            if ($null -eq $diskNumber) { throw "cannot verify mounted image for dismount: $image" }
            if ($volumeId) { Assert-ImageVolume } else { Get-ImageDisk | Out-Null }
            Dismount-DiskImage -ImagePath $image | Out-Null
        }
        if ((Get-DiskImage -ImagePath $image).Attached) { throw "image still attached: $image" }
        Remove-Item -LiteralPath $image
    }
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
