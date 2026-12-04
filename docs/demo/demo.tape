# the demo gif of the readme. run from the repository root after
# `cargo build --release --locked --bin mudo`:
#   vhs docs/demo/demo.tape
# it creates /home/ann for the made-up files (with sudo) and removes it at the end. the font is
# jetbrains mono, which must be installed.

Output docs/demo/demo.gif

Set Shell "bash"
Set FontFamily "JetBrains Mono"
# twice the size the readme shows (940 pixels wide), so it stays sharp when scaled down. 80
# columns: the width the card is laid out for.
Set FontSize 36
Set LineHeight 1.0
Set Width 1880
Set Height 1760
Set Framerate 24
Set Padding 32
Set Margin 32
Set MarginFill "#3B4252"
Set WindowBar Colorful
Set WindowBarSize 60
Set BorderRadius 20
Set TypingSpeed 35ms
Set Theme "nord"

Hide
Type "source docs/demo/setup.sh && clear"
Enter
Show

Sleep 500ms
Type "sudo mudo apt opt gop stop remove check proj/.env"
Sleep 400ms
Enter
Sleep 4s

Hide
Type "clear"
Enter
Show

Type "sudo mudo apt opt gop stop remove proj/.env"
Sleep 400ms
Enter
Sleep 6s
Type "?"
Sleep 400ms
Enter
Sleep 8s
Type "y"
Sleep 400ms
Enter
Sleep 5s

Hide
Type "cd / && command sudo -n rm -rf /home/ann"
Enter
