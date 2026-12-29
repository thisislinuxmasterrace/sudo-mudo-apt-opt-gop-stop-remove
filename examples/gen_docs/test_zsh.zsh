# zsh's _arguments runs only inside a completion widget. inspect the buffer and clear it
# before accepting the line. the command under completion is never executed.
export TERM=xterm ZDOTDIR=$HOME INPUT_LINE=$1
zmodload zsh/zpty || exit 1
zpty repl zsh -dfi || exit 1
zpty -w repl '
    autoload -Uz compinit
    compinit -D -i
    source ./_mudo
    function mudo { : }
    function sudo { : }
    function try_completion {
        BUFFER=$INPUT_LINE
        CURSOR=$#BUFFER
        zle expand-or-complete
        print -r -- "@@${BUFFER% }@@"
        BUFFER=""
        zle accept-line
    }
    zle -N try_completion
    bindkey "^G" try_completion'
zpty -w repl $'\x07exit'
zpty -r repl output "*@@${INPUT_LINE}*@@*" || exit 1
zpty -d repl
print -r -- "${INPUT_LINE}${${output#*@@${INPUT_LINE}}%%@@*}"
