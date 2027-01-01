#!/bin/sh
# Install goofi, update it, or remove it:
#
#   curl -fsSL https://github.com/KairosHive/goofi/releases/latest/download/install.sh | sh
#
# It finds the goofi that is installed, shows its plan and asks. With none it installs; with one
# it updates or removes. `sh -s -- -y` takes the plan as shown and asks nothing, and
# `sh -s -- --uninstall` removes. goofi is in two places. The program is the release's archive
# for this system, the distribution that `goofi-dist` wrote: this script unpacks it and puts its
# directory on the PATH of new terminals. The home is goofi's own: it makes what it needs there
# at its start, and this script starts nothing of goofi.
#
#   GOOFI_INSTALL  the directory of the program (default ~/.local/share/goofi)
#   GOOFI_HOME     goofi's home, which goofi reads too (default ~/.goofi)
#   GOOFI_FROM     the URL of release files, not the latest release's
set -eu

say() { printf '%s\n' "$*"; }
step() { say "  $green$ok$off $*"; }
note() { say "    $dim$dot $*$off"; }
fail() {
    say "  $red$no The installer stopped.$off" >&2
    say "    $red$*$off" >&2
    exit 1
}
# A path as the plan shows it: under the home, from `~`.
shown() { case $1 in "$HOME"/*) say "~${1#"$HOME"}" ;; *) say "$1" ;; esac; }

# `answer` is what the user types at `$1`, or `$2` for an empty line and under `-y`. The script
# itself may be the standard input, so the terminal is asked; the end of its input cancels.
ask() {
    answer=$2
    [ -z "$yes" ] || return 0
    printf '%s' "$1" > /dev/tty
    IFS= read -r answer < /dev/tty || { say && say "  Nothing changed." && exit 0; }
    case ${answer:=$2} in "~" | "~/"*) answer=$HOME${answer#"~"} ;; esac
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
    yes='' uninstall=''
    for arg in "$@"; do
        case $arg in
            -y | --yes) yes=1 ;;
            --uninstall) uninstall=1 ;;
            *) say "usage: install.sh [-y] [--uninstall]" >&2 && exit 2 ;;
        esac
    done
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

    [ -n "$yes" ] || (: < /dev/tty) 2> /dev/null || fail "no terminal to ask at: run it with -y to take the plan as shown"
    # The goofi that is installed, `found`: the one that PATH finds, else the one that this
    # script put on the PATH of new terminals, else one in the default place. A goofi is a
    # directory that holds its toolchain: the rule of the program itself. The plan is for the
    # place that the variable names, else for that goofi, else for the default place.
    found=$(command -v goofi 2> /dev/null) && found=$(dirname "$found") && [ -d "$found/toolchain" ] || found=$(on_path find)
    [ -n "$found" ] || [ ! -d "$HOME/.local/share/goofi/toolchain" ] || found=$HOME/.local/share/goofi
    root=${GOOFI_INSTALL:-${found:-$HOME/.local/share/goofi}} home=${GOOFI_HOME:-$HOME/.goofi}
    place
    if [ -n "$uninstall" ]; then remove; else plan; fi
}

# `root` and `home` as the rest reads them: `root` from the root of the system, neither with a
# slash at its end, and `old`, the version of the goofi in `root` where it holds one.
place() {
    root=${root%/} home=${home%/}
    case $root in /* | [A-Za-z]:*) ;; *) root=$PWD/$root ;; esac
    old=$([ -d "$root/toolchain" ] && cat "$root/version" 2> /dev/null) || old=
}

# Show what an install or an update does, and ask. The answer is to install, to remove or to stop.
plan() {
    case $(uname -s)-$(uname -m) in
        Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
        Darwin-arm64) target=aarch64-apple-darwin ;;
        MINGW*-x86_64 | MSYS*-x86_64) target=x86_64-pc-windows-msvc ;;
        *) fail "no build of goofi for $(uname -sm) yet: build it from source, https://github.com/KairosHive/goofi" ;;
    esac
    from=${GOOFI_FROM:-https://github.com/KairosHive/goofi/releases/latest/download}
    new=$(curl -fsSL "$from/version") || fail "could not read $from/version"
    while :; do
        case $old in
            '') say "  Install goofi $new" && first=Install second=Customize default=1 ;;
            "$new") say "  goofi $new is installed, and it is the newest." && first="Install it again" second=Uninstall default=3 ;;
            *) say "  goofi $old is installed. The newest is $new." && first=Update second=Uninstall default=1 ;;
        esac
        note "the program   $(shown "$root"), on the PATH of new terminals"
        note "its home      $(shown "$home"), which goofi fills at its first start"
        [ -z "${GOOFI_HOME-}" ] || note "GOOFI_HOME names that home: keep it set where goofi starts"
        [ -z "$old" ] || note "stop goofi first, if it runs"
        [ -n "$yes" ] || printf '\n  1) %s\n  2) %s\n  3) Cancel\n' "$first" "$second"
        ask "  Your choice [$default]: " "$default"
        case $answer:$second in
            1:*) break ;;
            2:Uninstall)
                say
                remove
                return
                ;;
            2:*)
                ask "    The directory of the program [$(shown "$root")]: " "$root"
                root=$answer
                place
                say
                ;;
            *) say "  Nothing changed." && exit 0 ;;
        esac
    done
    # Nothing that this installer did not make is replaced. The directory is written into a
    # shell's file and into PATH.
    case $root in *[\"\`\$\\\;]* | /*:*) fail "write the directory with no quote, dollar, semicolon, colon or backslash (on Windows, with /): $root" ;; esac
    [ -n "$old" ] || [ ! -e "$root" ] || fail "$root exists and is not a goofi: name another directory"
    [ ! -e "$root.new" ] && [ ! -e "$root.old" ] || fail "$root.new or $root.old exists: remove it, or name another directory"

    # Unpacked beside its place and moved there whole: a download that fails changes nothing.
    trap 'rm -rf "$root.new"' EXIT
    trap 'exit 1' INT TERM
    mkdir -p "$root.new" || fail "$root cannot be written"
    [ -t 2 ] && progress=--progress-bar || progress=-sS
    curl -fL "$progress" "$from/goofi-$target.tar.gz" | tar -xzof - -C "$root.new" || fail "could not fetch and unpack $from/goofi-$target.tar.gz"
    [ "$(cat "$root.new/version" 2> /dev/null)" = "$new" ] || fail "the archive at $from is not goofi $new"
    step "Fetched goofi $new"
    [ -z "$old" ] || mv "$root" "$root.old" || fail "could not replace $root: stop the goofi that runs from it"
    mv "$root.new" "$root" || { [ -z "$old" ] || mv "$root.old" "$root"; fail "could not write $root"; }
    rm -rf "$root.old"
    on_path add
    step "goofi $new is installed"
    [ "$(command -v goofi 2> /dev/null)" = "$root/goofi" ] && note "start it: goofi" || note "start it in a new terminal: goofi   (in this one: $(shown "$root/goofi"))"
    [ "$old" = "$new" ] || note "its first start makes its Python environments in $(shown "$home"): it needs the network"
}

# Remove goofi: the program, its place on PATH, and what goofi made in its home. The files of
# the user stay, unless the user says otherwise at the terminal. With no goofi in `root` it
# removes what one left, but not while another goofi is installed: the home is that one's.
remove() {
    made=$home/runtime
    if [ -z "$old" ] && { [ "${found:-$root}" != "$root" ] || { [ -z "$found" ] && [ ! -d "$made" ]; }; }; then
        say "  No goofi is installed in $(shown "$root")."
        exit 0
    fi
    say "  Remove goofi${old:+ $old}"
    [ -z "$old" ] || note "the program   $(shown "$root"), and its place on PATH"
    note "what goofi made in its home   $(shown "$made")"
    note "stop goofi first, if it runs"
    # Never a directory that holds the user's own home, however the variable spells it.
    all=n real=$(cd "$home" 2> /dev/null && pwd -P) || real=
    case $(cd "$HOME" && pwd -P)/ in
        "$real"/*) ;;
        *)
            ask "  Remove your files in $(shown "$home") too: your nodes, recordings and settings? [y/N]: " n
            all=$answer
            ;;
    esac
    # Moved first, and whole: Windows refuses that for a goofi that runs, and nothing is removed.
    if [ -n "$old" ]; then
        [ ! -e "$root.old" ] || fail "$root.old exists: remove it"
        mv "$root" "$root.old" || fail "could not remove $root: stop the goofi that runs from it"
        rm -rf "$root.old"
    fi
    on_path remove
    case $all in
        [Yy]*) rm -rf "$home" ;;
        *) rm -rf "$made" ;;
    esac
    step "goofi is removed"
    case $all in [Yy]*) ;; *) [ ! -d "$home" ] || note "your files stay in $(shown "$home")" ;; esac
}

main "$@"
