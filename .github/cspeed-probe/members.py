# members.py <archive a> <archive b>: how many members of the two `ar` archives are the same
# bytes. An archive has the GNU form (goofi-ar, GNU ar) or the BSD form (Apple's ar); a symbol
# table and a table of long names are no members.
import hashlib
import sys


def members(path):
    data = open(path, "rb").read()
    if not data.startswith(b"!<arch>\n"):
        raise SystemExit(f"{path} is not an archive")
    at, out = 8, []
    while at + 60 <= len(data):
        name = data[at:at + 16].decode("latin-1").rstrip()
        size = int(data[at + 48:at + 58])
        body = data[at + 60:at + 60 + size]
        at += 60 + size + size % 2
        if name in ("/", "//", "/SYM64/"):
            continue
        if name.startswith("#1/"):
            # BSD: the name is the first bytes of the body.
            n = int(name[3:])
            name, body = body[:n].rstrip(b"\0").decode("latin-1"), body[n:]
            if name.startswith("__.SYMDEF"):
                continue
        out.append(hashlib.sha256(body).hexdigest())
    return out


a, b = members(sys.argv[1]), members(sys.argv[2])
left = list(b)
same = 0
for m in a:
    if m in left:
        left.remove(m)
        same += 1
print(f"{same} of {len(a)} members are the same bytes ({len(b)} members in the other archive)")
