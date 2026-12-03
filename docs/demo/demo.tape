# the demo gif of the readme. run from the repository root after
# `cargo build --release --locked --bin mudo`:
#   vhs docs/demo/demo.tape
# it creates /home/ann for the made-up files (with sudo) and removes it at the end. the font is
# jetbrains mono, which must be installed.

Output docs/demo/demo.gif

Set Shell "bash"
Set FontFamily "JetBrains Mono"
Set FontSize 14
Set LineHeight 1.2
Set Width 1080
Set Height 940
Set Framerate 24
Set Padding 20
Set Margin 24
Set MarginFill "#3B4252"
Set WindowBar Colorful
Set BorderRadius 10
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
Sleep 3s

Hide
Type "clear"
Enter
Show

Type "sudo mudo apt opt gop stop remove proj/.env"
Sleep 400ms
Enter
Sleep 3s
Type "?"
Sleep 400ms
Enter
Sleep 5s
Type "y"
Sleep 400ms
Enter
Sleep 4s

Hide
Type "cd / && command sudo -n rm -rf /home/ann"
Enter
