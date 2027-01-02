#!/bin/sh
# Install goofi, update it, or remove it:
#
#   curl -fsSL https://github.com/KairosHive/goofi/releases/latest/download/install.sh | sh
#
# It finds the goofi that is installed and shows one screen: with none, the settings of a new
# install and the install; with one, an update, where the release page has a newer version,
# and a removal. It takes no option.
#
# At a terminal a person chooses a row with the arrow keys and Enter. Where the output is no
# terminal, as for the tool of an agent or a job, nobody can answer: the script prints the
# same rows with the variable of each, changes nothing, and ends. The same command then runs
# an action with its name in a variable, and a setting in its own:
#
#   curl -fsSL .../install.sh | GOOFI_INSTALLER_MODE=install sh
#
#   GOOFI_INSTALLER_MODE  the action to run with no question: install, update or uninstall.
#                         One that the screen does not offer stops the script.
#   GOOFI_INSTALL         the directory of the program of a new install, not
#                         `~/.local/share/goofi`, or of a goofi that is on no PATH
#   GOOFI_HOME            the home of a new install, not `~/.goofi`: the variable of goofi
#   GOOFI_REMOVE_FILES    yes: an uninstall removes the files of the user in the home too
#   GOOFI_FROM            the URL of release files, not the latest release's
#
# goofi is in two places. The program is the release's archive for this system, the
# distribution that `goofi-dist` wrote: this script unpacks it, puts its directory on the PATH
# of new terminals, and writes where the home is beside the program (`home`), where goofi
# reads it. The home is goofi's own: it makes what it needs there at its start, and this
# script starts nothing of goofi.
set -eu

say() { printf '%s\n' "$*"; }
step() { say "  $green$ok$off $*"; }
note() { say "    $dim$dot $*$off"; }
fail() {
    cooked || :
    say "  $red$no The installer stopped.$off" >&2
    say "    $red$*$off" >&2
    exit 1
}
# A directory in the one spelling that is stored and compared: a `~` at its start is the
# user's home, it starts at the root of the system or of a drive, it has no `.` or `..`, one
# slash between its parts and none at its end, and Windows gets its own spelling.
whole() {
    case $1 in "~" | "~/"*) set -- "$HOME${1#"~"}" ;; esac
    case $(uname -s) in
        MINGW* | MSYS*) set -- "$(cygpath -am -- "$1")" ;;
        *)
            case $1 in /*) ;; *) set -- "$PWD/$1" ;; esac
            set -- "$(say "$1" | tr -s /)"
            ;;
    esac
    case $1 in *[!:]/) set -- "${1%/}" ;; esac
    case $1/ in */./* | */../*) fail "write the directory with no . and no .. in it: $1" ;; esac
    say "$1"
}
# A path as a screen shows it: under the user's home, from `~`.
shown() { case $1 in "$user"/*) say "~${1#"$user"}" ;; *) say "$1" ;; esac; }

# The terminal takes one key at a time and cuts a long line (`raw`), or takes a line that the
# person can correct (`cooked`).
raw() { [ -z "$tui" ] || { stty -icanon -echo min 1 time 0 < /dev/tty && printf '%s' "$escape[?7l" >&4; }; }
cooked() { [ -z "$tui" ] || { stty "$saved" < /dev/tty && printf '%s' "$escape[?7h" >&4; }; }

# One key of the person at the terminal, in `pressed`: `up`, `down`, `enter`, `other`, or
# `gone` where the terminal answers no more.
key() {
    code=$(dd bs=1 count=1 <&3 2> /dev/null | od -An -tu1 | tr -d ' \n')
    case $code in
        '') pressed=gone ;;
        10 | 13) pressed=enter ;;
        27)
            # An arrow is the escape and two more bytes, which are there at once: a tenth of a
            # second tells the Escape key from it.
            stty min 0 time 1 < /dev/tty
            case $(dd bs=8 count=1 <&3 2> /dev/null) in '[A' | OA) pressed=up ;; '[B' | OB) pressed=down ;; *) pressed=other ;; esac
            stty min 1 time 0 < /dev/tty
            ;;
        *) pressed=other ;;
    esac
}

# Take the choice of one row of a screen, in `chosen`, with its label in `label`. `$1` is the
# text above the rows, `$2` the word of the row under the cursor at the start, unless `cursor`
# names one, and each argument after them is a row, `word|label|value`: the one text of a
# setting or an action, for every caller. The word of a setting is its variable, the word of
# an action is its name in GOOFI_INSTALLER_MODE, and a row with no word is for a person
# alone. A row that starts with `-` is grey: it cannot be chosen, and its value says why.
#
# With a mode, the action of that name is the choice, and one that is not there or is grey
# stops the script. Else a person chooses at the terminal, on a screen that is drawn again at
# its place for each key. Else nobody can answer: the rows are printed with their words, and
# the script ends with nothing changed.
screen() {
    text=$1 default=$2 && shift 2
    if [ -n "$mode" ]; then
        actions=''
        for row in "$@"; do
            word=${row%%|*}
            case ${word#-} in
                '' | GOOFI_*) ;;
                "$mode")
                    case $word in -*) fail "GOOFI_INSTALLER_MODE=$mode cannot run now: ${row##*|}" ;; esac
                    chosen=$mode && return
                    ;;
                *) case $word in -*) ;; *) actions="$actions $word" ;; esac ;;
            esac
        done
        say "$text"
        fail "GOOFI_INSTALLER_MODE='$mode' is no action here: the actions are$actions"
    fi
    if [ -z "$tui" ]; then
        say "$text" && say
        say "  No screen can be shown here, so nothing is changed. Run the command again"
        say "  with an action in GOOFI_INSTALLER_MODE and a setting in its variable, each"
        say "  before the sh:   ... | GOOFI_INSTALLER_MODE=<action> sh" && say
        for row in "$@"; do
            word=${row%%|*} rest=${row#*|}
            case $word in
                '' | -GOOFI_*) continue ;;
                GOOFI_*) ;;
                -*) word=GOOFI_INSTALLER_MODE=${word#-} rest="not now|${rest#*|}" ;;
                *) word=GOOFI_INSTALLER_MODE=$word ;;
            esac
            printf '    %-32s %-18s  %s\n' "$word" "${rest%%|*}" "${rest#*|}"
        done
        exit 0
    fi
    at=1 number=0 grey=' '
    for row in "$@"; do
        number=$((number + 1))
        case $row in -*) grey="$grey$number " ;; esac
        [ "${row%%|*}" != "${cursor:-$default}" ] || at=$number
    done
    cursor=''
    while :; do
        # At the place of the first screen, with what stood there gone.
        printf '%s%s\n\n' "${escape}8$escape[J" "$text" >&4
        number=0
        for row in "$@"; do
            number=$((number + 1)) rest=${row#*|}
            line=$(printf '%-18s  %s' "${rest%%|*}" "${rest#*|}")
            case $row in
                -*) say "    $dim$line$off" >&4 ;;
                *) [ "$number" = "$at" ] && say "  $cyan> $line$off" >&4 || say "    $line" >&4 ;;
            esac
        done
        say "  ${dim}Arrow keys, then Enter$off" >&4
        key
        # The row that a key moves to: the next one that can be chosen.
        case $pressed in
            up) to=$((at - 1)) && while case $grey in *" $to "*) ;; *) false ;; esac do to=$((to - 1)); done ;;
            down) to=$((at + 1)) && while case $grey in *" $to "*) ;; *) false ;; esac do to=$((to + 1)); done ;;
            enter) eval "row=\${$at}" && chosen=${row%%|*} rest=${row#*|} && label=${rest%%|*} && return ;;
            gone) exit 1 ;;
            *) to=0 ;;
        esac
        [ "$to" -lt 1 ] || [ "$to" -gt $# ] || at=$to
    done
}

# A new value for the directory `$2`, which a person types at the terminal as `$1`, in
# `typed`: the line, whole, or the value as it is for an empty line.
edit() {
    cooked
    printf '\n  %s [%s]: ' "$1" "$(shown "$2")" >&4
    IFS= read -r line <&3 || [ -n "$line" ] || line=''
    raw
    typed=$2
    [ -z "$line" ] || typed=$(whole "$line")
}

# The PATH of new terminals: put the program on it (`add`), take it off (`remove`), or say
# where a new terminal finds a goofi of this script (`find`): the first of the directories on
# that PATH that holds one, and a directory there can be one that the user removed by hand.
# Windows keeps the PATH of a user in the registry:
# PowerShell changes the value there as it is spelled, and a variable that it removes tells
# the programs that run. Elsewhere it is one line in the files that a shell of this user reads
# at its start: the profile, the files of bash and zsh that exist, and the file of zsh where
# that is the shell. An `add` puts the line at the end of a file, after a line break. A
# `remove` writes the file again without the line, and every other byte as it is. No file is
# removed. What cannot be written is named, with what to write.
on_path() {
    case $(uname -s) in
        MINGW* | MSYS*)
            dir=$(cygpath -w "${root:-/}")
            # Each line is a command of its own: one that fails does not stop the next, so the
            # lines that matter end the run themselves.
            entry=$(
                GOOFI_PATH_DO=$1 GOOFI_PATH_DIR=$dir powershell.exe -NoProfile -Command - << 'POWERSHELL'
$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
if (-not $key) { exit 1 }
$kind = if ($key.GetValueNames() -contains 'Path') { $key.GetValueKind('Path') } else { 'ExpandString' }
$held = @(([string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')) -split ';' | Where-Object { $_ })
if (-not $?) { exit 1 }
$kept = @($held | Where-Object { $_ -ne $env:GOOFI_PATH_DIR })
if ($env:GOOFI_PATH_DO -eq 'add') { $kept = @($env:GOOFI_PATH_DIR) + $kept }
$break = [string][char]10
if ($env:GOOFI_PATH_DO -eq 'find') { $text = [Text.Encoding]::UTF8.GetBytes((@($held | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_) }) -join $break)); [Console]::OpenStandardOutput().Write($text, 0, $text.Length) } elseif (($kept -join ';') -ne ($held -join ';')) { try { $key.SetValue('Path', ($kept -join ';'), $kind); [Environment]::SetEnvironmentVariable('GOOFI_PATH_CHANGED', $null, 'User') } catch { exit 1 } }
POWERSHELL
            ) || {
                case $1 in
                    add) note "could not write the PATH of your user: add this directory to it: $dir" ;;
                    remove) note "could not write the PATH of your user: remove this directory from it: $dir" ;;
                esac
                return 0
            }
            [ "$1" != find ] || say "$entry" | tr -d '\r' | while IFS= read -r dir; do [ -z "$dir" ] || cygpath -u -- "$dir"; done | first
            ;;
        *)
            if [ "$1" = find ]; then
                # Each line puts its directory before the PATH that is there: the last line
                # is the first on the PATH.
                LC_ALL=C sed -n 's/^case ":\$PATH:" in \*":\(.*\):"\*) ;; \*) export PATH=.* # goofi$/\1/p' "$HOME/.profile" 2> /dev/null | LC_ALL=C sed '1!G;h;$!d' | first
                return
            fi
            line="case \":\$PATH:\" in *\":$root:\"*) ;; *) export PATH=\"$root:\$PATH\" ;; esac # goofi"
            zsh=${ZDOTDIR:-$HOME}/.zshrc
            for file in "$HOME/.profile" "$HOME/.bash_profile" "$HOME/.bashrc" "$zsh"; do
                [ -f "$file" ] || [ "$file" = "$HOME/.profile" ] || { [ "$file" = "$zsh" ] && [ "$(basename "${SHELL-}")" = zsh ]; } || continue
                # By bytes, and as text whatever the file holds: every other line stays as it
                # is, and a line that is no text of the locale stops no tool.
                if LC_ALL=C grep -aqxF "$line" "$file" 2> /dev/null; then
                    [ "$1" != add ] || continue
                    # Through the file, which can be a link to where the user keeps it, from a
                    # copy without the line. grep answers 1 when no other line is left. A
                    # write that fails leaves the copy.
                    rest=$(mktemp) && { LC_ALL=C grep -avxF "$line" "$file" > "$rest" || [ $? = 1 ]; } && (exec 2> /dev/null && cat "$rest" > "$file") && rm -f "$rest" \
                        || note "could not write $(shown "$file"): remove this line from it: $line${rest:+ (a copy without it: $rest)}"
                elif [ "$1" = add ]; then
                    # After a line break, which a file can lack at its end.
                    (exec 2> /dev/null && { [ -z "$(tail -c 1 "$file")" ] || echo; echo "$line"; } >> "$file") || note "could not write $(shown "$file"): add this line to it: $line"
                fi
            done
            ;;
    esac
}

# The banner of `goofi` (`goofi_cli::screen`), in the marks and colors of its screen.
banner() {
    printf '\n%s' "$cyan"
    if [ "$ok" = + ]; then
        cat << 'ART'
                      __ _
    __ _  ___   ___  / _(_)
   / _` |/ _ \ / _ \| |_| |
  | (_| | (_) | (_) |  _| |
   \__, |\___/ \___/|_| |_|
   |___/
ART
        say "$off$dim          installer$off"
    else
        cat << 'ART'
   ██████╗  ██████╗  ██████╗ ███████╗██╗
  ██╔════╝ ██╔═══██╗██╔═══██╗██╔════╝██║
  ██║  ███╗██║   ██║██║   ██║█████╗  ██║
  ██║   ██║██║   ██║██║   ██║██╔══╝  ██║
  ╚██████╔╝╚██████╔╝╚██████╔╝██║     ██║
   ╚═════╝  ╚═════╝  ╚═════╝ ╚═╝     ╚═╝
ART
        say "$off$dim                installer$off"
    fi
    say
}

main() {
    [ $# = 0 ] || { say "usage: install.sh   (it takes no option: the head of the file names its variables)" >&2 && exit 2; }
    cyan='' green='' red='' dim='' off='' ok=+ no=x dot=-
    if [ -t 1 ] && [ -z "${NO_COLOR+set}" ] && [ "${TERM:-dumb}" != dumb ]; then
        cyan=$(printf '\033[1;36m') green=$(printf '\033[32m') red=$(printf '\033[1;31m')
        dim=$(printf '\033[2m') off=$(printf '\033[0m')
    fi
    # Windows by the terminal, else the locale: the rule of goofi's screen.
    case $(uname -s):${WT_SESSION-}${TERM_PROGRAM-}:${LC_ALL:-${LC_CTYPE:-${LANG-}}} in
        MINGW*::* | MSYS*::*) ;;
        Darwin* | MINGW* | MSYS* | *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) ok=✓ no=✗ dot=· ;;
    esac
    banner

    # Who chooses. The mode, where the caller gave one. Else a person, where the output is a
    # terminal that can draw the screen and the keys of that terminal can be read: a tool
    # that takes the output, as that of an agent does, is no person even in a person's
    # terminal. Else nobody.
    mode=${GOOFI_INSTALLER_MODE-} escape=$(printf '\033') tui='' cursor='' unpacked=''
    user=$(whole "$HOME")
    if [ -z "$mode" ] && [ -t 1 ] && [ "${TERM:-dumb}" != dumb ] && saved=$({ stty -g < /dev/tty; } 2> /dev/null); then
        exec 3< /dev/tty 4> /dev/tty
        tui=1
    fi
    trap 'cooked || :; [ -z "$unpacked" ] || rm -rf "$unpacked"' EXIT
    trap 'exit 1' HUP INT QUIT TERM

    # The goofi that is installed: the one that PATH finds, else the one that this script put
    # on the PATH of new terminals. With none, the place of a new install, which can hold a
    # goofi that is on no PATH. A user has one goofi: another place beside it is refused.
    { found=$(command -v goofi 2> /dev/null) && found=$(dirname "$found") && ours "$found"; } || found=$(on_path find)
    root=$(whole "${found:-${GOOFI_INSTALL:-$HOME/.local/share/goofi}}")
    [ -z "$found" ] || [ -z "${GOOFI_INSTALL-}" ] || [ "$(whole "$GOOFI_INSTALL")" = "$root" ] || fail "goofi is installed in $root: leave GOOFI_INSTALL out, or uninstall that goofi first for another directory"
    from=${GOOFI_FROM:-https://github.com/KairosHive/goofi/releases/latest/download}
    new=$(curl -fsSL --max-time 20 "$from/version" 2> /dev/null) || new=
    if [ -n "$tui" ]; then
        # What a person typed before the first screen stood is no answer to it.
        stty -icanon min 0 time 0 < /dev/tty && { dd bs=4096 count=1 <&3 > /dev/null 2>&1 || :; } && stty "$saved" < /dev/tty
        # Room for the tallest screen, and the place where each screen is drawn: a terminal
        # keeps with the place that it cuts a long line there.
        raw
        printf '\n\n\n\n\n\n\n\n\n\n\n\n\n\n%s' "$escape[14A${escape}7" >&4
    fi
    if ours "$root"; then installed; else fresh; fi
}

# A goofi that this script installed, which it may replace and remove: a directory with a
# toolchain, as the program itself knows its own, and with the home that this script wrote.
ours() { [ -d "$1/toolchain" ] && [ -f "$1/home" ]; }

# The first of the directories on standard input that holds such a goofi.
first() {
    while IFS= read -r dir; do
        ! ours "$dir" || { say "$dir" && break; }
    done
}

# The name that the system has for a directory, through every link. For one that is not
# there yet: the name of the part that is there, and the rest as it is spelled. A link in it
# that cannot be followed can lead anywhere later: it is the answer, and a failure.
real() {
    at=$1 rest=''
    until there=$(cd "$at" 2> /dev/null && pwd -P); do
        [ ! -L "$at" ] || { say "$at" && return 1; }
        case $at in
            */?*) rest=/${at##*/}$rest at=${at%/*} ;;
            *) there=$at && break ;;
        esac
        case $at in '' | [A-Za-z]:) at=$at/ ;; esac
    done
    say "${there%/}$rest"
}

# No goofi is installed: the settings of a new install, and the install.
fresh() {
    [ -n "$new" ] || fail "could not read $from/version"
    home=$(whole "${GOOFI_HOME:-$HOME/.goofi}") old=''
    while :; do
        screen "  goofi is not installed" install "GOOFI_INSTALL|Program directory|$(shown "$root")" "GOOFI_HOME|Home directory|$(shown "$home")" "install|Install goofi $new|" "|Cancel|"
        case $chosen in
            GOOFI_INSTALL)
                edit "$label" "$root"
                root=$typed
                # A goofi is there: the screen of an installed one, for that place.
                if ours "$root"; then
                    installed
                    return
                fi
                cursor=GOOFI_INSTALL
                ;;
            GOOFI_HOME)
                edit "$label" "$home"
                home=$typed cursor=GOOFI_HOME
                ;;
            install) break ;;
            *) say "  Nothing changed." && exit 0 ;;
        esac
    done
    install
}

# The two places are goofi's own and apart, or nothing is changed: an update replaces the
# program directory, through a place beside it, and a removal takes both away. Neither is the
# root of a drive or holds the user's own home, and neither holds the other, by the names of
# the system: a link can spell one place apart from the place that holds it. A link that
# cannot be followed can lead into the other place later, so a new install refuses it. The
# home of an installed goofi can be behind one, on a disk that is away: nothing is there to
# lose, and it counts as it is spelled. That goofi reads its home in a file.
apart() {
    way=${old:+ (the file $root/home names the home of this goofi)}
    mine=$(real "$user") || mine=$user
    program=$(real "$root") || fail "$program is a link that cannot be followed: name a program directory with no such link"
    data=$(real "$home") || { [ -n "$old" ] && data=$home; } || fail "$data is a link that cannot be followed: make its directory, or name a home with no such link"
    for place in "$root" "$home"; do
        case $place in [A-Za-z]:/) fail "$place is a whole drive, not a directory of goofi's own" ;; esac
    done
    for own in "$mine" "$user"; do
        case $own/ in "$program/"*) fail "$root holds your own home: it is not a directory of goofi's own" ;; esac
        case $own/ in "$data/"*) fail "$home holds your own home: it is not a directory of goofi's own$way" ;; esac
    done
    case $data/ in "$program/"* | "$program.old/"* | "$program.new/"*) fail "the home of goofi is in its program directory, or where an update puts that directory: $home$way" ;; esac
    case $program/ in "$data/"*) fail "the program directory is in the home of goofi: $root$way" ;; esac
}

# A goofi is installed in `root`: an update where the release page has a newer version, and a
# removal, which keeps the files of the user unless its setting says otherwise.
installed() {
    old=$(cat "$root/version" 2> /dev/null) || old='?'
    # Its home, as the install wrote it beside the program.
    home=$({ tr -d '\r' < "$root/home"; } 2> /dev/null) || home=''
    home=$(whole "${home:-$HOME/.goofi}")
    update="-update|Update|the release page does not answer"
    [ -z "$new" ] || update="-update|Update|$old is the newest version"
    [ -z "$new" ] || [ "$new" = "$old" ] || [ "$(printf '%s\n%s\n' "$old" "$new" | sort -V | tail -n 1)" != "$new" ] || update="update|Update to $new|"
    all=${GOOFI_REMOVE_FILES:-no}
    case $all in yes | no) ;; *) fail "GOOFI_REMOVE_FILES is yes or no, not '$all'" ;; esac
    while :; do
        files="GOOFI_REMOVE_FILES|Also remove my nodes, recordings, settings|$all"
        [ -d "$home" ] || files="-$files: the home holds none"
        screen "  goofi $old is installed
    $dim$dot the program   $(shown "$root")$off
    $dim$dot its home      $(shown "$home")$off" "${update%%[-|]*}" "$update" "$files" \
            "uninstall|Uninstall|the program, and what goofi made in its home" "|Cancel|"
        case $chosen in
            GOOFI_REMOVE_FILES) case $all in no) all=yes ;; *) all=no ;; esac && cursor=GOOFI_REMOVE_FILES ;;
            update) install && return ;;
            uninstall) remove && return ;;
            *) say "  Nothing changed." && return ;;
        esac
    done
}

# Fetch goofi `new` and put it in `root`, in the place of the goofi `old` where one is there.
install() {
    apart
    case $(uname -s)-$(uname -m) in
        Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
        Darwin-arm64) target=aarch64-apple-darwin ;;
        MINGW*-x86_64 | MSYS*-x86_64) target=x86_64-pc-windows-msvc ;;
        *) fail "no build of goofi for $(uname -sm) yet: build it from source, https://github.com/KairosHive/goofi" ;;
    esac
    # Nothing that this installer did not make is replaced. The directory is written into a
    # shell's file and into PATH.
    case $root in *[\"\`\$\\\;]* | /*:*) fail "write the directory with no quote, dollar, semicolon, colon or backslash (on Windows, with /): $root" ;; esac
    [ -n "$old" ] || [ ! -e "$root" ] || fail "$root exists and this installer did not make it: remove it, or name another directory"
    [ ! -e "$root.new" ] && [ ! -e "$root.old" ] || fail "$root.new or $root.old exists: remove it, or name another directory"

    # Unpacked beside its place and moved there whole: a download that fails changes nothing.
    cooked
    mkdir -p "$root.new" || fail "$root cannot be written"
    unpacked=$root.new
    [ -t 2 ] && progress=--progress-bar || progress=-sS
    curl -fL "$progress" "$from/goofi-$target.tar.gz" | tar -xzof - -C "$root.new" || fail "could not fetch and unpack $from/goofi-$target.tar.gz"
    [ "$(cat "$root.new/version" 2> /dev/null)" = "$new" ] || fail "the archive at $from is not goofi $new"
    step "Fetched goofi $new"
    # Where the home of this goofi is, beside the program: an update keeps it.
    say "$home" > "$root.new/home"
    [ -z "$old" ] || mv "$root" "$root.old" || fail "could not replace $root: stop the goofi that runs from it"
    mv "$root.new" "$root" || { [ -z "$old" ] || mv "$root.old" "$root"; fail "could not write $root"; }
    rm -rf "$root.old"
    on_path add
    step "goofi $new is installed"
    [ "$(command -v goofi 2> /dev/null)" = "$root/goofi" ] && note "start it: goofi" || note "start it in a new terminal: goofi   (in this one: $(shown "$root/goofi"))"
    [ "$old" = "$new" ] || note "its first start makes its Python environments in $(shown "$home"): it needs the network"
}

# Remove the goofi in `root`: the program, its place on PATH, and what goofi made in its home,
# or with `all` the whole home.
remove() {
    apart
    cooked
    # Moved first, and whole: Windows refuses that for a goofi that runs, and nothing is removed.
    [ ! -e "$root.old" ] || fail "$root.old exists: remove it"
    mv "$root" "$root.old" || fail "could not remove $root: stop the goofi that runs from it"
    rm -rf "$root.old"
    on_path remove
    case $all in
        yes) rm -rf "$home" ;;
        *) rm -rf "$home/runtime" ;;
    esac
    step "goofi is removed"
    [ "$all" = yes ] || [ ! -d "$home" ] || note "your files stay in $(shown "$home")"
}

main "$@"
