# reporting a vulnerability

[send a private report to the maintainers](https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/security/advisories/new). keep the details out of public issues and pull requests.

report a bypass of a [safety check](docs/safety.md) or any change to data outside the selected targets. examples include an erase that reaches a protected path, follows a symlink or affects the wrong file because of a race.

report misleading output privately if it could give someone false confidence that sensitive data is gone. for example, a successful read-back cannot prove that old copies are gone.

include the mudo version, operating system, filesystem and command if known. explain what happened and which data was at risk. replace real paths and secrets with examples. do not repeat an erase on real data.

we respond as time allows. if you are unsure, report privately. for wording errors that pose no risk to data, [open an issue](https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/issues/new/choose).
