# contributing

if mudo bypassed a safeguard, put data at risk or gave false assurance that sensitive data was gone, [report it privately](SECURITY.md). for other bugs, wrong verdicts or unexpected refusals, [open an issue](https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/issues/new/choose). replace real paths and secrets in commands and output.

for a pull request, describe the problem, the change and how you checked it. add a regression test for a bug and update the docs if the behavior changes. use lowercase english for messages and docs. see the [code map](docs/architecture.md) and [development guide](docs/development.md).

run the [format and lint checks](docs/development.md#checks). **the [tests](docs/development.md#tests) erase files and mount filesystems.** run them only in a disposable vm or container with no access to real data.

follow the [code of conduct](CODE_OF_CONDUCT.md) in issues and reviews.
