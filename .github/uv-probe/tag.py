"""The platform tag that the launcher file needs, read from the file itself.

    python tag.py LAUNCHER        prints the tag on the last line, the evidence before it

Linux: the newest GLIBC version among the symbols that the launcher binds strongly (a weak symbol,
such as pidfd_spawnp, does not stop the load where it is absent). macOS: the minimum system
version of LC_BUILD_VERSION. Windows: the processor.
"""

import platform
import re
import subprocess
import sys


def machine():
    m = platform.machine().lower()
    return {'amd64': 'x86_64', 'x86_64': 'x86_64', 'arm64': 'aarch64', 'aarch64': 'aarch64'}[m]


def main():
    launcher = sys.argv[1]
    if sys.platform.startswith('linux'):
        out = subprocess.run(['objdump', '-T', launcher], capture_output=True, text=True, check=True).stdout
        strong, weak = set(), set()
        for line in out.splitlines():
            found = re.search(r'\(GLIBC_(\d+)\.(\d+)(?:\.\d+)?\)\s+(\S+)', line)
            if found:
                version = (int(found.group(1)), int(found.group(2)))
                (weak if ' w ' in line[:20] else strong).add((version, found.group(3)))
        top = max(v for v, _ in strong)
        print(f'strong GLIBC symbols of the newest version {top}: {sorted(s for v, s in strong if v == top)}')
        if weak:
            print(f'weak GLIBC symbols: {sorted(f"{s}@{v[0]}.{v[1]}" for v, s in weak)}')
        print(f'manylinux_{top[0]}_{top[1]}_{machine()}')
    elif sys.platform == 'darwin':
        out = subprocess.run(['otool', '-l', launcher], capture_output=True, text=True, check=True).stdout
        minos = re.search(r'cmd LC_BUILD_VERSION.*?minos (\d+)\.(\d+)', out, re.S)
        major, minor = minos.group(1), minos.group(2)
        print(f'LC_BUILD_VERSION minos {major}.{minor}')
        arch = 'arm64' if machine() == 'aarch64' else 'x86_64'
        print(f'macosx_{major}_{minor}_{arch}')
    else:
        print('win_arm64' if machine() == 'aarch64' else 'win_amd64')


if __name__ == '__main__':
    main()
