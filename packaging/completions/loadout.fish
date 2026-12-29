# Tab completion for fish.
complete -c loadout -f
set -l first __fish_use_subcommand
complete -c loadout -n $first -a profiles -d "List your profiles"
complete -c loadout -n $first -a use -d "Use a profile"
complete -c loadout -n $first -a next -d "Use the next profile in the list"
complete -c loadout -n $first -a devices -d "List connected devices"
complete -c loadout -n $first -l hidden -d "Start in the system tray"
complete -c loadout -n $first -l version -d "Print the version"
complete -c loadout -n $first -s h -l help -d "Explain the options"
complete -c loadout -n "__fish_seen_subcommand_from use" -a "(loadout profiles 2>/dev/null | string sub -s 3)"
