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
#   GOOFI_FROM     the URL of a release's files, not the latest release
set -eu

say() { printf '%s\n' "$*"; }
step() { say "  $green$ok$off $*"; }
note() { say "    $dim$dot $*$off"; }
fail() {
    say "  $red$no The installer stopped: nothing changed.$off" >&2
    say "    $red$*$off" >&2
    exit 1
}
# A path as the plan shows it: under the home, from `~`.
shown() {
    case $1 in
        "$HOME"/*) say "~${1#"$HOME"}" ;;
        *) say "$1" ;;
    esac
}

# The answer to `$1` typed at the terminal, or `$2` for an empty line and under `-y`. The script
# itself may be the standard input, so the terminal is asked.
ask() {
    answer=
    if [ -z "$yes" ]; then
        printf '%s' "$1" > /dev/tty
        IFS= read -r answer < /dev/tty || answer=
    fi
    case ${answer:-$2} in
        "~/"*) say "$HOME/${answer#"~/"}" ;;
        *) say "${answer:-$2}" ;;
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
    yes=
    for arg in "$@"; do
        case $arg in
            -y | --yes) yes=1 ;;
            *) say "usage: install.sh [-y]" >&2 && exit 2 ;;
        esac
    done
    cyan='' green='' red='' dim='' off='' ok=+ no=x dot=-
    if [ -t 1 ] && [ -z "${NO_COLOR-}" ]; then
        cyan=$(printf '\033[1;36m') green=$(printf '\033[32m') red=$(printf '\033[1;31m')
        dim=$(printf '\033[2m') off=$(printf '\033[0m')
    fi
    case $(uname -s)${LC_ALL:-${LC_CTYPE:-${LANG-}}} in
        Darwin* | *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) ok=✓ no=✗ dot=· ;;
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

    # The goofi that is installed: the one the command on PATH starts, else one in the default place.
    root=${GOOFI_INSTALL:-$HOME/.local/share/goofi}
    bin=${GOOFI_BIN-}
    command=$(command -v goofi 2> /dev/null) || command=
    held=$(sed -n 's|^exec "\(.*\)/goofi" "\$@"$|\1|p' "$command" 2> /dev/null) || held=
    if [ -z "${GOOFI_INSTALL-}" ] && [ -n "$held" ]; then
        root=$held bin=${bin:-$(dirname "$command")}
    fi
    case :$PATH: in
        *":$HOME/.local/bin:"*) bin=${bin:-$HOME/.local/bin} ;;
        *":$HOME/bin:"*) bin=${bin:-$HOME/bin} ;;
        *) bin=${bin:-$HOME/.local/bin} ;;
    esac

    while :; do
        old=$(cat "$root/version" 2> /dev/null) || old=
        case $old in
            '') say "  Install goofi $new" && default=1 ;;
            "$new") say "  goofi $new is installed, and it is the latest. Install it again?" && default=3 ;;
            *) say "  Update goofi $old to $new" && default=1 ;;
        esac
        note "the program   $(shown "$root")"
        note "the command   $(shown "$bin/goofi")"
        note "your files    ~/.goofi, which this leaves as they are"
        [ -z "$old" ] || note "stop goofi first, if it runs"
        [ -n "$yes" ] || printf '\n  1) Proceed\n  2) Customize\n  3) Cancel\n'
        case $(ask "  Your choice [$default]: " "$default") in
            1) break ;;
            2)
                root=$(ask "    The directory of the program [$(shown "$root")]: " "$root")
                bin=$(ask "    The directory of the command [$(shown "$bin")]: " "$bin")
                say
                ;;
            *) say "  Nothing changed." && exit 0 ;;
        esac
    done
    case $root in /* | [A-Za-z]:*) ;; *) root=$PWD/$root ;; esac
    case $bin in /* | [A-Za-z]:*) ;; *) bin=$PWD/$bin ;; esac
    [ -n "$old" ] || [ ! -e "$root" ] || fail "$root exists and is not a goofi: name another directory"
    [ ! -e "$bin/goofi" ] || grep -q '^exec ".*/goofi" "\$@"$' "$bin/goofi" || fail "$bin/goofi exists and is not this installer's: name another directory"

    # Unpacked beside its place and moved there whole: a download that fails changes nothing.
    trap 'rm -rf "$root.new"' EXIT
    rm -rf "$root.new" && mkdir -p "$root.new"
    [ -t 2 ] && progress=--progress-bar || progress=-sS
    curl -fL "$progress" "$from/goofi-$target.tar.gz" | tar -xzf - -C "$root.new" || fail "could not fetch and unpack $from/goofi-$target.tar.gz"
    [ "$(cat "$root.new/version" 2> /dev/null)" = "$new" ] || fail "the archive at $from is not goofi $new"
    step "Fetched goofi $new"
    if [ -n "$old" ]; then
        rm -rf "$root.old"
        mv "$root" "$root.old" || fail "could not replace $root: stop the goofi that runs from it"
    fi
    mv "$root.new" "$root" || { [ -z "$old" ] || mv "$root.old" "$root"; fail "could not write $root"; }
    rm -rf "$root.old"
    mkdir -p "$bin" && printf '#!/bin/sh\nexec "%s/goofi" "$@"\n' "$root" > "$bin/goofi"
    chmod +x "$bin/goofi"
    step "goofi $new is installed"
    case :$PATH: in
        *":$bin:"*) note "start it: goofi" ;;
        *) note "start it: $(shown "$bin/goofi")   ($(shown "$bin") is not on your PATH)" ;;
    esac
    note "its first start makes its Python environments in ~/.goofi"
}

main "$@"
