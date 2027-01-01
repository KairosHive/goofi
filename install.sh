#!/bin/sh
# Install goofi, update it, or remove it:
#
#   curl -fsSL https://github.com/KairosHive/goofi/releases/latest/download/install.sh | sh
#
# It finds the goofi that is installed and shows one screen. With none, the screen holds the
# settings of a new install: the directory of the program and goofi's home. With one, it
# offers an update, where the release page has a newer version, and a removal. Each row has a number. A person moves with the arrow keys and presses
# Enter, or types the number of a row and Enter. An agent or a script answers with the same
# numbers, one line for each answer, on standard input,
#
#   sh install.sh < answers
#
# and reads the same screens as plain text. It takes no option. With no terminal and no
# answers, each screen takes its default row: a new install and an update go ahead, and
# nothing is removed.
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
    say "  $red$no The installer stopped.$off" >&2
    say "    $red$*$off" >&2
    exit 1
}
# A path as a screen shows it and as the settings hold it: under the user's home, from `~`.
shown() { case $1 in "$HOME"/*) say "~${1#"$HOME"}" ;; *) say "$1" ;; esac; }

# The terminal takes one key at a time (`raw`), or a line that the person can correct (`cooked`).
# A long line is cut there and not wrapped, so a screen keeps its count of lines.
raw() { [ -z "$tui" ] || { stty -icanon -echo < /dev/tty && printf '\033[?7l'; }; }
cooked() { [ -z "$tui" ] || { stty "$saved" < /dev/tty && printf '\033[?7h'; }; }

# One key of the person or the agent, in `pressed`: `up`, `down`, `enter`, a digit, or `end`
# where the answers are over.
key() {
    pressed=$(
        dd bs=1 count=1 <&3 2> /dev/null
        echo .
    )
    pressed=${pressed%.}
    case $pressed in
        '') pressed=end ;;
        "$newline" | "$return") pressed=enter ;;
        "$escape")
            # An arrow is three bytes: the escape, a bracket and a letter.
            case $(dd bs=1 count=2 <&3 2> /dev/null) in '[A') pressed=up ;; '[B') pressed=down ;; *) pressed=other ;; esac
            ;;
    esac
}

# Show a screen and take the choice of one row, in `choice`. `$1` is its title, `$2` the row
# that Enter takes at the start and that the end of the answers takes, and each argument after
# them is a row: one that starts with `-` cannot be chosen. At a terminal the screen stands in
# place, and `erase` lines above it go first; as plain text it is printed again at each call.
screen() {
    title=$1 default=$2 && shift 2
    at=$default
    [ -z "$tui" ] || [ "$erase" = 0 ] || printf '\033[%dA\033[J' "$erase"
    say "  $title" && say
    block=$(($# + 3)) erase=0 drawn='' clear=${tui:+$escape[2K}
    while :; do
        [ -z "$tui" ] || [ -z "$drawn" ] || printf '\033[%dA' "$(($# + 1))"
        if [ -n "$tui" ] || [ -z "$drawn" ]; then
            number=0
            for row in "$@"; do
                number=$((number + 1))
                case $row in
                    -*) say "$clear    $dim$number  ${row#-}$off" ;;
                    *) [ -n "$tui" ] && [ "$number" = "$at" ] && say "$clear  $cyan> $number  $row$off" || say "$clear    $number  $row" ;;
                esac
            done
            [ -n "$tui" ] && say "$clear  ${dim}Arrow keys or a number, then Enter$off" || printf '  A number and Enter [%s]: ' "$default"
            drawn=1
        fi
        key
        case $pressed in
            up) [ "$at" -le 1 ] || at=$((at - 1)) ;;
            down) [ "$at" -ge $# ] || at=$((at + 1)) ;;
            [1-9]) [ "$pressed" -gt $# ] || at=$pressed ;;
            end) at=$default ;;
        esac
        case $pressed in
            enter | end)
                eval "row=\${$at}"
                case $row in
                    -*) [ "$pressed" = enter ] || fail "the answers ended at a row that cannot be chosen: ${row#-}" ;;
                    *) choice=$at && break ;;
                esac
                ;;
        esac
    done
    [ -n "$tui" ] || say "$choice"
}

# A new value for `$2`, asked as `$1`, in `typed`: the line that is typed, or the value as it
# is for an empty line. A `~` at its start is the user's home.
edit() {
    cooked
    printf '  %s [%s]: ' "$1" "$(shown "$2")"
    IFS= read -r typed <&3 || typed=
    [ -n "$tui" ] || say "$typed"
    raw
    case ${typed:=$2} in "~" | "~/"*) typed=$HOME${typed#"~"} ;; esac
    erase=$((block + 1))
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
    [ $# = 0 ] || { say "usage: install.sh   (it takes no option: see the head of the file)" >&2 && exit 2; }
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

    # The answers come from the terminal where this script shows its screens on one, and else
    # from standard input. A terminal that can move its cursor shows a screen in place.
    newline='
' return=$(printf '\r') escape=$(printf '\033') tui='' erase=0 block=0 unpacked=''
    exec 3<&0
    if [ -t 1 ] && (: < /dev/tty) 2> /dev/null; then
        exec 3< /dev/tty
        [ "${TERM-}" = dumb ] || { saved=$(stty -g < /dev/tty) && tui=1; }
    fi
    trap 'cooked; [ -z "$unpacked" ] || rm -rf "$unpacked"' EXIT
    trap 'exit 1' INT TERM
    raw

    # The goofi that is installed: the one that PATH finds, else the one that this script put
    # on the PATH of new terminals, else one in the default place. A goofi is a directory that
    # holds its toolchain: the rule of the program itself.
    found=$(command -v goofi 2> /dev/null) && found=$(dirname "$found") && [ -d "$found/toolchain" ] || found=$(on_path find)
    root=${found:-$HOME/.local/share/goofi}
    place
    from=${GOOFI_FROM:-https://github.com/KairosHive/goofi/releases/latest/download}
    new=$(curl -fsSL "$from/version" 2> /dev/null) || new=
    if [ -n "$old" ]; then installed; else fresh; fi
}

# `root` as the rest reads it: from the root of the system, with no slash at its end. And
# `old`, the version of the goofi in it where it holds one.
place() {
    root=${root%/}
    case $root in /* | [A-Za-z]:*) ;; *) root=$PWD/$root ;; esac
    old=$([ -d "$root/toolchain" ] && cat "$root/version" 2> /dev/null) || old=
}

# No goofi is installed: the settings of a new install, and the install.
fresh() {
    [ -n "$new" ] || fail "could not read $from/version"
    home=${GOOFI_HOME:-$HOME/.goofi}
    while :; do
        screen "Install goofi $new" 3 "Program directory   $(shown "$root")" "Home directory      $(shown "$home")" Install Cancel
        case $choice in
            1)
                edit "The directory of the program" "$root"
                root=$typed
                place
                # A goofi is there: the screen of an installed one, for that place.
                if [ -n "$old" ]; then
                    installed
                    return
                fi
                ;;
            2)
                edit "The home of goofi" "$home"
                home=${typed%/}
                ;;
            3) break ;;
            *) say "  Nothing changed." && exit 0 ;;
        esac
    done
    install
}

# A goofi is installed in `root`: an update where the release page has a newer version, and a
# removal.
installed() {
    # Its home, as the install wrote it beside the program: a `~` at its start is the user's home.
    home=$(cat "$root/home" 2> /dev/null) || home='~/.goofi'
    case $home in "~" | "~/"*) home=$HOME${home#"~"} ;; esac
    update="-Update      the release page does not answer"
    [ -z "$new" ] || update="-Update      $old is the newest version"
    [ -z "$new" ] || [ "$new" = "$old" ] || [ "$(printf '%s\n%s\n' "$old" "$new" | sort -V | tail -n 1)" != "$new" ] || update="Update to $new"
    case $update in -*) default=3 ;; *) default=1 ;; esac
    say "  goofi $old is installed"
    note "the program   $(shown "$root")"
    note "its home      $(shown "$home")"
    say
    screen "Update or remove it" "$default" "$update" Uninstall Cancel
    case $choice in
        1) install ;;
        2) remove ;;
        *) say "  Nothing changed." ;;
    esac
}

# Fetch goofi `new` and put it in `root`, in the place of the goofi `old` where one is there.
install() {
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
    shown "$home" > "$root.new/home"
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
    made=$home/runtime all=no
    say
    say "  Remove goofi $old"
    note "the program   $(shown "$root"), and its place on PATH"
    note "what goofi made in its home   $(shown "$made")"
    note "stop goofi first, if it runs"
    say
    # Never a directory that holds the user's own home, however the settings spell it.
    real=$(cd "$home" 2> /dev/null && pwd -P) || real=
    while :; do
        case $(cd "$HOME" && pwd -P)/ in
            "$real"/*) files="-Remove my files too   not offered for $(shown "$home")" ;;
            *) files="Remove my nodes, recordings and settings in $(shown "$home") too   $all" ;;
        esac
        screen "Your files" 2 "$files" Uninstall Cancel
        case $choice in
            1)
                case $all in no) all=yes ;; *) all=no ;; esac
                erase=$block
                ;;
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
