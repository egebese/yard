# Let the user's usual login files run, then put this app before any globally installed Yard.
if [[ -n $YARD_ZDOTDIR ]]; then export ZDOTDIR=$YARD_ZDOTDIR; else unset ZDOTDIR; fi
unset YARD_ZDOTDIR
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && source "${ZDOTDIR:-$HOME}/.zshenv"
autoload -Uz add-zsh-hook
_yard_path() {
  export PATH="$YARD_BIN:$PATH"
  unset YARD_BIN
  add-zsh-hook -d precmd _yard_path
  unfunction _yard_path
}
add-zsh-hook precmd _yard_path
