#!/bin/sh
# Inside a container, as root: what the image has, the test-only setup, and the user.
uid=$1
have=""
for t in curl wget tar gzip sha256sum mktemp; do command -v "$t" >/dev/null 2>&1 && have="$have $t"; done
missing=""
if [ ! -e /lib/ld-musl-x86_64.so.1 ]; then
	for t in curl tar gzip; do command -v "$t" >/dev/null 2>&1 || missing="$missing $t"; done
fi
if [ -n "$missing" ]; then
	if command -v apt-get >/dev/null; then apt-get update -qq >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq $missing ca-certificates >/dev/null 2>&1
	elif command -v dnf >/dev/null; then dnf install -y -q $missing >/dev/null 2>&1
	elif command -v pacman >/dev/null; then pacman -Sy --noconfirm $missing >/dev/null 2>&1
	elif command -v zypper >/dev/null; then zypper -q -n install $missing >/dev/null 2>&1
	fi
fi
echo "gu:x:$uid:$uid::/home/gu:/bin/sh" >>/etc/passwd
echo "gu:x:$uid:" >>/etc/group
mkdir -p /home/gu
chown "$uid:$uid" /home/gu
echo "tools in the image:$have; installed for the test:${missing:- nothing}; user uid $uid"
