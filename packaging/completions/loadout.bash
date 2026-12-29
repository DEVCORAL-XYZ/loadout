# Tab completion for bash.
_loadout() {
    local current=${COMP_WORDS[COMP_CWORD]}
    local IFS=$'\n'
    if [[ $COMP_CWORD == 1 ]]; then
        COMPREPLY=($(compgen -W $'profiles\nuse\nnext\ndevices\n--hidden\n--version\n--help' -- "$current"))
    elif [[ $COMP_CWORD == 2 && ${COMP_WORDS[1]} == use ]]; then
        local name
        current=${current//[\"\'\\]/}
        while read -r name; do
            [[ ${name,,} == "${current,,}"* ]] && COMPREPLY+=("$(printf %q "$name")")
        done < <(loadout profiles 2>/dev/null | cut -c3-)
    fi
}
complete -F _loadout loadout
