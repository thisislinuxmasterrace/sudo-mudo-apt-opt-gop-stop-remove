# guarantees and limits

`sudo mudo apt opt gop stop remove` tries to overwrite a file's contents and remove its name. the [preview](usage.md#reading-the-screen) tells you where old data may survive and which copies mudo could check. even a successful erase cannot prove that the file is unrecoverable.

## by kind of storage

an overwrite helps only if the new bytes land where the old ones are. both the filesystem and the drive decide where a write goes.

- **rotational** means the disk has spinning platters. mudo says `reported rotational` because a usb adapter or a virtual machine can give the wrong answer.
- a filesystem **writes in place** when it writes the new bytes to the same blocks that held the old ones. ext4 and xfs usually do this for unshared file data.
- with **copy-on-write**, the filesystem writes changes to new blocks. the old blocks can keep their contents until something reuses them. **log-structured** filesystems such as f2fs, nilfs2 and ubifs can leave old blocks behind too.
- a **reflink** is a copy that [shares blocks](#copies-of-known-kinds) with the original. even on xfs, overwriting shared blocks triggers copy-on-write. the other file keeps the old bytes.
- an **ssd** (and any flash drive) remaps writes inside the drive to spread wear. the system asks for a block and the drive picks where to put it, so the old physical block can survive even under an in-place filesystem.
- **trim** tells an ssd which blocks are no longer used (`fstrim`, `Optimize-Volume -ReTrim`), so the drive may discard them. it is not an erase and proves nothing.

| storage | what can survive |
| --- | --- |
| hard disk with an in-place filesystem | journals, caches, remapped blocks and other copies |
| ssd, nvme, usb flash, sd card | old physical blocks hidden by wear leveling and remapping |
| copy-on-write: apfs, btrfs, zfs, refs, bcachefs | old blocks, and blocks still shared with clones of the file |
| snapshots and backups | earlier versions outside the file being overwritten |
| network or remote storage | server-side copies and snapshots |
| cloud placeholders and sync services | the provider's copy, its versions and its trash |

the [verdict line](#the-verdict-line) of the card names what applies to each target:

- copy-on-write, network, fuse and unknown filesystems are named on it.
- overlay, f2fs, nilfs2 and ubifs count as copy-on-write or log-structured. on overlay the lower layer's copy is never overwritten; lower-layer directories are covered in [safety](safety.md#paths-and-symlinks).
- tmpfs and ramfs live in memory: there are no disk blocks, but old pages may sit in swap.
- a symlink is removed as a link, and what it points to is not looked at.
- an ssd is named only when the system reports the device as flash. a verdict that names none does not establish safe media.

a file erase continues on any of these; the card only warns. [free-space wiping](free-space.md) refuses memory, network, fuse and unknown filesystems, and its card judges the fill by the same levels.

**snapshots** preserve a volume or subvolume as it was at a particular time. overwriting a file cannot change a version already in a snapshot. examples include windows shadow copies, btrfs and zfs snapshots and local snapshots on macos. [Time Machine backups](https://support.apple.com/guide/mac-help/mh11422/mac) can also keep earlier versions on a separate disk.

### cloud placeholders

a cloud placeholder represents a file that a cloud provider manages. it may have a local copy. examples include icloud with "optimize storage" or onedrive files on demand. mudo reads the file's attributes without opening its contents.

- on macos such a file has no local data (apple calls it dataless), so only its name is removed. downloads are turned off while it is opened, so nothing is downloaded; when they cannot be turned off, the file is kept with an error.
- on windows a file that onedrive or another provider manages is refused, downloaded or not; the tool asks windows to show it cloud files as what they are, which windows may otherwise hide from a program. if windows cannot show these attributes, mudo stops before erasing files. `check` and dry runs flag the incomplete check. the card and `check` use the offline and recall flags. a downloaded onedrive file may have neither flag and still be refused at erase time. to remove the online file too, check the service, its recycle bin and version history. to keep it online, [remove only the download](usage.md#cloud-copies). a plain file marked offline or recall on access (fetched when opened), with no provider behind it, is overwritten, and opening it may download it first.
- deleting a name can [delete the file on other devices](https://support.apple.com/en-ca/guide/icloud/mm3b7fcd0c10/icloud) too. a provider may still keep deleted files and earlier versions. a missing flag does not prove the data is local.

### what one pass does

ordinary deletion removes a name. for a regular file with local data, mudo first writes one pass of random data and asks the filesystem to flush those bytes to the drive. the drive can still keep the old physical blocks.

more passes would not solve these limits: they reach nothing that one pass misses, so there is no pass count.

- on linux, holes in sparse files hold no data on disk, so they are skipped. when the filesystem cannot report where the data is, the whole file is overwritten.
- sizes on the card are logical file sizes, not the space a file takes on disk.

## the verdict line

<a id="assessments"></a>

the verdict is the one line on the card that says whether overwriting this target on this storage writes over its old blocks. it describes the storage, not the result of the erase: none of its levels says the data is gone. the glyph at its start tells you how to read it:

| glyph | example | meaning | what to do | json `level` |
| --- | --- | --- | --- | --- |
| `·` | `overwrite writes in place: reported rotational, ext4` | the filesystem writes the current blocks in place, on a disk that reports itself rotational. the best level, and only a neutral fact | for earlier versions of the file, erase the free space of the volume | `in_place` |
| `!` | `overwrite may miss old blocks: ssd (nvme0n1), ext4` | the new bytes may land somewhere else, so old blocks may survive | if you keep the device, check other copies. neither overwriting a file nor trim proves its old flash cells are clear | `may_miss` |
| `!` | `overwrite will not reach old blocks: btrfs is copy-on-write` | the new bytes go somewhere else. the old blocks can survive | check snapshots and other copies. [filling free space](free-space.md#limits) cannot reach blocks they still use | `will_not_reach` |
| `?` | `cannot tell if overwrite reaches old blocks: / does not report its disk type` | the tool cannot tell how the storage writes | find out what the disk or the server is (the details print the command), then read this table again | `unknown` |
| `·` | `removes the link only; real is not touched` | a symlink: only the link goes, no data is written | name the file itself if you meant to erase it | `link_only` |
| `·` | `no local data. removing the name may delete the file online` | every selected file has no local data and the walk has no gaps | to keep the original online, [remove only the download](usage.md#cloud-copies) in the sync client | `name_only` |

`in_place` is not a promise either. the disk only reports itself rotational, and shingled (smr) disks, raid arrays and network block storage (san, iscsi) report rotational too. such a target always lists earlier versions in free space as not checked (`earlier_versions_in_free_space`), because an editor or a save may have written older copies to other blocks before. on macos and windows a file never gets `in_place`: what those systems report about the disk does not prove it rotates, so the best verdict an overwritten file can get there is `?`.

an ending such as `(luks encrypts them)` names the encryption in use now. it cannot tell you whether [earlier copies](keeping-secrets.md) were ever stored without encryption.

the right step depends on the reason (an overlay's lower layer, a network server, a data journal or swap each have their own). `?` at the question or `-v` adds the [details](usage.md#details), which name what can reach the old blocks for this target: the drive's own erase, trim, a [free-space](free-space.md) erase of the volume, or the command that shows what the disk reports. the tool prints these commands and never runs them.

each reason has a json cause code in `verdict.causes`. when several apply, the one listed first in this table decides the line and the level:

| reason on the card | json cause | level |
| --- | --- | --- |
| the whole line `removes the link only; <target> is not touched` | `link` | `link_only` |
| the whole line `no local data. removing the name may delete the file online` | `placeholder` | `name_only` |
| `<fs> keeps them for other files` | `shared_blocks` | `will_not_reach` |
| `<fs> is copy-on-write`, `<fs> is log-structured` | `copy_on_write` | `will_not_reach` |
| `overlay copies the file up; the lower layer is never written` | `overlay` | `will_not_reach` |
| `<fs> compresses this file` (or `these files`, `2 of these files`) | `compression` | `will_not_reach` |
| `<fs> is read-only` | `read_only` | `will_not_reach` |
| `<fs> is a network filesystem; the server writes`, or `a windows drive seen through wsl; run mudo on windows for its facts` (`/mnt/c` and the like, filesystem `drvfs`) | `network` | `unknown` |
| `<drive> is a remote drive; the server writes` | `remote_drive` | `unknown` |
| `<fs> is fuse or unrecognized` | `fuse_or_unknown` | `unknown` |
| `the filesystem type could not be read` | `fs_unreadable` | `unknown` |
| `ssd (<disk>), <fs>` | `flash` | `may_miss` |
| `<fs> lives in ram; old pages may be in swap` (the line starts `overwrite may miss old copies`) | `memory` | `may_miss` |
| `<fs> journals file data (data=journal)` | `data_journal` | `may_miss` |
| `could not check for shared blocks on <fs>` | `shared_blocks_unknown` | `unknown` |
| `<mount> does not report its disk type` | `medium_unknown` | `unknown` |
| `lvm volume; its snapshots are not checked` | `lvm` | `unknown` |
| `a device-mapper or loop layer sits under <fs>`, `the device layers under <fs> could not be read` | `device_layer` | `unknown` |
| `the journal mode of <fs> could not be read` | `journal_unknown` | `unknown` |
| `reported rotational, <fs>` | `rotational` | `in_place` |

### the verdict and the result

the verdict and the result of the erase are separate. a [`--log`](reference.md#log-format) entry says what was done to one object: `result: erased` and `overwritten: true` mean that every byte was written through the filesystem and the name removed, not that every old copy disappeared or that the old blocks were reached.

the verdict is per command-line target, the same in the [`--json` output](reference.md#json-document) and in the log's `target` record. when the walk did not see every entry of a target (skipped, excluded, refused or unreadable entries), the json reports `coverage.complete: false`. device and free-space runs have simpler targets.

### what the tool found out

before it renames or deletes anything, the tool reads facts about each target's disk and filesystem. they are advice: they never authorize an erase or replace the identity checks in [safety](safety.md).

- linux counts `queue/rotational` 0 as flash. a 1 is only "reported rotational", and on usb, removable or virtual disks it leaves the medium unknown, because a usb bridge or a hypervisor can make the value up. mixed or incomplete btrfs disk reports leave the medium unknown.
- macos counts a disk that diskutil reports as solid state as flash; windows counts an nvme bus on every disk of the volume. other answers leave the medium unknown and never mean a spinning disk.
- filesystem names are queried where supported. failures leave facts unknown.
- linux compression facts come from mount options, not individual files. missing options do not prove compression is off.
- when the system marks a file as compressed (macos `UF_COMPRESSED`, windows `FILE_ATTRIBUTE_COMPRESSED`), the tool counts it as compressed. an unset flag does not prove that an overwrite reaches old blocks. on windows directories the flag describes the default for newly created files.
- linux detects dm-crypt, ecryptfs and supported fscrypt metadata, without reading file contents. a file in an ecryptfs mount is judged by the filesystem below it, where its encrypted copy is written. these facts do not prove that keys or backups are gone, and `encryption: none_detected` does not prove plaintext; self-encrypting drives and some underlying storage are not detected. `encryption` stays `not_checked` on other platforms; macos and windows report volume protection (filevault, bitlocker) under `facts.protection`.
- if windows marks regular files as encrypted with EFS, mudo shows just the count for each target in the [details](usage.md#details) with `-v` or `?`. it reports BitLocker protection for the volume separately.
- a snapshot count covers a volume on apfs or windows, a btrfs subvolume or a zfs dataset. it cannot tell you whether the snapshot holds this file. mudo skips the macos lookup on known non-apfs volumes. an unreadable or malformed listing leaves the count unknown.
- git counts as a copy only when it tracks the path, holds it only in the index or has it in its history, as git last saw it: remote branches are known as of the last fetch, other clones and forks never. a shallow clone, a git that runs out of its five seconds, a repository too large for the bounded path count, and a work tree git cannot answer for (git missing, a repository of another user) count as checks that gave no answer (`could_not_check` in json).
- sync folders are known by the names their clients use today, which change.

see the [reference](reference.md#json-document) for every field.

## copies of known kinds

copies of known kinds are other places the same data may still exist, which the tool knows how to look for: git, editor backups next to the file, sync folders, cloud placeholders, blocks shared with another file, snapshots, trash entries and thumbnails. finding a copy never adds it to the erase. a copy already inside a selected tree can be erased with that tree. finding none does not prove there are no other copies.

the card before an erase names the copies it found next to each target, with up to one suggestion per kind. `-v` and `?` give the individual paths and commands.

| kind | what the card says | the question says `anyway` |
| --- | --- | --- |
| git | tracked, in the history, on a fetched remote branch, or only staged in the index; a tree counts its files; a repository erased with the tree says so and is not a copy | yes, unless erased with the tree |
| editor backup | the non-empty backup, swap and auto-save files next to a named file (`name~`, `.name.swp`, ...), with a command when it can represent each name safely | yes |
| sync | the provider whose folder holds the target (dropbox, onedrive, icloud drive, syncthing, ...) | yes |
| cloud | placeholders with no local data (macos), cloud placeholders that are refused, or files offline or recalled on access (windows) | yes |
| shared blocks | linux on xfs and ocfs2 reports shared blocks, for example after `cp --reflink`. mudo cannot name the other file or tell you which bytes match. check copies and backups separately. the other file can be in the same erase | yes |
| snapshots | the btrfs subvolume, zfs dataset, apfs volume or windows drive count | no |
| [trash entry](check.md#linux-trash-and-thumbnails) | linux found a file or directory in the trash with this original path. the date comes from its trash record | yes |
| [thumbnail](check.md#linux-trash-and-thumbnails) | linux found a cached preview for this path. the file at the path may have changed since then | yes |
| inside a trash folder | only in the details and json | no |

the verdict, snapshots and checks that gave no answer never make the question say `anyway`: on macos and windows almost every run would.

[`check`](check.md) reports the same copies and erases nothing. the kinds in its `--fail-on` decide exit code 5 by the same rule as `anyway`; snapshots count only when `snapshots` is named.

`not checked:` names two to four places per run, in this order:

1. checks that gave no answer.
2. entries the walk left out (excluded, unreadable, on other filesystems).
3. what a finding implies: other clones and forks of a repository, other devices of a sync account, earlier versions in free space when the overwrite may reach the current blocks.
4. backup tools and swap, the trash or the recycle bin.

the details list every one, and the places no run ever looks at: renames and unreachable objects in git, editor history elsewhere, application caches and thumbnails outside the [linux search](check.md#linux-trash-and-thumbnails), desktop search indexes, sudo's log and shell history (the names you typed: see [file names in logs and shell history](usage.md#file-names-in-logs-and-shell-history) for a way to keep a name off the command line), attachments in mail and chat, the filesystem journal, the page cache and hibernation.

for example, [VS Code local history](https://code.visualstudio.com/updates/v1_66#_local-history) can keep the full contents of a file each time you save it. for local files, check `User/History` in the editor's user data folder.

## what `--read-back` proves

`--read-back` reads each file back after its synced pass and compares it with the new bytes. a match proves only that the filesystem returned those bytes at that moment, possibly from a cache: linux asks the kernel to drop the file's cached pages first, but macos and windows most likely return the bytes the overwrite left in the cache (`cache_dropped: false` in the json), so there a match shows little more than that the writes were accepted. it does not inspect remapped blocks, snapshots or backups, and it is not the verification step of a sanitization standard. a log is not an erasure certificate either.

- with `--read-back`, the bytes come from a random seed per file, held in memory and never written anywhere, so they can be produced again for the comparison without keeping a copy. the generator that expands the seed is not cryptographic, and does not need to be: the bytes only have to differ from the old contents, not stay secret.
- a sparse file is read back over its whole logical length, holes included.
- linux asks the kernel to drop the file from its cache before reading (`posix_fadvise(DONTNEED)`). the kernel can ignore this request. macos and windows make no such request.
- a mismatch (`read-back found different bytes`) keeps the file with its new contents. the run continues with other paths and returns exit code 4.
- on unix mudo tries to restore temporary owner permissions and the original name. if either step fails, check the error for changed permissions or a hidden name. the [log](reference.md#log-format) can help locate the file after an interruption.
- it is refused for devices (exit code 1), is an argument error with `free-space` (exit code 2), and is ignored in a dry run. the old name `--verify` is a [removed option](reference.md#removed-options).

## other limits

- renaming a file before deletion can leave its original name on disk. for example, the [ntfs change journal](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ns-winioctl-usn_record_v2) can record both names.
- ntfs can store an entire small file in its [master file table](https://learn.microsoft.com/en-us/windows/win32/fileio/master-file-table) entry. filling free space can miss old master file table entries.
- **ntfs streams:** an ntfs file can carry named data streams (alternate data streams) besides its main contents. they are opened and checked before writing, overwritten and optionally read back before the file is deleted. a locked or changed stream keeps the file with an error. directories with named streams are refused. concurrent stream changes are not atomic with deletion. preview and log sizes count the default stream only.
- **compression:** rewritten data may occupy new clusters, leaving old ones behind.
- **interrupts:** a file may be partly overwritten. a second signal or an abrupt stop can leave it under its hidden name. see [interrupts](usage.md#interrupts).
- **hard links:** names share data. unix refuses external or unproven links under root unless explicitly overridden; proven internal links are removed before overwriting the last name. see [safety](safety.md#hard-links).
- **read-only parent:** contents may be erased even when their directory cannot be removed.
- **logs:** record paths, not contents. unix logs use mode 0600 and remain after erasure.
- **sudoers:** a passwordless sudo rule is safe only for `check`, written out in full and only for a binary that root owns; a rule for all of `mudo`, or for a binary your user can write, gives away much more. see [running check without a password](check.md#running-check-without-a-password).
- **depth:** recursive walks stop at the [depth limit](reference.md#depth-limit) and keep deeper entries.

## before selling or giving away a device

follow the [steps for your device](giving-away.md). deleting files or filling free space can leave old data behind. the drive's own erase procedure can reach spare and remapped blocks, depending on the model. check which drive you selected first. the operation can erase every partition, including the operating system.

if you [encrypted the data before its first write](keeping-secrets.md), cryptographic erase may be an option. it requires destroying every usable copy of the relevant keys, including backups. it cannot protect earlier plaintext copies.

[linux device mode](devices.md) overwrites only the disk or partition you name. it is experimental and refuses ssds by default. mudo can suggest a drive's own erase commands but never runs them.

## when to use another tool

| goal | tool and limits |
| --- | --- |
| keep the option to undo | use [trash-cli](https://github.com/andreafrancia/trash-cli) or [rip2](https://github.com/MilesCranmer/rip2) to keep a recoverable copy. mudo has no undo |
| overwrite one file on a spinning disk | [GNU shred](https://man7.org/linux/man-pages/man1/shred.1.html) and [uutils shred](https://uutils.org/coreutils/docs/utils/shred.html) also depend on the filesystem and drive writing in place |
| overwrite a whole spinning disk | use [nwipe](https://github.com/martijnvanbrummelen/nwipe). boot [ShredOS](https://github.com/PartialVolume/shredos.x86_64) to run it on the system disk. remapped blocks can survive |
| overwrite free space on windows | [`cipher /w`](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/cipher) covers the whole volume that contains the directory you specify. the [same limits](free-space.md#limits) apply on flash storage |
| clear application caches and logs | [BleachBit](https://www.bleachbit.org/) knows where supported applications store them |
| remove a secret from git | revoke the token or change the password first. [gitleaks](https://github.com/gitleaks/gitleaks) looks for secrets. [git-filter-repo](https://github.com/newren/git-filter-repo) rewrites history. other clones and forks can keep the secret |

## what is not verified

the tests run in ci on linux, macos and windows, and some also in virtual machines. these parts have not been verified:

- **windows:** checked in hosted ci and in an isolated windows 11 virtual machine: locked files, read-back and logging, reparse points, cancellation, disposable fat32 volumes, the placeholders of a sync root registered for the test (not a real onedrive account) and the bitlocker states of a disposable virtual disk. the locked-file runs through native sudo happen only in the virtual machine, because hosted runners have no native sudo; they include the rename and delete through the open handle while another program holds the file. deletion at reboot was seen to remove a test file after a reboot, but the complete interactive reboot fallback is unverified. none of this is a hardware test.
- **block devices:** real device erasure is unverified.
- **antivirus and cloud providers:** how they react is unverified.
- **windows storage:** refs, compressed ntfs, the identity of the log file, and volume mount points are unverified.
- **macos:** bind mounts and failures of the mount query are unverified on hardware.
- **bsd:** unverified.
- **real terminals:** progress display and read-back throughput are unverified.

## sources

[NIST SP 800-88 Rev. 2](https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-88r2.pdf#page=17) and its [FAQ](https://csrc.nist.gov/files/pubs/sp/800/88/r2/final/docs/sp800-88r2-faq.pdf#page=3) describe three methods of media sanitization. overwriting one file with mudo does not meet the requirements for any of them. mudo issues no certificate.

- **clear** protects against simple recovery through the usual device interface. overwriting every block the system can address on a magnetic hard disk can qualify.
- **purge** aims to prevent recovery even in a specialist lab while allowing reuse. a suitable drive sanitize command or cryptographic erase can qualify if the device and procedure meet the requirements.
- **destroy** also makes recovery in a specialist lab infeasible and leaves the medium unusable.

[Reardon, Basin and Čapkun, 2013](https://www.syssec.ethz.ch/publications/2013-05-19-sok-secure-data-deletion-20-500-11850-70466/) explain why deletion depends on which layer of storage a tool can reach. [Wei and colleagues, FAST '11](https://www.usenix.org/legacy/events/fast11/tech/full_papers/Wei.pdf) recovered data after individual file overwrites on the ssds they tested.

the macos [`diskutil` manual](https://manp.gs/mac/8/diskutil#secureErase) warns that `secureErase` can miss spare blocks and data in device caches. the [FreeBSD `rm` manual](https://man.freebsd.org/cgi/man.cgi?query=rm&sektion=1) says `-P` has had no effect since FreeBSD 13.
