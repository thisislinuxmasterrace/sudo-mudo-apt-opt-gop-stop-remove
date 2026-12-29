# documentation

these pages describe the current source, which can be ahead of the latest release. the [changelog](../CHANGELOG.md) lists what is not released yet.

## start here

1. the [readme](../README.md): what the tool does, how to install it, a first dry run.
2. [usage](usage.md): [invocation](usage.md#invocation), [what an erase does](usage.md#what-an-erase-does), [reading the screen](usage.md#reading-the-screen) and [confirmation](usage.md#confirmation).
3. [guarantees and limits](guarantees-and-limits.md): what an overwrite can and cannot reach on each kind of storage.
4. whichever mode you need: [check](check.md), [free-space](free-space.md) or [devices](devices.md).
5. [safety](safety.md): what the tool refuses, and why.
6. [reference](reference.md), for looking things up.

## every page

- [selling or giving away a device](giving-away.md) helps you choose how to erase a computer, phone or removable drive.
- [keeping secrets you will erase later](keeping-secrets.md) covers encrypted folders and drives, recovery keys and backups.
- [usage](usage.md): how to start the tool, what an erase does, how to read the preview screen and answer the confirmation question, trees, scripts, interrupts and locked files on windows.
- [guarantees and limits](guarantees-and-limits.md): what an overwrite reaches on each kind of storage, how to read the verdict line, and the copies the tool looks for.
- [safety](safety.md): every refusal, why it exists and what lifts it.
- [check](check.md): the mode that reports where else a file may live and erases nothing, with its exit codes and a pre-commit hook.
- [free-space](free-space.md): the mode that overwrites the unused space of a filesystem.
- [devices](devices.md): the experimental linux mode that overwrites a whole disk or partition.
- [reference](reference.md): every flag, exit code, the `--json` output, the log format and what changed since earlier versions.
- [distribution](distribution.md): every way to install the tool and what each one puts on your machine.
- [development](development.md): building, checks, tests, scripts and ci, for working on the code.
- [architecture](architecture.md): a map of the source code for contributors.

## by question

| looking for | read |
| --- | --- |
| what the screen before an erase means | [reading the screen](usage.md#reading-the-screen) |
| files, trees, confirmation, interrupts | [usage](usage.md) |
| what erasure can and cannot do | [guarantees and limits](guarantees-and-limits.md) |
| free space, linux block devices | [free-space](free-space.md), [devices](devices.md) |
| copies of secrets, pre-commit, ci | [check](check.md) |
| a refusal | [safety](safety.md), [exit codes](reference.md#exit-codes) |
| flags, scripting, formats | [reference](reference.md), [in scripts](usage.md#in-scripts) |
| an option or format that changed | [upgrading from earlier versions](reference.md#upgrading-from-earlier-versions) |
| selling or giving away a device | [steps for your device](giving-away.md) |
| does shred work on an ssd? | [spare blocks and old copies](guarantees-and-limits.md#by-kind-of-storage) |
| srm is gone on macos. how do i protect files? | [encrypted volumes](keeping-secrets.md#choose-where-to-save-the-files), [resetting a mac](giving-away.md#mac) |
| where do i report a safety issue? | [private reports](../SECURITY.md) |
| installing | [distribution](distribution.md) |
| contributing | [contributing](../CONTRIBUTING.md), [architecture](architecture.md), [development](development.md) |
