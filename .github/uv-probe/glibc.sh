#!/usr/bin/env bash
# Which Linux systems take the launcher wheel, in containers: the wheel with the tag that tag.py
# reads from the launcher, and the BROKEN wheel with the same file under manylinux_2_17 (a tag
# that claims an older C library than the file needs). Five rounds each.
#
#   bash glibc.sh <work> <launcher> <tag> <static uv> <wheel.py>
#
# uv is the static musl build of the same release, so the same uv runs in every container.
set -u
work=$1 launcher=$2 tag=$3 uv=$4 wheel=$5
arch=${tag#manylinux_*_*_}
rm -rf "$work"
mkdir -p "$work/good" "$work/broken" "$work/bin"
cp "$uv" "$work/bin/uv"
python3 -I "$wheel" --launcher "$launcher" --version 1.0.0 --tag "$tag" --out "$work/good" >/dev/null
python3 -I "$wheel" --launcher "$launcher" --version 1.0.0 --tag "manylinux_2_17_$arch" --out "$work/broken" >/dev/null
echo "wheels: $(ls "$work/good") and, BROKEN, $(ls "$work/broken")"
bad=0
for image in ubuntu:24.04 ubuntu:22.04 debian:bullseye alpine:3.20; do
	name=uvp-$(echo "$image" | tr -c 'a-z0-9\n' '-')
	docker rm -f "$name" >/dev/null 2>&1
	if ! docker run -d --name "$name" --network host -v "$work:/w:ro" "$image" sleep 900 >/dev/null 2>"$work/docker.err"; then
		echo "[$image] did not start: $(tail -1 "$work/docker.err")"
		bad=1
		continue
	fi
	libc=$(docker exec "$name" sh -c 'ldd --version 2>&1 | head -1')
	echo "[$image] $(docker exec "$name" sh -c '. /etc/os-release; echo "$PRETTY_NAME"'), $libc"
	for form in good broken; do
		for _ in 1 2 3 4 5; do
			docker exec -e UV_TOOL_DIR=/tmp/t -e UV_TOOL_BIN_DIR=/tmp/b -e UV_CACHE_DIR=/tmp/c -e UV_PYTHON_INSTALL_DIR=/tmp/p -e UV_NO_PROGRESS=1 "$name" sh -c '
				rm -rf /tmp/t /tmp/b
				out=$(/w/bin/uv tool install goofi --no-index --find-links /w/'"$form"' --managed-python 2>&1); code=$?
				line="install exit=$code said: $(printf "%s" "$out" | grep -v "^ *$" | tail -1)"
				if [ -e /tmp/b/goofi ]; then
					run=$(/tmp/b/goofi --launcher-version 2>&1); c=$?; line="$line; --launcher-version exit=$c said: $(printf "%s" "$run" | tail -1)"
				fi
				echo "$line"' 2>&1 | sed "s|/tmp/b/goofi: ||"
		done | sort | uniq -c | sed "s|^ *|    [$image $form] x|"
	done
	docker rm -f "$name" >/dev/null 2>&1
done
exit $bad
