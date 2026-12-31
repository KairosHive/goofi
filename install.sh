#!/bin/sh
# Install goofi, or update the goofi that is installed:
#
#   curl -fsSL https://github.com/KairosHive/goofi/releases/latest/download/install.sh | sh
#
# It shows its plan and asks: proceed, customize or cancel. `sh -s -- -y` takes the plan as
# shown and asks nothing. It unpacks the release's archive for this system, the distribution that
# `goofi-dist` wrote, and writes one command that starts it. It starts nothing of goofi, which
# makes what it needs in `~/.goofi` at its own start, and it changes nothing else: to remove
# goofi, delete the two paths the plan names.
#
#   GOOFI_INSTALL  the directory of the program (default ~/.local/share/goofi)
#   GOOFI_BIN      the directory of the command (default ~/.local/bin, or ~/bin if PATH has it)
#   GOOFI_FROM     the URL of release files, not the latest release's
set -eu

say() { printf '%s\n' "$*"; }
step() { say "  $green$ok$off $*"; }
note() { say "    $dim$dot $*$off"; }
fail() {
    say "  $red$no The installer stopped: goofi is as it was.$off" >&2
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
# The directory that the command `$1` starts goofi from, if this installer wrote it.
launched() { sed -n 's|^exec "\(.*\)/goofi" "\$@"$|\1|p' "$1" 2> /dev/null; }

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
    yes=
    for arg in "$@"; do
        case $arg in
            -y | --yes) yes=1 ;;
            *) say "usage: install.sh [-y]" >&2 && exit 2 ;;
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
    case $(uname -s)-$(uname -m) in
        Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
        Darwin-arm64) target=aarch64-apple-darwin ;;
        MINGW*-x86_64 | MSYS*-x86_64) target=x86_64-pc-windows-msvc ;;
        *) fail "no build of goofi for $(uname -sm) yet: build it from source, https://github.com/KairosHive/goofi" ;;
    esac
    from=${GOOFI_FROM:-https://github.com/KairosHive/goofi/releases/latest/download}
    new=$(curl -fsSL "$from/version") || fail "could not read $from/version"

    # The goofi that is installed: the one that the command starts, on PATH or in its default
    # place, else one in the default place.
    bin=$HOME/.local/bin
    case :$PATH: in *":$bin:"*) ;; *":$HOME/bin:"*) bin=$HOME/bin ;; esac
    for command in "$(command -v goofi 2> /dev/null)" "$bin/goofi"; do
        held=$(launched "$command") && [ -n "$held" ] && bin=$(dirname "$command") && break
    done
    root=${GOOFI_INSTALL:-${held:-$HOME/.local/share/goofi}} bin=${GOOFI_BIN:-$bin}

    while :; do
        root=${root%/} bin=${bin%/}
        # A goofi by the rule of the program itself: the directory that holds its toolchain.
        old=$([ -d "$root/toolchain" ] && cat "$root/version" 2> /dev/null) || old=
        case $old in
            '') say "  Install goofi $new" && default=1 ;;
            "$new") say "  goofi $new is installed. Install it again?" && default=3 ;;
            *) say "  Replace goofi $old with $new" && default=1 ;;
        esac
        note "the program   $(shown "$root")"
        note "the command   $(shown "$bin/goofi")"
        note "your files    ~/.goofi, which this leaves as they are"
        [ -z "$old" ] || note "stop goofi first, if it runs"
        [ -n "$yes" ] || printf '\n  1) Proceed\n  2) Customize\n  3) Cancel\n'
        ask "  Your choice [$default]: " "$default"
        case $answer in
            1) break ;;
            2)
                ask "    The directory of the program [$(shown "$root")]: " "$root" && root=$answer
                ask "    The directory of the command [$(shown "$bin")]: " "$bin" && bin=$answer
                say
                ;;
            *) say "  Nothing changed." && exit 0 ;;
        esac
    done
    case $root in /* | [A-Za-z]:*) ;; *) root=$PWD/$root ;; esac
    case $bin in /* | [A-Za-z]:*) ;; *) bin=$PWD/$bin ;; esac
    # Nothing that this installer did not make is replaced or removed.
    case $root in *[\"\`\$\\]*) fail "write the directory with no quote, dollar or backslash (on Windows, with /): $root" ;; esac
    [ -n "$old" ] || [ ! -e "$root" ] || fail "$root exists and is not a goofi: name another directory"
    [ ! -e "$root.new" ] && [ ! -e "$root.old" ] || fail "$root.new or $root.old exists: remove it, or name another directory"
    { [ ! -e "$bin/goofi" ] && [ ! -L "$bin/goofi" ]; } || [ -n "$(launched "$bin/goofi")" ] || fail "$bin/goofi exists and is not this installer's: name another directory"
    case $bin/goofi/ in "$root"/*) false ;; esac && mkdir -p "$bin" && [ -w "$bin" ] || fail "the command cannot be written in $bin"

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
    printf '#!/bin/sh\nexec "%s/goofi" "$@"\n' "$root" > "$bin/goofi"
    chmod +x "$bin/goofi"
    step "goofi $new is installed"
    [ "$(launched "$(command -v goofi 2> /dev/null)")" = "$root" ] && note "start it: goofi" || note "start it: $(shown "$bin/goofi")   (your PATH does not find it)"
    [ "$old" = "$new" ] || note "its first start makes its Python environments in ~/.goofi: it needs the network"
}

main "$@"
