# keeping secrets you will erase later

create an encrypted folder or drive **before the first save**. if you need to erase one client's records next month, put them in a folder with its own encryption key. losing that key can cost you every file that shares it.

moving a file into the folder later can leave [old, unencrypted copies](guarantees-and-limits.md#by-kind-of-storage). `sudo mudo apt opt gop stop remove` cannot reliably overwrite those copies.

## choose where to save the files

| where | what to use | what can still unlock it |
| --- | --- | --- |
| an empty linux folder | [fscrypt](https://github.com/google/fscrypt) on a filesystem that supports it | any password or key file you set up for the folder works independently. a backup of the `.fscrypt` settings can make an old password work again. |
| a blank linux drive or disk image | [LUKS2](https://man7.org/linux/man-pages/man8/cryptsetup.8.html) with [systemd-cryptenroll](https://www.freedesktop.org/software/systemd/man/latest/systemd-cryptenroll.html) to add a recovery key or security token | a [header backup](https://man7.org/linux/man-pages/man8/cryptsetup-luksHeaderBackup.8.html) saves the unlock information. it can still work with the password you used then. |
| a folder on linux or macos | [gocryptfs](https://nuetzlich.net/gocryptfs/quickstart/) with a password | the [master key](https://github.com/rfjakob/gocryptfs/blob/master/Documentation/MANPAGE.md) that `-init` can show you works without the password. a copy of `gocryptfs.conf` needs the matching password. |
| a local folder, including on windows home, or one you sync | create a [Cryptomator vault](https://docs.cryptomator.org/desktop/adding-vaults/). save documents on the [virtual drive](https://docs.cryptomator.org/desktop/accessing-vaults/) that appears when you unlock it. if you sync, select the folder containing `vault.cryptomator`. keep the virtual drive out of sync. | the [recovery key](https://docs.cryptomator.org/desktop/password-and-recovery-key/) can reset the password even after you change it. |
| part of your mac's existing disk | [add a volume](https://support.apple.com/guide/disk-utility/dskua9e6a110/mac) in Disk Utility and choose [`APFS (Encrypted)`](https://support.apple.com/guide/disk-utility/dsku19ed921c/mac) | a saved copy of the volume password can unlock it. |
| a windows drive | [BitLocker](https://support.microsoft.com/en-us/windows/security/encryption/bitlocker-drive-encryption) on windows pro, enterprise or education | a [recovery key](https://support.microsoft.com/en-us/windows/security/encryption/find-your-bitlocker-recovery-key) can unlock it. check your Microsoft, work or school account for a copy. |

## when you are done

close the files and lock the folder or drive. you can still unlock it later. if you plan to erase the data by destroying the key, [every usable copy of the key](https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-88r2.pdf#page=23) must go. check old backups and recovery keys too. even a deleted key file can survive on flash storage. for example, deleting a Cryptomator vault may leave a synced or backed-up copy of the [encrypted keys](https://docs.cryptomator.org/security/architecture/). your password still works with those keys. if you cannot account for all the keys and backups, assume the records may still be readable. keep the device or follow the [whole-drive guidance](giving-away.md).

before typing sensitive text, check where your editor stores autosaves and backups. point them at the unlocked folder if possible. an app can [save a readable copy elsewhere](https://docs.cryptomator.org/security/security-target/) while you work. [check](check.md) can flag some copies, such as editor backups. it cannot prove you found them all. if someone else may have seen a password or token, change the password or revoke the token at the service.
