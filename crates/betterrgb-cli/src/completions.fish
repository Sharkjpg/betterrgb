# betterrgb-cli Tab completion for fish: command names, preset ids and fixed options.
# True after exactly two finished words (-opc): the program and one of the given commands.
function __betterrgb_cli_at
    set -l words (commandline -opc)
    test (count $words) -eq 2; and contains -- $words[2] $argv
end
# Commands go in the first position only; -f keeps file names out.
complete -c betterrgb-cli -n 'test (count (commandline -opc)) -eq 1' -f -a '@COMMANDS@'
# set-preset takes no files; ids are asked from the daemon at Tab time, and errors are discarded.
complete -c betterrgb-cli -n '__fish_seen_subcommand_from set-preset' -f
complete -c betterrgb-cli -n '__betterrgb_cli_at set-preset' -a '(betterrgb-cli presets --ids 2>/dev/null)'
complete -c betterrgb-cli -n '__betterrgb_cli_at status devices presets params' -f -a '--json'
complete -c betterrgb-cli -n '__betterrgb_cli_at completions' -f -a 'fish bash'
