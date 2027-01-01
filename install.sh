#!/bin/sh
# Install goofi, update it, or remove it:
#
#   curl -fsSL https://github.com/KairosHive/goofi/releases/latest/download/install.sh | sh
#
# It finds the goofi that is installed and shows one screen. With none, the screen holds the
# settings of a new install: the directory of the program and goofi's home. With one, it
# offers an update, where the release page has a newer version, and a removal. Each row has a
# number, and a number and Enter choose that row. It takes no option.
#
# A person answers at the terminal, where the arrow keys move too. An agent or a script gives
# the same answers as lines on standard input, one for each question, and reads the same
# screens as plain text:
#
#   sh install.sh < answers
#
# An empty line takes the row in brackets, and so does the end of the answers: with one empty
# line and no more, a new install or an update goes ahead, and nothing is removed
# (`echo | sh install.sh`). A line that is no row of the screen stops the script with that
# screen shown: `echo '?' | sh install.sh` shows the first screen and changes nothing. With
# nothing on standard input the person at the terminal answers, and with no terminal either,
# as in a job, each screen takes its row in brackets.
#
# goofi is in two places. The program is the release's archive for this system, the
# distribution that `goofi-dist` wrote: this script unpacks it, puts its directory on the PATH
# of new terminals, and writes where the home is beside the program (`home`), where goofi
# reads it. The home is goofi's own: it makes what it needs there at its start, and this
# script starts nothing of goofi.
#
#   GOOFI_FROM  the URL of release files, not the latest release's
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

# One key of the person at the terminal, in `pressed`: `up`, `down`, `enter`, the digit of a
# row, `other`, or `gone` where the terminal answers no more.
key() {
    code=$(dd bs=1 count=1 <&3 2> /dev/null | od -An -tu1 | tr -d ' \n')
    case $code in
        '') pressed=gone ;;
        10 | 13) pressed=enter ;;
        49 | 5[0-7]) pressed=$((code - 48)) ;;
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

# The next answer as plain text, in `line`: one line, with no return at its end, and shown
# where no terminal showed it. It fails where the answers are over; a person's terminal that
# answers no more ends the script.
answer() {
    if [ -n "${first+set}" ]; then
        line=$first && unset first
    else
        IFS= read -r line <&3 || [ -n "$line" ] || { [ -z "$person" ] || exit 1; return 1; }
    fi
    line=${line%"$return"}
    [ -n "$person" ] || say "$line"
}

# Show a screen and take the choice of one row, in `choice`. `$1` is the text above the rows,
# `$2` the row in brackets, which an empty answer and the end of the answers take, and each
# argument after them is a row: one that starts with `-` is grey and cannot be chosen. `cursor`
# names the row under the cursor at the start, where that is not the row in brackets. At a
# terminal the screen is drawn again at its place for each key. As plain text it is printed
# once, and the answer is one line.
screen() {
    text=$1 default=$2 && shift 2
    at=${cursor:-$default} cursor='' number=0 grey=' '
    for row in "$@"; do
        number=$((number + 1))
        case $row in -*) grey="$grey$number " ;; esac
    done
    while [ -n "$tui" ]; do
        # At the place of the first screen, with what stood there gone.
        printf '%s%s\n\n' "${escape}8$escape[J" "$text" >&4
        number=0
        for row in "$@"; do
            number=$((number + 1))
            case $row in
                -*) say "       $dim${row#-}$off" >&4 ;;
                *) [ "$number" = "$at" ] && say "  $cyan> $number  $row$off" >&4 || say "    $number  $row" >&4 ;;
            esac
        done
        say "  ${dim}Arrow keys or a number, then Enter$off" >&4
        key
        # The row that a key moves to: the next one that can be chosen, or the one of a digit.
        case $pressed in
            up) to=$((at - 1)) && while case $grey in *" $to "*) ;; *) false ;; esac do to=$((to - 1)); done ;;
            down) to=$((at + 1)) && while case $grey in *" $to "*) ;; *) false ;; esac do to=$((to + 1)); done ;;
            [1-9]) to=$pressed && case $grey in *" $to "*) to=0 ;; esac ;;
            enter) choice=$at && return ;;
            gone) exit 1 ;;
            *) to=0 ;;
        esac
        [ "$to" -lt 1 ] || [ "$to" -gt $# ] || at=$to
    done
    say "$text" && say
    number=0
    for row in "$@"; do
        number=$((number + 1))
        case $row in -*) say "       ${row#-}" ;; *) say "    $number  $row" ;; esac
    done
    printf '  A number and Enter [%s]: ' "$default"
    answer || { line='' && say "$default"; }
    choice=${line:-$default}
    case $choice in [1-9]) ;; *) choice=0 ;; esac
    case $grey in *" $choice "*) choice=0 ;; esac
    [ "$choice" -ge 1 ] && [ "$choice" -le $# ] || fail "'$line' is no row of this screen that can be chosen: nothing more is changed"
}

# A new value for the directory `$2`, asked as `$1`, in `typed`: the line that is typed, whole,
# or the value as it is for an empty line.
edit() {
    if [ -n "$tui" ]; then
        cooked
        printf '\n  %s [%s]: ' "$1" "$(shown "$2")" >&4
        IFS= read -r line <&3 || [ -n "$line" ] || line=''
        raw
    else
        printf '  %s [%s]: ' "$1" "$(shown "$2")"
        answer || { line='' && say; }
    fi
    typed=$2
    [ -z "$line" ] || typed=$(whole "$line")
}

# The PATH of new terminals: put the program on it (`add`), take it off (`remove`), or say the
# directory that an `add` put there (`find`). Windows keeps the PATH of a user in the registry:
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
$goofi = $held | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_) } | Where-Object { Test-Path -LiteralPath ($_ + '\toolchain') } | Select-Object -First 1
if ($env:GOOFI_PATH_DO -eq 'find') { if ($goofi) { $text = [Text.Encoding]::UTF8.GetBytes([string]$goofi); [Console]::OpenStandardOutput().Write($text, 0, $text.Length) } } elseif (($kept -join ';') -ne ($held -join ';')) { try { $key.SetValue('Path', ($kept -join ';'), $kind); [Environment]::SetEnvironmentVariable('GOOFI_PATH_CHANGED', $null, 'User') } catch { exit 1 } }
POWERSHELL
            ) || {
                case $1 in
                    add) note "could not write the PATH of your user: add this directory to it: $dir" ;;
                    remove) note "could not write the PATH of your user: remove this directory from it: $dir" ;;
                esac
                return 0
            }
            [ "$1" != find ] || [ -z "$entry" ] || cygpath -u "$entry"
            ;;
        *)
            if [ "$1" = find ]; then
                LC_ALL=C sed -n 's/^case ":\$PATH:" in \*":\(.*\):"\*) ;; \*) export PATH=.* # goofi$/\1/p' "$HOME/.profile" 2> /dev/null | head -n 1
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
    [ $# = 0 ] || { say "usage: install.sh   (it takes no option: the head of the file says how it is answered)" >&2 && exit 2; }
    cyan='' green='' red='' dim='' off='' ok=+ no=x dot=-
    if [ -t 1 ] && [ -z "${NO_COLOR+set}" ] && [ "${TERM-}" != dumb ]; then
        cyan=$(printf '\033[1;36m') green=$(printf '\033[32m') red=$(printf '\033[1;31m')
        dim=$(printf '\033[2m') off=$(printf '\033[0m')
    fi
    # Windows by the terminal, else the locale: the rule of goofi's screen.
    case $(uname -s):${WT_SESSION-}${TERM_PROGRAM-}:${LC_ALL:-${LC_CTYPE:-${LANG-}}} in
        MINGW*::* | MSYS*::*) ;;
        Darwin* | MINGW* | MSYS* | *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) ok=✓ no=✗ dot=· ;;
    esac
    banner

    # Who answers. Lines of standard input, where it is no terminal and holds one: an agent or
    # a script. Else the person at the terminal, where one opens: its keys, on a screen that
    # stands in place. Else nobody, and each screen takes its row in brackets.
    return=$(printf '\r') escape=$(printf '\033') tui='' person='' cursor='' unpacked='' first=''
    user=$(whole "$HOME")
    if [ ! -t 0 ] && { IFS= read -r first || [ -n "$first" ]; } 2> /dev/null; then
        exec 3<&0
    else
        unset first
        exec 3< /dev/null
        if saved=$({ stty -g < /dev/tty; } 2> /dev/null); then
            exec 3< /dev/tty 4> /dev/tty
            person=1
            [ "${TERM-}" = dumb ] || tui=1
        fi
    fi
    trap 'cooked || :; [ -z "$unpacked" ] || rm -rf "$unpacked"' EXIT
    trap 'exit 1' HUP INT QUIT TERM

    # The goofi that is installed: the one that PATH finds, else the one that this script put
    # on the PATH of new terminals, else one in the default place. A goofi is a directory that
    # holds its toolchain: the rule of the program itself.
    found=$(command -v goofi 2> /dev/null) && found=$(dirname "$found") && [ -d "$found/toolchain" ] || found=$(on_path find)
    root=$(whole "${found:-$HOME/.local/share/goofi}")
    from=${GOOFI_FROM:-https://github.com/KairosHive/goofi/releases/latest/download}
    new=$(curl -fsSL --max-time 20 "$from/version" 2> /dev/null) || new=
    # What a person typed before the first screen stood is no answer to it.
    [ -z "$person" ] || { stty -icanon min 0 time 0 < /dev/tty && { dd bs=4096 count=1 <&3 > /dev/null 2>&1 || :; } && stty "$saved" < /dev/tty; }
    # Room for the tallest screen, and the place where each screen is drawn: a terminal keeps
    # with the place that it cuts a long line there.
    raw
    [ -z "$tui" ] || printf '\n\n\n\n\n\n\n\n\n\n\n\n\n\n%s' "$escape[14A${escape}7" >&4
    if [ -d "$root/toolchain" ]; then installed; else fresh; fi
}

# No goofi is installed: the settings of a new install, and the install.
fresh() {
    [ -n "$new" ] || fail "could not read $from/version"
    home=$(whole "$HOME/.goofi") old=''
    while :; do
        screen "  Install goofi $new" 3 "Program directory   $(shown "$root")" "Home directory      $(shown "$home")" Install Cancel
        case $choice in
            1)
                edit "The directory of the program" "$root"
                root=$typed
                # A goofi is there: the screen of an installed one, for that place.
                if [ -d "$root/toolchain" ]; then
                    installed
                    return
                fi
                cursor=1
                ;;
            2)
                edit "The home of goofi" "$home"
                home=$typed cursor=2
                ;;
            3) break ;;
            *) say "  Nothing changed." && exit 0 ;;
        esac
    done
    install
}

# The two places are goofi's own and apart, or nothing is changed: an update replaces the
# program directory and a removal takes both away. Neither is the root of a drive or holds the
# user's own home, as the system names the two, and neither holds the other.
apart() {
    mine=$(cd "$HOME" 2> /dev/null && pwd -P) || mine=$user
    for place in "$root" "$home"; do
        held=$(cd "$place" 2> /dev/null && pwd -P) || held=$place
        case $place in [A-Za-z]:/) fail "$place is a whole drive, not a directory of goofi's own" ;; esac
        case $mine/ in "${held%/}/"*) fail "$place holds your own home: it is not a directory of goofi's own" ;; esac
    done
    case $home/ in "$root"/*) fail "the home of goofi is in its program directory: $home" ;; esac
    case $root/ in "$home"/*) fail "the program directory is in the home of goofi: $root" ;; esac
}

# A goofi is installed in `root`: an update where the release page has a newer version, and a
# removal.
installed() {
    old=$(cat "$root/version" 2> /dev/null) || old='?'
    # Its home, as the install wrote it beside the program.
    home=$({ tr -d '\r' < "$root/home"; } 2> /dev/null) || home=''
    home=$(whole "${home:-$HOME/.goofi}")
    update="-Update      the release page does not answer"
    [ -z "$new" ] || update="-Update      $old is the newest version"
    [ -z "$new" ] || [ "$new" = "$old" ] || [ "$(printf '%s\n%s\n' "$old" "$new" | sort -V | tail -n 1)" != "$new" ] || update="Update to $new"
    case $update in -*) default=3 ;; *) default=1 ;; esac
    screen "  goofi $old is installed
    $dim$dot the program   $(shown "$root")$off
    $dim$dot its home      $(shown "$home")$off" "$default" "$update" Uninstall Cancel
    case $choice in
        1) install ;;
        2) remove ;;
        *) say "  Nothing changed." ;;
    esac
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
    [ -n "$old" ] || [ ! -e "$root" ] || fail "$root exists and is not a goofi: name another directory"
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

# Remove the goofi in `root`: the program, its place on PATH, and what goofi made in its home.
# The files of the user stay, unless the user says otherwise on the screen.
remove() {
    apart
    made=$home/runtime all=no
    while :; do
        # The user's files, where there are some.
        files="Remove my nodes, recordings and settings in $(shown "$home") too   $all"
        [ -d "$home" ] || files="-Remove my files too   $(shown "$home") holds none"
        screen "  Remove goofi $old
    $dim$dot the program   $(shown "$root"), and its place on PATH$off
    $dim$dot what goofi made in its home   $(shown "$made")$off
    $dim$dot stop goofi first, if it runs$off" 2 "$files" Uninstall Cancel
        case $choice in
            1) case $all in no) all=yes ;; *) all=no ;; esac && cursor=1 ;;
            2) break ;;
            *) say "  Nothing changed." && exit 0 ;;
        esac
    done
    cooked
    # Moved first, and whole: Windows refuses that for a goofi that runs, and nothing is removed.
    [ ! -e "$root.old" ] || fail "$root.old exists: remove it"
    mv "$root" "$root.old" || fail "could not remove $root: stop the goofi that runs from it"
    rm -rf "$root.old"
    on_path remove
    case $all in
        yes) rm -rf "$home" ;;
        *) rm -rf "$made" ;;
    esac
    step "goofi is removed"
    [ "$all" = yes ] || [ ! -d "$home" ] || note "your files stay in $(shown "$home")"
}

main "$@"
