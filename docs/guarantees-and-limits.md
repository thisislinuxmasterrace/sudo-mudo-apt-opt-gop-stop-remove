# guarantees and limits

`sudo mudo apt opt gop stop remove` writes through the filesystem. it cannot reach every place that may hold old data, and it never certifies that a file is unrecoverable.

## by kind of storage

| storage | what can survive |
| --- | --- |
| hard disk with an in-place filesystem | journals, caches, remapped blocks and other copies |
| ssd, nvme, usb flash, sd card | old physical blocks hidden by wear leveling and remapping |
| copy-on-write: apfs, btrfs, zfs, refs, bcachefs | old blocks and shared clusters |
| snapshots and backups | earlier versions outside the file being overwritten |
| network or remote storage | server-side copies and snapshots |
| cloud placeholders and sync services | the provider's copy, its versions and its trash |

the verdict of the card names copy-on-write, network, fuse and unknown filesystems (see [assessments](#assessments)). overlay, f2fs, nilfs2 and ubifs count as copy-on-write or log-structured (on overlay the lower layer's copy is never overwritten; lower-layer directories are covered in [safety](safety.md#paths-and-symlinks)). tmpfs and ramfs are memory: old pages may sit in swap. a symlink is removed as a link, and what it points to is not looked at. an ssd is named only when the system reports the device as flash; a verdict that names none does not establish safe media. a file erase continues; [free-space wiping](free-space.md) refuses memory, network, fuse and unknown filesystems, and its card judges the fill by the same levels.

cloud placeholders are read from metadata without reading the file's data, with one warning per run. on macos a dataless file has no local data: only its name is removed. downloads are turned off while it is opened, so nothing is downloaded; when they cannot be turned off, the file is kept with an error. on windows a file marked offline or recall on access is overwritten, and opening it may download it first; cloud-provider files are reparse points and stay refused. the provider keeps its copy either way. a missing flag does not prove the data is local.

every erase writes one pass of random data and syncs it. syncing does not make the drive overwrite its old physical blocks. on linux, sparse-file holes are skipped; unsupported range queries fall back to a whole-file overwrite. the byte estimate uses logical file sizes.

more passes would not solve these limits: they reach nothing that one pass misses, so there is no pass count.

linux can report fscrypt from metadata without reading contents, alongside an underlying dm-crypt layer. these facts do not prove that keys or backups are gone. macos `UF_COMPRESSED` and windows `FILE_ATTRIBUTE_COMPRESSED` are positive compression clues; an unset flag does not prove that an overwrite reaches old blocks. on windows directories the flag describes the default for newly created files.

## assessments

file runs report an operation result and a separate assessment. a `--log` entry says what was done to one object: `result: erased` and `overwritten: true` mean that every byte was written through the filesystem and the name removed, not that every old copy disappeared or that the old blocks were reached.

the assessment is per command-line target, the same in the `--json` document and in the log's `target` record, from the storage the target lives on: `in_place`, `may_miss`, `will_not_reach`, `unknown`, `link_only` or `name_only`. none of them is positive. `in_place` only means that the filesystem writes the current blocks in place on a disk that reports itself rotational; such a target always lists `earlier_versions_in_free_space` under `not_checked`, and smr disks, raid, san and iscsi report rotational too. skipped, excluded, refused or unreadable entries make `coverage.complete` false.

facts are advisory, collected before rename or deletion. they never authorize an erase or replace identity checks:

- linux counts `queue/rotational` 0 as flash; a 1 is only "reported rotational", and on usb, removable or virtual disks it leaves the medium unknown, because a bridge or hypervisor can make the value up.
- macos counts a disk that diskutil reports as solid state as flash; windows counts an nvme bus on every disk of the volume. other answers leave the medium unknown and never mean a spinning disk.
- filesystem names are queried where supported. failures leave facts unknown.
- linux compression facts come from mount options, not individual files. missing options do not prove compression is off.
- linux detects dm-crypt, ecryptfs and supported fscrypt metadata. `none_detected` does not prove plaintext; self-encrypting drives and some underlying storage are not detected. `encryption` stays `not_checked` on other platforms; macos and windows report volume protection under `facts.volume`.
- per-object snapshots remain unknown. macos and windows report the volume's local snapshot or shadow copy count, and filevault or bitlocker state; linux reports the direct snapshots of a btrfs subvolume and the snapshots of a zfs dataset. a count of 0 or protection that is off proves nothing about other copies or plaintext.
- nearby git work trees, known sync/trash folders and editor backups are listed as possible copies, never erased. `none_found` is not a backup search.
- in the json document, git is a copy only when it tracks the path, holds it only in the index or has it in its history, as git last saw it: remote branches are known as of the last fetch, other clones and forks never. a shallow clone, a git that runs out of its five seconds, a repository too large for the bounded path count and a work tree git cannot answer for (git missing, a repository of another user) are listed under `could_not_check`. sync folders are known by the names their clients use today, which change.

see [reference](reference.md#json-document) for fields. device and free-space runs have simpler targets.

## copies of known kinds

the card before an erase names the copies it found next to each target, one action each; `-v` and `?` give every copy and every command. a copy is a hint, never erased, and finding none is not a backup search.

| kind | what the card says | the question says `anyway` |
| --- | --- | --- |
| git | tracked, in the history, on a fetched remote branch, or only staged in the index; a tree counts its files; a repository erased with the tree says so and is not a copy | yes, unless erased with the tree |
| editor backup | the non-empty backup, swap and auto-save files next to a named file, with the command that erases them too | yes |
| sync | the provider whose folder holds the target | yes |
| cloud | placeholders with no local data (macos), or files offline or recalled on access (windows) | yes |
| snapshots | the btrfs subvolume, zfs dataset, apfs volume or windows drive count | no |
| trash | only in the details: the target is inside a trash folder | no |

the verdict, snapshots and checks that gave no answer never make the question say `anyway`: on macos and windows almost every run would.

[`check`](check.md) reports the same copies and erases nothing. the kinds in its `--fail-on` decide exit code 5 by the same rule as `anyway`; snapshots count only when `snapshots` is named.

`not checked:` names two to four places per run, in this order: checks that gave no answer, entries the walk left out (excluded, unreadable, on other filesystems), what a finding implies (other clones and forks of a repository, other devices of a sync account, earlier versions in free space when the overwrite may reach the current blocks), then backup tools and swap, the trash or the recycle bin. the details list every one, and the places no run ever looks at: renames, reflogs and stashes in git, editor history elsewhere, application caches and thumbnails, shell history, attachments in mail and chat, the filesystem journal, the page cache and hibernation.

## what `--read-back` proves

`--read-back` reads the file after its synced pass and compares it with the new bytes. a match proves only that the filesystem returned those bytes at that moment, possibly from a cache. it does not inspect remapped blocks, snapshots or backups, and it is not the verification step of a sanitization standard. a log is not an erasure certificate either.

the bytes come from a per-file random seed held in memory; the generator is not cryptographic. a sparse-file read-back reads the whole logical length, including holes. linux requests a cache drop with `posix_fadvise(DONTNEED)`; macos does not drop the cache.

a mismatch (`read-back found different bytes`) keeps the file under its name and returns exit 4; other paths continue. the read-back adds the owner's read permission, which a kept file retains. it is refused for devices (exit 1), is an argument error with `free-space` (exit 2), and is ignored in a dry run. it was called `--verify` before 0.4; that name now stops with exit code 2 and `help: --read-back`.

## other limits

- **ntfs streams:** named file data streams are opened and checked before writing, overwritten and optionally verified before file deletion. a locked or changed stream keeps the file with an error. directories with named streams are refused. concurrent stream changes are not atomic with deletion. preview and log sizes count the default stream only. versions before 0.2.0 overwrote only the default stream.
- **compression:** rewritten data may occupy new clusters, leaving old ones behind.
- **interrupts:** a file may be partly overwritten. a second signal or abrupt stop can leave its hidden name. see [interrupts](usage.md#interrupts).
- **hard links:** names share data. unix refuses external or unproven links under root unless explicitly overridden; proven internal links are removed before overwriting the last name. see [safety](safety.md#hard-links).
- **read-only parent:** contents may be erased even when their directory cannot be removed.
- **logs:** record paths, not contents. unix logs use mode 0600 and remain after erasure.
- **sudoers:** a NOPASSWD rule is safe only for `check`, written out in full (`/usr/local/bin/mudo apt opt gop stop remove check *`), and only for a binary that root owns. `check` refuses every option that erases, a mode word run together with more words in one argument (which such a rule would let through) and a `--files-from` file, but even then it reads as root paths the user cannot see. a rule for all of `mudo` lets any process of that user erase anything with `-y`, and a rule for a binary the user can write gives root to every process of that user. see [check](check.md#pre-commit).

## before selling or giving away a device

deleting files or filling free space is not a whole-device sanitization method. consider encryption enabled before sensitive data was written, or the drive's own erase procedure. cryptographic erasure requires removing every usable key copy.

the drive's own erase works on the whole disk and destroys everything on it, the system disk included. check the device name first; `sudo mudo apt opt gop stop remove` never runs these commands:

- nvme: `nvme sanitize /dev/<disk> --sanact=2` or `nvme format /dev/<disk> --ses=1`.
- sata ssd: `hdparm --user-master u --security-set-pass <password> /dev/<disk>`, then `hdparm --user-master u --security-erase <password> /dev/<disk>`. an interrupted run or a frozen drive can leave it password-locked.
- luks volume: `cryptsetup luksErase /dev/<device>` removes every key slot. the volume stays readable to anyone with a header or key backup.
- usb sticks and sd cards have no such commands.

[linux device mode](devices.md) overwrites the named disk or partition, not space outside it. it is experimental, refuses ssds by default and does not use drive-level erase commands; its card names the ones the drive's facts point to, with read-only commands to check support.

## what is not verified

windows checks cover hosted ci and an isolated windows 11 vm: locks, verification/logging, reparse points, cancellation and disposable fat32 volumes. hosted runners lack native sudo, so the cli lock scenarios run in the vm (`tests/windows/vm/run.sh`), including the rename and delete through the open handle while another program holds the file. a reboot-deletion sentinel disappeared after reboot; the complete interactive reboot fallback remains unverified. these are not hardware tests.

still unverified: real block-device erasure; antivirus/cloud-provider behavior; refs and compressed ntfs; windows log identity and volume mount points; macos bind mounts and mount-query failures on hardware; bsd; real-terminal progress and verification throughput.

recursive walks stop at the [depth limit](reference.md#depth-limit) and keep deeper entries.
