"""The platform tag that the launcher file needs, read from the file itself.

    python tag.py LAUNCHER        prints the tag on the last line, the evidence before it

Linux: the newest GLIBC version need of the launcher without the weak flag. macOS: the minimum
system version of the file. Windows: the processor.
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
        # The version needs of the file: a need with the WEAK flag (0x02) does not stop the load
        # where the C library lacks it; any other need does. The binding of a symbol does not
        # decide this (round 15, run 48813591609: the same weak symbols, a need of GLIBC_2.39
        # without the flag on the Arm build, and the launcher did not start on glibc 2.35).
        out = subprocess.run(['objdump', '-p', launcher], capture_output=True, text=True, check=True).stdout
        needs = re.findall(r'^\s+0x[0-9a-f]+ (0x[0-9a-f]+) \d+ GLIBC_(\d+)\.(\d+)', out, re.M)
        hard = [(int(a), int(b)) for flags, a, b in needs if not int(flags, 16) & 0x2]
        weak = sorted({f'{a}.{b}' for flags, a, b in needs if int(flags, 16) & 0x2})
        top = max(hard)
        print(f'GLIBC version needs without the weak flag, the newest: {top[0]}.{top[1]}; with the weak flag: {weak or "none"}')
        print(f'manylinux_{top[0]}_{top[1]}_{machine()}')
    elif sys.platform == 'darwin':
        out = subprocess.run(['otool', '-l', launcher], capture_output=True, text=True, check=True).stdout
        found = re.search(r'cmd LC_BUILD_VERSION\n.*?minos (\d+)\.(\d+)', out, re.S) or re.search(r'cmd LC_VERSION_MIN_MACOSX\n.*?version (\d+)\.(\d+)', out, re.S)
        major, minor = found.group(1), found.group(2)
        print(f'minimum macOS of the file (LC_BUILD_VERSION or LC_VERSION_MIN_MACOSX): {major}.{minor}')
        arch = 'arm64' if machine() == 'aarch64' else 'x86_64'
        print(f'macosx_{major}_{minor}_{arch}')
    else:
        print('win_arm64' if machine() == 'aarch64' else 'win_amd64')


if __name__ == '__main__':
    main()
