#!/bin/bash
# The release program of Linux in containers of five distributions with no development package:
# does it start headless and answer `session status`? First as the image is, then with the audio
# runtime libraries of the distribution (no -dev package). The install root is mounted at
# /opt/goofi, another path than the one it was built at. One home for each distribution and
# form: the first run is a first start, the four after it find the runtime that it made.
#
#   distros.sh <install root> <work dir>
set -u
root="$1"
work="$2"
inner='
export HOME=/h PATH=/usr/bin:/bin
P=$(ls -d /opt/goofi/versions/*/goofi | head -1)
$P --headless --port 8790 >/h/log 2>&1 &
pid=$!
n=0
stale=0
while [ $n -lt 1200 ]; do
    if $P session status >/h/status 2>&1; then
        id=$(sed -n "s/.*\"instance_id\": *\"\([^\"]*\)\".*/\1/p" /h/status | head -1)
        if [ -n "$id" ] && ! grep -qx "$id" /h/ids 2>/dev/null; then
            echo "$id" >>/h/ids
            echo "ANSWERED after $n s (a new instance; stale answers before it: $stale)"; kill $pid; wait $pid; exit 0
        fi
        stale=$((stale + 1))
    fi
    if ! kill -0 $pid 2>/dev/null; then echo "ENDED: $(tail -4 /h/log | tr "\n" " ")"; exit 1; fi
    sleep 1
    n=$((n + 1))
done
echo TIMEOUT
exit 2'
missing='ldd /opt/goofi/versions/*/goofi | grep "not found" || echo "ldd: every library found"'
# A package with native code on each tier, imported by the tree's own interpreter.
imports='export HOME=/h PATH=/usr/bin:/bin
for pair in "python-ft:import numpy, scipy" "python-gil:import numpy, cv2, torch"; do
    py=$(ls -d /opt/goofi/components/${pair%%:*}-*/bin/python | head -1)
    if out=$($py -c "${pair#*:}" 2>&1); then echo "IMPORT ${pair%%:*} (${pair#*:}): ok"
    else echo "IMPORT ${pair%%:*} (${pair#*:}): FAIL :: $(echo "$out" | tail -1)"; fi
done'
for pair in \
    'ubuntu:24.04|apt-get update -qq && apt-get install -y -qq libasound2t64 libjack-jackd2-0 >/dev/null' \
    'debian:12|apt-get update -qq && apt-get install -y -qq libasound2 libjack-jackd2-0 >/dev/null' \
    'fedora:42|dnf install -y -q alsa-lib pipewire-jack-audio-connection-kit-libs >/dev/null' \
    'archlinux:latest|pacman -Sy --noconfirm -q alsa-lib jack2 >/dev/null' \
    'opensuse/tumbleweed|zypper -n -q in libasound2 libjack0 >/dev/null'; do
    image="${pair%%|*}"
    libs="${pair#*|}"
    name="$(echo "$image" | tr ':/' '--')"
    docker pull -q "$image" >/dev/null
    for form in bare audio-libs; do
        h="$work/distro-$name-$form"
        rm -rf "$h"
        mkdir -p "$h"
        prep=true
        [ "$form" = audio-libs ] && prep="$libs"
        echo "==== $image, $form ===="
        docker run --rm -v "$root":/opt/goofi -v "$h":/h "$image" sh -c "$prep; head -1 /etc/os-release; $missing"
        docker run --rm -v "$root":/opt/goofi -v "$h":/h "$image" sh -c "$prep; $imports" 2>&1 | sed "s|^IMPORT|DISTRO-IMPORT $image $form|"
        for run in 1 2 3 4 5; do
            said="$(docker run --rm -v "$root":/opt/goofi -v "$h":/h "$image" sh -c "$prep; $inner" 2>&1 | tail -1)"
            echo "DISTRO $image $form run=$run :: $said"
        done
    done
done
