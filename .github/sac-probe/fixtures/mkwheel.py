"""A wheel that carries one native library: `mkwheel.py <library> <directory>`."""
import base64
import hashlib
import os
import sys
import zipfile

library, directory = sys.argv[1], sys.argv[2]
name, version = "freshpkg", "0.0.1"
info = f"{name}-{version}.dist-info"
with open(library, "rb") as source:
    files = {
        f"{name}/__init__.py": b"",
        f"{name}/{os.path.basename(library)}": source.read(),
        f"{info}/METADATA": f"Metadata-Version: 2.1\nName: {name}\nVersion: {version}\n".encode(),
        f"{info}/WHEEL": b"Wheel-Version: 1.0\nGenerator: probe\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
    }


def digest(data):
    return base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()


record = "".join(f"{path},sha256={digest(data)},{len(data)}\n" for path, data in files.items()) + f"{info}/RECORD,,\n"
os.makedirs(directory, exist_ok=True)
with zipfile.ZipFile(os.path.join(directory, f"{name}-{version}-py3-none-any.whl"), "w", zipfile.ZIP_DEFLATED) as wheel:
    for path, data in files.items():
        wheel.writestr(path, data)
    wheel.writestr(f"{info}/RECORD", record)
print(f"wrote {name}-{version}-py3-none-any.whl with {os.path.basename(library)}")
