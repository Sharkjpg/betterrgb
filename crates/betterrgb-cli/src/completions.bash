# betterrgb-cli Tab completion for bash: command names, preset ids and fixed options.
# Called by bash on each Tab; it answers by filling COMPREPLY with the matching words.
_betterrgb_cli() {
    local cur="${COMP_WORDS[COMP_CWORD]}" words=""
    COMPREPLY=()
    # First position gets every command; later ones branch on the typed command, COMP_WORDS[1].
    if ((COMP_CWORD == 1)); then
        words="@COMMANDS@"
    # Past the first position, the words on offer depend on which command was typed.
    else
        # COMP_WORDS[1] is that command; COMP_CWORD == 2 limits suggestions to its first argument.
        case "${COMP_WORDS[1]}" in
            # Ids come from the daemon at Tab time; with no daemon the list is empty and errors are discarded.
            set-preset) ((COMP_CWORD == 2)) && words="$(betterrgb-cli presets --ids 2>/dev/null)" ;;
            # Any argument may be a name, except a value. Bash splits `key=value` at `=`, so a value
            # position is a current or previous word of `=`; nothing is offered there.
            set-param)
                if [[ $cur != *=* && ${COMP_WORDS[COMP_CWORD - 1]} != "=" ]]; then
                    words="$(betterrgb-cli params --ids 2>/dev/null)"
                    # `set-param` takes `key=value`, so each name ends in `=` with no space after it.
                    if [[ -n $words ]]; then
                        words="${words//$'\n'/=$'\n'}="
                        compopt -o nospace
                    fi
                fi
                ;;
            # Only the first argument is a name; the delta after it is typed by hand.
            step-param) ((COMP_CWORD == 2)) && words="$(betterrgb-cli params --ids 2>/dev/null)" ;;
            status | devices | presets | params) ((COMP_CWORD == 2)) && words="--json" ;;
            completions) ((COMP_CWORD == 2)) && words="fish bash" ;;
            # Every other command keeps normal file completion.
            *) compopt -o default ;;
        # End of the per-command choices; words stays empty where no branch set it.
        esac
    fi
    # compgen keeps the words that start with what is typed; its output has one word per line.
    COMPREPLY=($(compgen -W "$words" -- "$cur"))
}
complete -F _betterrgb_cli betterrgb-cli
