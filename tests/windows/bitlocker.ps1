# disposable bitlocker volume checks: every protection state the json document names, on a virtual
# disk made here. run only in the isolated windows vm as administrator.
param(
    [Parameter(Mandatory)] [string]$Binary,
    [Parameter(Mandatory)] [string]$ScratchRoot
)

$ErrorActionPreference = 'Stop'
$Binary = (Resolve-Path -LiteralPath $Binary).ProviderPath
$sudo = Join-Path $env:SystemRoot 'System32\sudo.exe'
if (-not (Test-Path -LiteralPath $sudo -PathType Leaf)) { throw 'native windows sudo is unavailable' }
if (-not (Get-Command -Name Enable-BitLocker -ErrorAction SilentlyContinue)) {
    Write-Output 'bitlocker is not available in this windows edition: skipped'
    exit 0
}
$ScratchRoot = (Resolve-Path -LiteralPath $ScratchRoot).ProviderPath
$scratch = Join-Path $ScratchRoot ('sudo-mudo-bitlocker-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $scratch | Out-Null
$image = Join-Path $scratch 'volume.vhdx'
$sizeMiB = 2048

function Get-Protection([string]$File) {
    $text = & $sudo $Binary apt opt gop stop remove -n --json $File 2>$null
    $document = ($text -join "`n") | ConvertFrom-Json
    return [string]$document.targets[0].facts.protection
}

function Wait-Status([string]$Mount, [string[]]$Wanted) {
    $deadline = (Get-Date).AddMinutes(5)
    $retried = $false
    while ((Get-Date) -lt $deadline) {
        try {
            $status = [string](Get-BitLockerVolume -MountPoint $Mount).VolumeStatus
        } catch {
            # the last protector can disappear during the query. require a fresh
            # successful read of the final state even when that happens.
            $message = "$($_.Exception.Message) $($_.ErrorDetails.Message)"
            if ($Wanted -notcontains 'FullyDecrypted' -or
                ($_.Exception.HResult -ne 0x80310008 -and $message -notmatch '\b0x80310008\b')) { throw }
            if (-not $retried) {
                Write-Host 'Get-BitLockerVolume returned 0x80310008 during decryption, checking again'
                $retried = $true
            }
            Start-Sleep -Seconds 1
            continue
        }
        if ($Wanted -contains $status) { return $status }
        Start-Sleep -Seconds 1
    }
    throw "the volume did not reach $($Wanted -join ' or ')"
}

function Assert-Protection([string]$File, [string]$Expected) {
    $actual = Get-Protection $File
    Write-Output "protection: $actual"
    if ($actual -ne $Expected) { throw "expected $Expected, got $actual" }
}

try {
    $commands = Join-Path $scratch 'diskpart.txt'
    @("create vdisk file=`"$image`" maximum=$sizeMiB type=expandable", 'exit') |
        Set-Content -LiteralPath $commands -Encoding Ascii
    & diskpart.exe /s $commands | Out-Null
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $image -PathType Leaf)) {
        throw "diskpart create failed: $LASTEXITCODE"
    }
    Mount-DiskImage -ImagePath $image -ErrorAction Stop | Out-Null
    $disks = @(Get-DiskImage -ImagePath $image | Get-Disk)
    if ($disks.Count -ne 1 -or $disks[0].BusType -ne 'File Backed Virtual' -or
        $disks[0].PartitionStyle -ne 'RAW') { throw 'unexpected image disk identity' }
    $disks[0] | Initialize-Disk -PartitionStyle GPT -PassThru | Out-Null
    $partition = New-Partition -DiskNumber $disks[0].Number -UseMaximumSize -AssignDriveLetter
    if (-not $partition.DriveLetter) { throw 'no drive letter assigned' }
    $partition | Format-Volume -FileSystem NTFS -NewFileSystemLabel 'SMBITLOCKER' -Confirm:$false | Out-Null
    $mount = "$($partition.DriveLetter):"
    $file = Join-Path "$mount\" 'secret.txt'
    [System.IO.File]::WriteAllText($file, 'disposable bitlocker sentinel')
    # a fixture password for a volume that exists only in this disposable vm.
    $password = ConvertTo-SecureString 'disposable-vm-only-1' -AsPlainText -Force

    Assert-Protection $file 'bitlocker_off'

    Enable-BitLocker -MountPoint $mount -PasswordProtector -Password $password -UsedSpaceOnly `
        -SkipHardwareTest | Out-Null
    Wait-Status $mount 'FullyEncrypted' | Out-Null
    Assert-Protection $file 'bitlocker_used_space_only'

    # suspend-bitlocker takes a reboot count only for the system drive; manage-bde suspends a data
    # volume until it is resumed.
    & manage-bde.exe -protectors -disable $mount | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "manage-bde could not suspend: $LASTEXITCODE" }
    Assert-Protection $file 'bitlocker_suspended'
    & manage-bde.exe -protectors -enable $mount | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "manage-bde could not resume: $LASTEXITCODE" }
    Assert-Protection $file 'bitlocker_used_space_only'

    # request decryption separately so a status query never repeats the command.
    $current = Get-Partition -DriveLetter $partition.DriveLetter
    if ($current.DiskNumber -ne $disks[0].Number -or
        $current.PartitionNumber -ne $partition.PartitionNumber) {
        throw 'the test volume changed before decryption'
    }
    Write-Output 'requesting decryption of the test image'
    & manage-bde.exe -off $mount | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "manage-bde could not start decryption: $LASTEXITCODE" }
    Write-Output 'waiting for FullyDecrypted'
    Wait-Status $mount 'FullyDecrypted' | Out-Null
    Assert-Protection $file 'bitlocker_off'

    # a whole-volume encryption, paused at once to catch it while it converts.
    Enable-BitLocker -MountPoint $mount -PasswordProtector -Password $password -SkipHardwareTest |
        Out-Null
    & manage-bde.exe -pause $mount | Out-Null
    $status = [string](Get-BitLockerVolume -MountPoint $mount).VolumeStatus
    Write-Output "status after the pause: $status"
    if ($status -ne 'FullyEncrypted') {
        Assert-Protection $file 'bitlocker_converting'
        & manage-bde.exe -resume $mount | Out-Null
    } else {
        Write-Output 'the encryption finished before the pause: converting not checked'
    }
    $global:LASTEXITCODE = 0
    Wait-Status $mount 'FullyEncrypted' | Out-Null
    Assert-Protection $file 'bitlocker_on'
    Write-Output 'bitlocker states: ok'
} finally {
    Dismount-DiskImage -ImagePath $image -ErrorAction SilentlyContinue | Out-Null
    Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
