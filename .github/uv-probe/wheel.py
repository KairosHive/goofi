"""Pack the goofi launcher into a wheel for one platform tag: one step, the Python standard library only.

    python wheel.py --launcher PATH --version V --tag PLATFORM --out DIR [--entry-point]

A wheel is a zip archive with `WHEEL`, `METADATA` and `RECORD` in `<name>-<v>.dist-info/`. The
launcher goes in `<name>-<v>.data/scripts/`, the form of the `ruff` and `uv` wheels: an installer
copies it into the scripts folder of the environment as it is, and adds no Python entry point.

--entry-point makes the BROKEN form: the same launcher as package data, behind a console script
that the installer writes (`goofi = goofi_door:main`). The file in the scripts folder is then the
installer's own launcher, not the launcher of the release.

The archive is the same bytes for the same input: fixed times, a fixed order.
"""

import argparse
import base64
import hashlib
import os
import zipfile

NAME = 'goofi'
STAMP = (2026, 12, 1, 0, 0, 0)

DOOR = '''"""The BROKEN form: a Python entry point in front of the launcher."""
import os
import subprocess
import sys


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    launcher = os.path.join(here, 'bin', 'goofi.exe' if os.name == 'nt' else 'goofi')
    if os.name == 'nt':
        sys.exit(subprocess.call([launcher] + sys.argv[1:]))
    os.execv(launcher, [launcher] + sys.argv[1:])
'''


def digest(data):
    return 'sha256=' + base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b'=').decode()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--launcher', required=True)
    parser.add_argument('--version', required=True)
    parser.add_argument('--tag', required=True, help='the platform tag, e.g. manylinux_2_17_x86_64')
    parser.add_argument('--out', required=True)
    parser.add_argument('--entry-point', action='store_true')
    args = parser.parse_args()

    exe = '.exe' if args.tag.startswith('win') else ''
    with open(args.launcher, 'rb') as f:
        launcher = f.read()
    dist = f'{NAME}-{args.version}'
    info = f'{dist}.dist-info'
    files = []  # (path in the archive, bytes, mode)
    if args.entry_point:
        files.append(('goofi_door/__init__.py', DOOR.encode(), 0o644))
        files.append((f'goofi_door/bin/goofi{exe}', launcher, 0o755))
        files.append((f'{info}/entry_points.txt', b'[console_scripts]\ngoofi = goofi_door:main\n', 0o644))
    else:
        files.append((f'{dist}.data/scripts/goofi{exe}', launcher, 0o755))
    metadata = f'Metadata-Version: 2.1\nName: {NAME}\nVersion: {args.version}\nSummary: The goofi launcher\nLicense: AGPL-3.0-only\n'
    files.append((f'{info}/METADATA', metadata.encode(), 0o644))
    wheel = f'Wheel-Version: 1.0\nGenerator: goofi wheel.py\nRoot-Is-Purelib: false\nTag: py3-none-{args.tag}\n'
    files.append((f'{info}/WHEEL', wheel.encode(), 0o644))
    record = ''.join(f'{path},{digest(data)},{len(data)}\n' for path, data, _ in files) + f'{info}/RECORD,,\n'
    files.append((f'{info}/RECORD', record.encode(), 0o644))

    os.makedirs(args.out, exist_ok=True)
    out = os.path.join(args.out, f'{dist}-py3-none-{args.tag}.whl')
    with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED) as z:
        for path, data, mode in files:
            entry = zipfile.ZipInfo(path, STAMP)
            entry.external_attr = (0o100000 | mode) << 16
            entry.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(entry, data)
    print(out)


if __name__ == '__main__':
    main()
