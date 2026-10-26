# User startup has finished, compinit is available, and the first precmd has not
# run yet. zsh-autosuggestions binds widgets on that first precmd; modern syntax
# highlighting uses ZLE hooks. Don't replace an existing fzf-tab installation.
# ${+name[key]} (not $+name[key]) also parses under a user's ksh_arrays option.
if (( ! ${+functions[enable-fzf-tab]} )); then
  if (( ${+commands[fzf]} && ${+functions[compdef]} )); then
    () {
      emulate -L zsh
      source "$__spr_root/fzf-tab/fzf-tab.zsh"
      # Keep completion scratch data inside our private per-session directory.
      autoload +X -Uz -- -ftb-fzf
      functions[__spr_fzf_tab_run]=$functions[-ftb-fzf]
      function -ftb-fzf {
        local TMPPREFIX="$__spr_root/fzf-scratch"
        __spr_fzf_tab_run "$@"
      }
    }
    zstyle ':completion:*' menu no
    zstyle ':completion:*:descriptions' format '[%d]'
    zstyle ':fzf-tab:*' fzf-flags --border=none --no-separator --color=16
    # Selection inserts a completion; never bind a shortcut to accept-line.
    zstyle ':fzf-tab:*' accept-line ''
  else
    print -u2 -- 'shellpresso: fuzzy Tab needs fzf on PATH and zsh compinit; keeping normal completion.'
  fi
fi
