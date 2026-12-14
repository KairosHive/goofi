# members.py [--code] <archive a> <archive b>: how many members of the two `ar` archives are the
# same bytes. An archive has the GNU form (goofi-ar, GNU ar), the BSD form (Apple's ar) or the
# form of `lib.exe`; a symbol table and a table of long names are no members.
# --code: a COFF member is the bytes of its code sections alone. The objects of two `cl.exe`
# calls differ outside the code: each names its own path and its own flags.
import hashlib
import struct
import sys


def code(body):
    """The raw bytes of the code sections of a COFF object, or the whole body."""
    if len(body) < 20 or struct.unpack_from("<H", body)[0] not in (0x8664, 0xAA64):
        return body
    count, optional = struct.unpack_from("<H", body, 2)[0], struct.unpack_from("<H", body, 16)[0]
    out = b""
    for i in range(count):
        at = 20 + optional + 40 * i
        size, offset = struct.unpack_from("<II", body, at + 16)
        flags = struct.unpack_from("<I", body, at + 36)[0]
        if flags & 0x20 and offset:
            out += body[offset:offset + size]
    return out


def members(path, part):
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
        out.append(hashlib.sha256(part(body)).hexdigest())
    return out


args = [a for a in sys.argv[1:] if a != "--code"]
part = code if "--code" in sys.argv else (lambda body: body)
a, b = members(args[0], part), members(args[1], part)
left = list(b)
same = 0
for m in a:
    if m in left:
        left.remove(m)
        same += 1
what = "have the same code bytes" if "--code" in sys.argv else "are the same bytes"
print(f"{same} of {len(a)} members {what} ({len(b)} members in the other archive)")
