# Loaded after user startup; inherited by neither nested zsh nor subprocesses.
builtin zmodload zsh/datetime 2>/dev/null || return 0
builtin zmodload zsh/parameter 2>/dev/null || return 0
( builtin umask 077; builtin printf '%s %s\n' "$$" "$EPOCHREALTIME" > "$__spr_root/pid" )
builtin typeset -g __spr_active=0 __spr_command='' __spr_cwd='' __spr_started=0

function __spr_preexec {
    builtin local __spr_now=$EPOCHREALTIME
    builtin emulate -L zsh
    builtin local LC_ALL=C
    __spr_active=0
    # $1 is the command just accepted by zsh, never a historical fc entry.
    [[ -z $1 ]] && return 0
    # Leading-space commands and the user's HISTORY_IGNORE pattern are private.
    if [[ $1 == ' '* || $1 == *$'\0'* || ${#1} -gt 65536 ||
          ( -n ${HISTORY_IGNORE-} && ${1%$'\n'} == ${~HISTORY_IGNORE} ) ]]; then
        # Never put private text in the event file or a Finished/history event.
        # The generic Started decoded from P protects insertion until Ready/exit.
        __spr_command='' __spr_cwd='' __spr_started=0
        builtin printf '%s\0' P '' "$PWD" "$__spr_now" '' '' >> "$__spr_root/events"
        return 0
    fi
    __spr_command=$1
    __spr_cwd=$PWD
    __spr_started=$__spr_now
    __spr_active=1
    builtin printf '%s\0' S "$__spr_command" "$__spr_cwd" "$__spr_started" '' '' >> "$__spr_root/events"
    return 0
}

function __spr_finish {
    builtin emulate -L zsh
    [[ $__spr_active == 1 ]] || return 0
    builtin local -F 6 __spr_elapsed
    (( __spr_elapsed = $2 - __spr_started ))
    (( __spr_elapsed < 0 )) && __spr_elapsed=0
    __spr_active=0
    builtin printf '%s\0' F "$__spr_command" "$__spr_cwd" "$__spr_started" "$__spr_elapsed" "$1" >> "$__spr_root/events"
    return 0
}

function __spr_snapshot {
    # The subshell confines umask/locale/options; mv publishes a complete inode.
    (
        builtin emulate -L zsh
        builtin umask 077
        builtin local LC_ALL=C __spr_key __spr_value
        builtin local -i __spr_bytes=0 __spr_count=0 __spr_size=0
        {
            for __spr_key in ${(ok)aliases}; do
                __spr_value=${aliases[$__spr_key]}
                [[ $__spr_key == *$'\0'* || $__spr_value == *$'\0'* ]] && continue
                (( __spr_size = ${#__spr_key} + ${#__spr_value} + 2 ))
                (( __spr_bytes + __spr_size > 2097152 || __spr_count >= 8192 )) && break
                builtin printf '%s\0%s\0' "$__spr_key" "$__spr_value"
                (( __spr_bytes += __spr_size, __spr_count += 1 ))
            done
            builtin true
        } >| "$__spr_root/aliases.next" &&
            command /bin/mv -f -- "$__spr_root/aliases.next" "$__spr_root/aliases"
    ) 2>/dev/null
    return 0
}

function __spr_precmd {
    # Capture both BEFORE emulate, declarations, I/O, or prompt-array plugins.
    builtin local __spr_exit=$? __spr_now=$EPOCHREALTIME
    builtin emulate -L zsh
    __spr_finish "$__spr_exit" "$__spr_now"
    __spr_snapshot
    builtin printf '%s\0' R '' "$PWD" '' '' '' >> "$__spr_root/events"
    return 0
}

function __spr_zshexit {
    builtin local __spr_exit=$? __spr_now=$EPOCHREALTIME
    builtin emulate -L zsh
    __spr_finish "$__spr_exit" "$__spr_now"
    return 0
}

# Prepend rather than replace hooks installed by the user's plugins.
builtin typeset -ga preexec_functions precmd_functions zshexit_functions
preexec_functions=(__spr_preexec ${preexec_functions:#__spr_preexec})
precmd_functions=(__spr_precmd ${precmd_functions:#__spr_precmd})
zshexit_functions=(__spr_zshexit ${zshexit_functions:#__spr_zshexit})

# Semantic prompt boundaries let Ghostty resize multiline prompts correctly.
# Only prompt/CWD integration: no PATH, sudo, SSH, title or cursor overrides.
builtin typeset -g GHOSTTY_SHELL_FEATURES=''
builtin source "$__spr_root/ghostty-integration.zsh"
