# selling or giving away a device

these steps help keep the next owner from opening your files. they cannot rule out recovery by a specialist or remove copies in the cloud. erasing files or filling free space with `sudo mudo apt opt gop stop remove` can [miss old copies](guarantees-and-limits.md#by-kind-of-storage).

if someone is monitoring you or might harm you for erasing data, it may be safer to get help first. use a device you trust to read [EFF's Surveillance Self-Defense](https://ssd.eff.org/module/your-security-plan) or [Privacy Guides](https://www.privacyguides.org/en/basics/threat-modeling/).

**before you start**, back up what you want to keep. open a few files from the backup on another device, then disconnect the backup drive. if the erase fails or you cannot tell which drive it covers, keep the device.

## mac

on a mac with Apple silicon or a T2 chip running macOS 12 or later, use [Erase All Content and Settings](https://support.apple.com/en-us/102664). look under `System Settings > General > Transfer or Reset`, or in the `System Preferences` menu on macOS 12. when the setup assistant appears, shut down.

if that option is missing, follow [Apple's instructions](https://support.apple.com/en-us/102773) to sign out, erase the disk in recovery and reinstall macOS.

## windows

open [Disk Management](https://support.microsoft.com/en-us/windows/experience/storage-filemanagement/disk-management-in-windows) to see which drives you are handing over. in settings, check [Device encryption](https://support.microsoft.com/en-us/windows/security/encryption/device-encryption-in-windows), or search Start for [Manage BitLocker](https://support.microsoft.com/en-us/windows/security/encryption/bitlocker-drive-encryption). if encryption is on, have your [BitLocker recovery key](https://support.microsoft.com/en-us/windows/security/encryption/find-your-bitlocker-recovery-key) ready on another device.

open [Reset this PC](https://support.microsoft.com/en-us/windows/experience/backup-recovery/reset-your-pc) in recovery settings. choose `Remove everything` and turn on `Clean data`. if windows offers to clean only the windows drive or all drives, [check the selection](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/how-push-button-reset-features-work?view=windows-11) against your list before confirming. if you cannot confirm that the reset covers every drive you plan to hand over, keep the computer until you can remove or erase the remaining drives.

Microsoft says this makes recovery harder but falls short of government and industry erasure standards.

## linux

use [`lsblk -d -o NAME,MODEL,SERIAL,SIZE,ROTA`](https://man7.org/linux/man-pages/man8/lsblk.8.html) to match the drive to its label. `ROTA` is the kernel's report of spinning media. 1 suggests a hard disk, 0 an ssd or other flash storage. usb adapters can misreport it. check the model with the manufacturer if unsure.

erasing the system drive removes linux too. start the computer from [a live linux usb stick](https://ubuntu.com/tutorials/try-ubuntu-before-you-install) for the volume steps below, or boot ShredOS directly for the hard disk procedure.

if you used **LUKS disk encryption from the start**, you can erase the keys for each volume. use `lsblk -o NAME,TYPE,FSTYPE,MOUNTPOINTS` to see the filesystems under that drive. unmount them and [close each unlocked volume](https://man7.org/linux/man-pages/man8/cryptsetup-close.8.html) first. if you cannot identify every volume, skip key erasure and follow the drive instructions below. [`luksErase`](https://man7.org/linux/man-pages/man8/cryptsetup-luksErase.8.html) removes the stored keys and leaves the encrypted data in place. a saved volume key can still give access. so can a [header backup](https://man7.org/linux/man-pages/man8/cryptsetup-luksHeaderBackup.8.html) with the password that worked when you made it.

if any data was ever unencrypted or you are unsure, choose by drive type.

- for an **ssd**, follow the manufacturer's instructions for your model's built-in erase, such as [nvme sanitize](https://manpages.debian.org/unstable/nvme-cli/nvme-sanitize.1.en.html). it can erase the entire drive. check that it [finished successfully](https://manpages.debian.org/unstable/nvme-cli/nvme-sanitize-log.1.en.html).
- for a **spinning hard disk**, boot [ShredOS](https://github.com/PartialVolume/shredos.x86_64) from a usb stick and use `nwipe` to overwrite the whole disk. an overwrite can miss parts the drive has stopped using.

## android

phones that launched with Android 10 or later must use [file-based encryption](https://source.android.com/docs/security/features/encryption/file-based). for older models, even after an upgrade, ask the manufacturer whether the phone encrypts your files.

back up anything on the [sd card](https://support.google.com/android/answer/12153449?hl=en) and take it out. [remove your Google accounts from the phone](https://support.google.com/android/answer/9459346?hl=en) so the next owner can set it up. then use [factory reset](https://support.google.com/android/answer/6088915?hl=en) in settings.

## usb sticks and sd cards

[flash storage can keep old data](https://ssd.eff.org/module/how-delete-your-data-securely-windows) where an overwrite cannot reach it. keep media that held sensitive data or have it professionally destroyed. [encrypt the next one](keeping-secrets.md) before saving anything on it.
