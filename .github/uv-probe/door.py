"""The uv door of the update prototype, measured on one runner. Python standard library only.

    python door.py --part facts|cycle|emulation --bins DIR --key KEY --wheel-tool WHEEL_PY --uv UV --work DIR
                   [--launcher FILE] [--break DEFECT]

--bins holds the launcher (`goofi`), the version program (`goofi-app`) and `mkrelease`, built from
the prototype with the round 16 change (doors-probe/update-r16.patch), the `faults` feature and
GOOFI_MANIFEST_URL=http://127.0.0.1:<port>/dist/manifest.json. --launcher packs another launcher
in the wheel (the x64 launcher on Windows on Arm). --break switches a defect on in every goofi
that the script starts (`GOOFI_UPDATE_BREAK`): the form before round 16.

facts  Task 1: what each installer puts where, from the wheel of the launcher: `uv tool install`,
       `uvx --from`, `pip install`, `pipx install`; and the BROKEN form, the launcher behind a
       Python entry point. Five rounds of each form.
cycle  Task 2: the door cycle, five times: install, first run, update by the button, `uv tool
       upgrade` while goofi serves, a start after it, `uv tool install --force`, `uv tool
       uninstall` while goofi serves, what stays, goofi's uninstall op and then uv's, install
       again. --broken puts the install root inside the tool environment (the BROKEN control).
emulation  Task 3 of round 16: with the x64 launcher on Windows on Arm, which processor each
       program file and process has, how much processor time the launcher takes while goofi
       serves, and how long a start of each launcher takes. Five rounds.

Each round prints one line; the lines of five rounds are counted. A `must` names what the five
lines must be; the script ends with 1 when one is not. Every process that this script starts is
stopped by its pid.
"""

import argparse
import hashlib
import http.server
import json
import os
import platform
import shutil
import socketserver
import stat
import subprocess
import sys
import threading
import time
import urllib.request

WINDOWS = os.name == 'nt'
MAC = sys.platform == 'darwin'
EXE = '.exe' if WINDOWS else ''
PORT = 28911  # the port that GOOFI_MANIFEST_URL names
GPORT = 28932  # the port goofi serves on
BAD = []


def say(text=''):
    print(text, flush=True)


def sha(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for block in iter(lambda: f.read(1 << 16), b''):
            h.update(block)
    return h.hexdigest()


def run(cmd, env=None, timeout=300, cwd=None):
    """One command to its end: (exit code, what it printed). A command that hangs is stopped."""
    try:
        p = subprocess.run(cmd, env=env, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, timeout=timeout)
        return p.returncode, p.stdout.decode('utf-8', 'replace').strip()
    except subprocess.TimeoutExpired as e:
        return 'timeout', (e.stdout or b'').decode('utf-8', 'replace').strip()
    except OSError as e:
        return 'refused', str(e)


def last(text, n=1):
    lines = [line.strip() for line in text.splitlines() if line.strip() and 'UV_NATIVE_TLS' not in line]
    return ' / '.join(lines[-n:]) if lines else '(nothing)'


def five(label, rounds, must=None):
    """Five rounds of one course: each distinct line with its count."""
    say(f'---- {label} ----')
    lines = []
    for i in range(1, 6):
        line = rounds(i)
        lines.append(line)
        if i == 1:
            say(f'    round 1: {line}')
    counted = {}
    for line in lines:
        counted[line] = counted.get(line, 0) + 1
    for line, n in sorted(counted.items(), key=lambda kv: -kv[1]):
        say(f'    x{n} {line}')
    if must is not None:
        if len(counted) == 1 and all(m in lines[0] for m in must):
            say(f'    as it must be: five times {must}')
        else:
            say(f'    NOT AS IT MUST BE: five times a line with {must}')
            BAD.append(label)


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def serve(directory):
    handler = lambda *a, **k: Quiet(*a, directory=directory, **k)
    socketserver.ThreadingTCPServer.allow_reuse_address = True
    server = socketserver.ThreadingTCPServer(('127.0.0.1', PORT), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def api(method, path, timeout=20):
    try:
        req = urllib.request.Request(f'http://127.0.0.1:{GPORT}{path}', method=method, data=b'' if method == 'POST' else None)
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return json.loads(r.read())
    except Exception as e:  # noqa: BLE001: every failure is an answer here
        return {'error': type(e).__name__}


class World:
    def __init__(self, args):
        self.args = args
        self.work = os.path.abspath(args.work)
        self.bins = os.path.abspath(args.bins)
        self.launcher = os.path.abspath(args.launcher) if args.launcher else os.path.join(self.bins, 'goofi' + EXE)
        self.launcher_sha = sha(self.launcher)
        self.uv = os.path.abspath(args.uv)
        shutil.rmtree(self.work, ignore_errors=True)
        for d in ['www/dist', 'rel', 'wheels', 'wh', 'ep', 'log']:
            os.makedirs(os.path.join(self.work, d), exist_ok=True)
        self.tools = os.path.join(self.work, 'tools')
        self.bin = os.path.join(self.work, 'bin')
        self.entry = os.path.join(self.bin, 'goofi' + EXE)
        self.env = dict(os.environ)
        for name in list(self.env):
            if name.startswith('UV_') or name.startswith('GOOFI_') or name.startswith('PIP_') or name.startswith('PIPX_'):
                del self.env[name]
        self.env.update({
            'UV_TOOL_DIR': self.tools,
            'UV_TOOL_BIN_DIR': self.bin,
            'UV_CACHE_DIR': os.path.join(self.work, 'cache'),
            'UV_PYTHON_INSTALL_DIR': os.path.join(self.work, 'python'),
            'UV_PYTHON_BIN_DIR': os.path.join(self.work, 'pybin'),
            'UV_NO_CONFIG': '1',
            'UV_NO_PROGRESS': '1',
            'NO_COLOR': '1',
        })
        self.env['PATH'] = self.bin + os.pathsep + self.env.get('PATH', '')
        if args.defect:
            self.env['GOOFI_UPDATE_BREAK'] = args.defect
        self.server = serve(os.path.join(self.work, 'www'))
        self.tag = args.tag
        # The interpreter of the tool environment: what uv downloads for a user with no Python,
        # or the one that --python asks for.
        self.python = ['--managed-python'] + (['--python', args.python] if args.python else [])
        self.release('v1', '1.0.0')
        self.release('v2', '2.0.0')
        # wheels/ holds the launcher wheels of two releases; wh/ is the folder that uv reads, and
        # holds only 1.0.0 until a round adds 1.1.0.
        # The launcher of release 1.1.0: the same program with 16 bytes after its end, so that a
        # reading can tell which release uv put in place (re-signed ad hoc on macOS).
        self.launcher_new = os.path.join(self.work, 'launcher-1.1.0', 'goofi' + EXE)
        os.makedirs(os.path.dirname(self.launcher_new))
        shutil.copy2(self.launcher, self.launcher_new)
        with open(self.launcher_new, 'ab') as f:
            f.write(b'goofi-1.1.0-mark')
        if MAC:
            run(['codesign', '--force', '-s', '-', self.launcher_new])
        self.launcher_new_sha = sha(self.launcher_new)
        for version in ['1.0.0', '1.1.0']:
            self.wheel(version, 'wheels')
        self.wheel('1.0.0', 'ep', '--entry-point')
        self.offer('1.0.0')
        self.goofi = None

    def offer(self, *versions):
        wh = os.path.join(self.work, 'wh')
        shutil.rmtree(wh, ignore_errors=True)
        os.makedirs(wh)
        for f in os.listdir(os.path.join(self.work, 'wheels')):
            if f.split('-')[1] in versions:
                shutil.copy2(os.path.join(self.work, 'wheels', f), wh)

    def release(self, name, version):
        tree = os.path.join(self.work, f'tree-{name}')
        os.makedirs(tree, exist_ok=True)
        shutil.copy2(os.path.join(self.bins, 'goofi-app' + EXE), os.path.join(tree, 'goofi-app' + EXE))
        with open(os.path.join(tree, 'asset.txt'), 'w') as f:
            f.write(f'asset of {version}\n')
        code, out = run([os.path.join(self.bins, 'mkrelease' + EXE), 'release', '--key', self.args.key, '--dist', os.path.join(self.work, 'rel', name), '--version', version, '--tree', tree])
        if code != 0:
            raise SystemExit(f'mkrelease {name}: {out}')

    def publish(self, name):
        dist = os.path.join(self.work, 'www', 'dist')
        shutil.rmtree(dist, ignore_errors=True)
        os.makedirs(dist)
        if name:
            for f in os.listdir(os.path.join(self.work, 'rel', name)):
                shutil.copy2(os.path.join(self.work, 'rel', name, f), dist)

    def wheel(self, version, out, *flags):
        launcher = self.launcher_new if version == '1.1.0' else self.launcher
        code, text = run([sys.executable, '-I', self.args.wheel_tool, '--launcher', launcher, '--version', version, '--tag', self.tag, '--out', os.path.join(self.work, out), *flags])
        if code != 0:
            raise SystemExit(f'wheel {version} {flags}: {text}')
        if version == '1.0.0' and not flags:
            say(f'wheel: {os.path.basename(text)}, {os.path.getsize(text)} bytes, sha256 {sha(text)[:16]}')

    def uv_(self, *words, env=None, timeout=300):
        return run([self.uv, *words], env=env or self.env, timeout=timeout)

    def install(self, source='wh', version=None, *extra):
        """`uv tool install goofi` from a folder; with a version, pinned to it."""
        return self.uv_('tool', 'install', f'goofi=={version}' if version else 'goofi', '--no-index', '--find-links', os.path.join(self.work, source), *self.python, *extra)

    def clean(self):
        """Remove uv's tool and bin folders. A file of a process that just ended can stay held
        for a moment on Windows, so try again for up to 20 s and say if a folder stays."""
        for d in [self.tools, self.bin]:
            until = time.monotonic() + 20
            shutil.rmtree(d, ignore_errors=True)
            while os.path.lexists(d) and time.monotonic() < until:
                time.sleep(0.5)
                shutil.rmtree(d, ignore_errors=True)
            if os.path.lexists(d):
                say(f'      | {d} stays after 20 s: {sorted(os.listdir(d))}')

    # ---- the file uv put in its bin folder ----

    def kind(self, path):
        if not os.path.lexists(path):
            return 'absent'
        if os.path.islink(path):
            target = os.readlink(path)
            inside = os.path.realpath(path).startswith(os.path.realpath(self.tools))
            return f'link into {"the tool env" if inside else target}'
        st = os.stat(path)
        return f'file (links={st.st_nlink})'

    def release_of(self, path):
        """Which launcher the file is: the one of release 1.0.0 or of 1.1.0."""
        if not os.path.exists(path):
            return 'absent'
        have = sha(path)
        return '1.0.0' if have == self.launcher_sha else '1.1.0' if have == self.launcher_new_sha else 'other'

    def entry_facts(self, path):
        if not os.path.lexists(path):
            return 'no entry'
        same = 'equal' if os.path.exists(path) and sha(path) == self.launcher_sha else 'differs'
        code, out = run([path, '--launcher-version'], env=self.env, timeout=60)
        head = open(os.path.realpath(path), 'rb').read(2)
        form = 'PE' if head == b'MZ' else 'script' if head == b'#!' else 'ELF' if head == b'\x7fE' else 'Mach-O' if head in (b'\xcf\xfa', b'\xca\xfe') else repr(head)
        return f'{self.kind(path)}, {form}, sha256 {same} to the launcher, --launcher-version: exit={code} {last(out)}'

    # ---- one goofi that serves ----

    def start(self, env=None):
        if not os.path.exists(self.entry):
            self.goofi = None
            return
        log = open(os.path.join(self.work, 'log', 'goofi.log'), 'ab')
        flags = {'creationflags': subprocess.CREATE_NEW_PROCESS_GROUP} if WINDOWS else {'start_new_session': True}
        self.goofi = subprocess.Popen([self.entry, '--port', str(GPORT)], env=env or self.env, stdout=log, stderr=log, stdin=subprocess.DEVNULL, **flags)

    def serves(self, version, root, seconds=60):
        seen = None
        end = time.time() + seconds
        while time.time() < end:
            seen = api('GET', '/api/version').get('version')
            if seen == version and record(root, 'current') == version and not os.path.exists(os.path.join(root, 'next.json')):
                return version
            if self.goofi is None:
                return 'no entry to start'
            if self.goofi.poll() is not None:
                return f'ended({self.goofi.returncode})'
            time.sleep(0.25)
        return f'{seen}(current={record(root, "current")})'

    def quit(self):
        if self.goofi is None:
            return 'none'
        api('POST', '/api/quit')
        try:
            code = self.goofi.wait(30)
        except subprocess.TimeoutExpired:
            self.kill()
            code = 'killed'
        self.goofi = None
        return f'quit exit={code}'

    def kill(self):
        """Stop the goofi this script started, by its pid, with the version it started."""
        if self.goofi is None or self.goofi.poll() is not None:
            return
        if WINDOWS:
            subprocess.run(['taskkill', '/T', '/F', '/PID', str(self.goofi.pid)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        else:
            os.killpg(self.goofi.pid, 9)
        self.goofi.wait(30)


def record(root, name):
    try:
        with open(os.path.join(root, name)) as f:
            return f.read().strip()
    except FileNotFoundError:
        return 'absent'
    except OSError as e:
        return f'unread({e.errno})'


def tree_size(path):
    total = 0
    for base, _, files in os.walk(path):
        for f in files:
            try:
                total += os.lstat(os.path.join(base, f)).st_size
            except OSError:
                pass
    return total


def home_root():
    if WINDOWS:
        return os.path.join(os.environ['LOCALAPPDATA'], 'Programs', 'goofi')
    if MAC:
        return os.path.expanduser('~/Library/Application Support/goofi')
    return os.path.expanduser('~/.local/lib/goofi')


def inventory(w):
    say('==== inventory ====')
    say(f'system: {platform.platform()}, machine {platform.machine()}, python {platform.python_version()}')
    say(f'uv: {last(w.uv_("--version")[1])} ({w.uv})')
    say(f'launcher: {os.path.getsize(w.launcher)} bytes, sha256 {w.launcher_sha[:16]}, wheel tag {w.tag}')
    plain = dict(w.env)
    for name in ['UV_TOOL_DIR', 'UV_TOOL_BIN_DIR']:
        plain.pop(name, None)
    say(f'uv tool dir (default): {last(run([w.uv, "tool", "dir"], env=plain)[1])}; bin: {last(run([w.uv, "tool", "dir", "--bin"], env=plain)[1])}')
    say(f'the launcher\'s root for a door that places it alone: {home_root()}')


# ---------------------------------------------------------------- task 1

def facts(w):
    inventory(w)
    say('==== task 1: what each installer puts where ====')

    def tool(source):
        def round_(i):
            w.clean()
            code, out = w.install(source)
            line = f'install exit={code}; entry: {w.entry_facts(w.entry)}'
            if i == 1:
                say(f'      | {last(out, 3)}')
                envpy = os.path.join(w.tools, 'goofi', 'Scripts' if WINDOWS else 'bin', 'python' + EXE)
                say(f'      | the tool env\'s interpreter: {last(run([envpy, "-c", "import sys, sysconfig; print(sysconfig.get_platform(), sys.version.split()[0])"])[1])}')
                envbin = os.path.join(w.tools, 'goofi', 'Scripts' if WINDOWS else 'bin')
                say(f'      | tool env scripts: {sorted(os.listdir(envbin)) if os.path.isdir(envbin) else "absent"}')
                if MAC:
                    real = os.path.realpath(w.entry)
                    say(f'      | xattr -l {real}: {last(run(["xattr", "-l", real])[1], 5)}')
            code, out = w.uv_('tool', 'uninstall', 'goofi')
            return line + f'; uninstall exit={code}, entry {w.kind(w.entry)}'
        return round_

    five('uv tool install, the launcher as a script of the wheel', tool('wh'), must=['install exit=0', 'sha256 equal', '--launcher-version: exit=0 1', 'uninstall exit=0, entry absent'])
    # The BROKEN form must show what the claim excludes: the entry is not the launcher.
    five('BROKEN: uv tool install, the launcher behind an entry point', tool('ep'), must=['install exit=0', 'sha256 differs'])

    if MAC:
        # The facts of a wheel that carries the quarantine mark (a browser download): what the
        # installed file carries, and whether it starts. Read, not judged.
        def quarantined(i):
            w.clean()
            marked = os.path.join(w.work, 'whq')
            shutil.rmtree(marked, ignore_errors=True)
            shutil.copytree(os.path.join(w.work, 'wh'), marked)
            for f in os.listdir(marked):
                run(['xattr', '-w', 'com.apple.quarantine', '0083;00000000;Safari;', os.path.join(marked, f)])
            code, _ = w.install('whq')
            real = os.path.realpath(w.entry)
            attrs = run(['xattr', real])[1].split()
            c, out = run([w.entry, '--launcher-version'], timeout=60)
            w.uv_('tool', 'uninstall', 'goofi')
            return f'install exit={code}; installed file xattr names: {attrs or "none"}; --launcher-version exit={c} {last(out)}'
        five('macOS: the wheel carries com.apple.quarantine (facts)', quarantined)

    def uvx(i):
        cache = w.env['UV_CACHE_DIR']
        shutil.rmtree(cache, ignore_errors=True)
        code, out = w.uv_('tool', 'run', '--no-index', '--find-links', os.path.join(w.work, 'wh'), *w.python, '--from', 'goofi==1.0.0', 'goofi', '--launcher-version')
        found = [os.path.join(b, f) for b, _, fs in os.walk(cache) for f in fs if f == 'goofi' + EXE and os.path.basename(b) in ('bin', 'Scripts')]
        same = sorted({'equal' if sha(p) == w.launcher_sha else 'differs' for p in found})
        return f'uvx exit={code} said {last(out)}; files named goofi in a bin folder of the cache: {len(found)}, sha256 {same}'
    five('uvx --from (uv tool run)', uvx, must=['uvx exit=0 said 1', "sha256 ['equal']"])

    def pip(i):
        venv = os.path.join(w.work, 'venv')
        shutil.rmtree(venv, ignore_errors=True)
        code, out = run([sys.executable, '-m', 'venv', venv])
        if code != 0:
            return f'venv exit={code} {last(out)}'
        py = os.path.join(venv, 'Scripts' if WINDOWS else 'bin', 'python' + EXE)
        code, out = run([py, '-m', 'pip', 'install', '-q', '--no-index', '--find-links', os.path.join(w.work, 'wh'), 'goofi==1.0.0'], env=w.env)
        entry = os.path.join(venv, 'Scripts' if WINDOWS else 'bin', 'goofi' + EXE)
        return f'pip install exit={code}; entry: {w.entry_facts(entry)}'
    five('pip install into a venv', pip, must=['pip install exit=0', 'sha256 equal', '--launcher-version: exit=0 1'])

    pipx = shutil.which('pipx')
    if not pipx:
        say('---- pipx install ----\n    pipx is not on this runner')
    else:
        say(f'pipx: {pipx}, {last(run([pipx, "--version"])[1])}')

        def pipx_(i):
            home = os.path.join(w.work, 'pipx')
            shutil.rmtree(home, ignore_errors=True)
            env = dict(w.env, PIPX_HOME=os.path.join(home, 'home'), PIPX_BIN_DIR=os.path.join(home, 'bin'))
            # pipx updates its shared pip from the index first, so the wheel goes by its path.
            wheel = [os.path.join(w.work, 'wh', f) for f in os.listdir(os.path.join(w.work, 'wh'))][0]
            code, out = run([pipx, 'install', wheel], env=env)
            entry = os.path.join(home, 'bin', 'goofi' + EXE)
            line = f'pipx install exit={code}; entry: {w.entry_facts(entry)}'
            if code != 0 and i == 1:
                say(f'      | {last(out, 4)}')
            return line
        five('pipx install', pipx_, must=['pipx install exit=0', 'sha256 equal', '--launcher-version: exit=0 1'])

    # The two doors of Linux on one PATH name: install.sh links ~/.local/bin/goofi, uv's bin is
    # the same folder by default. What uv does with a goofi that is there.
    def collide(i):
        w.clean()
        os.makedirs(w.bin, exist_ok=True)
        other = os.path.join(w.work, 'other-goofi' + EXE)
        shutil.copy2(w.launcher, other)
        if WINDOWS:
            shutil.copy2(other, w.entry)
        else:
            os.symlink(other, w.entry)
        code, out = w.install()
        line = f'install exit={code} said {last(out)}; entry {w.kind(w.entry).replace(other, "the other goofi")}'
        w.uv_('tool', 'uninstall', 'goofi')
        return line
    five('a goofi of another door is in the bin folder', collide)


# ---------------------------------------------------------------- task 2

def cycle(w, broken):
    inventory(w)
    label = 'BROKEN: the install root inside the tool environment' if broken else 'the root of the launcher rule'
    say(f'==== task 2: the door cycle ({label}) ====')
    root = os.path.join(w.tools, 'goofi', 'goofi-root') if broken else home_root()
    env = dict(w.env, GOOFI_INSTALL_ROOT=root) if broken else w.env
    say(f'install root: {root}')
    if WINDOWS:
        say(f"drive of uv's bin folder: {os.path.splitdrive(w.bin)[0]}; drive of the install root: {os.path.splitdrive(root)[0]}")

    def held():
        versions = os.path.join(root, 'versions')
        names = sorted(os.listdir(versions)) if os.path.isdir(versions) else []
        return f'current={record(root, "current")} versions={",".join(names) or "none"}'

    def tool_version():
        code, out = w.uv_('tool', 'list')
        for line in out.splitlines():
            if line.startswith('goofi '):
                return line.split()[1]
        return 'none'

    def offline_start():
        """A start with no release server: does the version on the disk serve?"""
        w.publish(None)
        w.start(env)
        seen = w.serves('2.0.0', root, seconds=30)
        q = w.quit()
        return f'{seen} ({q})'

    def round_(i):
        w.kill()
        w.clean()
        shutil.rmtree(root, ignore_errors=True)
        c = []
        w.publish('v1')
        w.offer('1.0.0')
        code, out = w.install()
        c.append(f'install exit={code} tool={tool_version()}')
        w.start(env)
        c.append(f'first run serves {w.serves("1.0.0", root)}')
        w.publish('v2')
        check = api('POST', '/api/update/check').get('state')
        applied = api('POST', '/api/update/apply').get('ok')
        c.append(f'button check={check} apply={applied}, serves {w.serves("2.0.0", root)}')
        # A newer launcher wheel, and uv replaces the launcher while it runs.
        w.offer('1.0.0', '1.1.0')
        code, out = w.uv_('tool', 'upgrade', 'goofi')
        if i == 1:
            say(f'      | uv tool upgrade while goofi serves: exit={code} {last(out, 3)}')
        envexe = os.path.join(w.tools, 'goofi', 'Scripts' if WINDOWS else 'bin', 'goofi' + EXE)
        alive = api('GET', '/api/version').get('version')
        c.append(f'upgrade while serving exit={code} tool={tool_version()} entry of {w.release_of(w.entry)} env file of {w.release_of(envexe)}, still serves {alive}')
        c.append(w.quit())
        if w.release_of(w.entry) != '1.1.0':
            code, out = w.uv_('tool', 'upgrade', 'goofi')
            c.append(f'upgrade again after quit exit={code} said {last(out)!r}; entry of {w.release_of(w.entry)}')
        c.append(f'after the upgrade {held()}, offline start serves {offline_start()}')
        # A forced install makes the tool environment again.
        code, out = w.install('wh', None, '--force')
        c.append(f'install --force exit={code}; {held()}, offline start serves {offline_start()}')
        code, out = w.uv_('tool', 'upgrade', '--reinstall', 'goofi')
        c.append(f'upgrade --reinstall exit={code}; {held()}, offline start serves {offline_start()}')
        # uv removes the tool while goofi serves.
        w.publish('v2')
        w.start(env)
        w.serves('2.0.0', root)
        code, out = w.uv_('tool', 'uninstall', 'goofi')
        if i == 1:
            say(f'      | uv tool uninstall while goofi serves: exit={code} {last(out, 3)}')
        alive = api('GET', '/api/version').get('version')
        envdir = os.path.join(w.tools, 'goofi')
        c.append(f'uninstall while serving exit={code} said {last(out)!r}; entry {w.kind(w.entry)}, tool env {"present" if os.path.isdir(envdir) else "absent"}, still serves {alive}')
        c.append(w.quit())
        if os.path.lexists(w.entry) or os.path.isdir(envdir):
            code, out = w.uv_('tool', 'uninstall', 'goofi')
            c.append(f'uninstall after quit exit={code} said {last(out)!r}; entry {w.kind(w.entry)}')
        # The size of the root that stays changes by a few bytes with its log, so it is said
        # beside the line, not in it.
        say(f'      | round {i}: the root that stays holds {tree_size(root)} bytes')
        c.append(f'left after uv uninstall: root {"present" if os.path.isdir(root) else "absent"} {held()}')
        # goofi's uninstall op first, then uv's.
        code, out = w.install()
        c.append(f'install exit={code}' + ('' if code == 0 else f' said {last(out)!r}'))
        code, out = run([w.entry, '--uninstall'], env=env)
        c.append(f'goofi --uninstall exit={code} {last(out)!r}')
        code, out = w.uv_('tool', 'uninstall', 'goofi')
        c.append(f'then uv uninstall exit={code}' + ('' if code == 0 else f' said {last(out)!r}') + f': root {"present" if os.path.isdir(root) else "absent"}, entry {w.kind(w.entry)}, tool env {"present" if os.path.isdir(envdir) else "absent"}')
        # Install again: the first run places the version of the server.
        code, out = w.install()
        w.start(env)
        c.append(f'install again exit={code}' + ('' if code == 0 else f' said {last(out)!r}') + f', first run serves {w.serves("2.0.0", root)}')
        c.append(w.quit())
        run([w.entry, '--uninstall'], env=env)
        w.uv_('tool', 'uninstall', 'goofi')
        return '; '.join(c)

    if broken:
        # The BROKEN control must show what the claim excludes: a uv step that makes the tool
        # environment again takes the version trees with it.
        five(label, round_, must=['after the upgrade current=2.0.0', 'install --force exit=0; current=absent', 'upgrade --reinstall exit=0; current=absent'])
    elif w.args.defect == 'program-held':
        # The form before round 16 on Windows: the running launcher holds the file in uv's bin.
        five(f'{label}, BROKEN(program-held)', round_, must=['upgrade while serving exit=1', 'uninstall while serving exit=2'])
    elif w.args.other_drive:
        # The measured limit of the round 16 form: a file moves on its own drive only, so with
        # uv's bin on another drive than the install root the running launcher holds uv's file.
        five(f"{label}, uv's bin on another drive than the root", round_, must=['upgrade while serving exit=1', 'uninstall while serving exit=2'])
    elif w.args.defect == 'build-platform':
        # The form before round 16 on Windows on Arm: the x64 launcher asks for the x64 release.
        five(f'{label}, BROKEN(build-platform)', round_, must=['install exit=0 tool=v1.0.0', 'first run serves ended(70)'])
    else:
        five(label, round_, must=[
            'install exit=0 tool=v1.0.0', 'first run serves 1.0.0', 'button check=available apply=True, serves 2.0.0',
            'upgrade while serving exit=0 tool=v1.1.0 entry of 1.1.0 env file of 1.1.0, still serves 2.0.0',
            'after the upgrade current=2.0.0 versions=1.0.0,2.0.0, offline start serves 2.0.0',
            'install --force exit=0; current=2.0.0 versions=1.0.0,2.0.0, offline start serves 2.0.0',
            'upgrade --reinstall exit=0; current=2.0.0 versions=1.0.0,2.0.0, offline start serves 2.0.0',
            'uninstall while serving exit=0', 'entry absent, tool env absent, still serves 2.0.0',
            'then uv uninstall exit=0: root absent, entry absent, tool env absent',
            'install again exit=0, first run serves 2.0.0'])
    w.kill()


# ---------------------------------------------------------------- round 16, task 3

def held_after_exit(w):
    """How long uv's file stays held after the launcher in it ended: `goofi --launcher-version`
    from uv's bin, then at once `uv tool uninstall`, again every 0.25 s for up to 30 s."""
    inventory(w)
    say(f'==== round 16: uv uninstall right after the launcher ended ({pe_machine(w.launcher) if WINDOWS else platform.machine()} launcher) ====')
    rounds = 40
    refused = []
    for i in range(1, rounds + 1):
        w.kill()
        w.clean()
        code, out = w.install()
        if code != 0:
            say(f'    round {i}: install exit={code} {last(out)}')
            refused.append(-1.0)
            continue
        code, out = run([w.entry, '--launcher-version'], env=w.env)
        t0 = time.monotonic()
        code, out = w.uv_('tool', 'uninstall', 'goofi')
        if code == 0 and not os.path.lexists(w.entry):
            continue
        first = last(out)
        while time.monotonic() - t0 < 30:
            time.sleep(0.25)
            code, out = w.uv_('tool', 'uninstall', 'goofi')
            if not os.path.lexists(w.entry):
                break
        took = time.monotonic() - t0
        refused.append(took)
        say(f'    round {i}: the first uv uninstall said {first!r}; the file was free after {took:.2f} s' if not os.path.lexists(w.entry) else f'    round {i}: the first uv uninstall said {first!r}; the file is still there after 30 s')
    held = [t for t in refused if t >= 0]
    say(f'    uv uninstall refused at once in {len(held)} of {rounds} rounds' + (f'; free again after {min(held):.2f} to {max(held):.2f} s' if held else '') + (f'; install refused in {len(refused) - len(held)}' if len(refused) > len(held) else ''))
    if WINDOWS:
        code, out = run(['sc', 'query', 'XtaCache'])
        say(f'    the service XtaCache: {last(out, 4) if code == 0 else "not present (exit " + str(code) + ")"}')


MACHINES = {0x8664: 'x64', 0xAA64: 'arm64', 0x14C: 'x86', 0: 'unknown'}


def pe_machine(path):
    """The processor that a PE file is made for, from its header."""
    with open(path, 'rb') as f:
        head = f.read(4096)
    at = int.from_bytes(head[0x3C:0x40], 'little')
    return MACHINES.get(int.from_bytes(head[at + 4:at + 6], 'little'), 'other')


def process_facts(pid):
    """The processor that a running process has, and its processor time in ms (Windows)."""
    import ctypes
    from ctypes import wintypes
    k = ctypes.WinDLL('kernel32', use_last_error=True)
    k.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    k.OpenProcess.restype = wintypes.HANDLE
    k.GetProcessInformation.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
    k.GetProcessTimes.argtypes = [wintypes.HANDLE] + [ctypes.POINTER(wintypes.FILETIME)] * 4
    k.CloseHandle.argtypes = [wintypes.HANDLE]
    h = k.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
    if not h:
        return 'not open', -1.0
    info = (ctypes.c_ushort * 4)()
    machine = 'unknown'
    # ProcessMachineTypeInfo (9): PROCESS_MACHINE_INFORMATION, Windows 11.
    if k.GetProcessInformation(h, 9, ctypes.byref(info), ctypes.sizeof(info)):
        machine = MACHINES.get(info[0], hex(info[0]))
    t = [wintypes.FILETIME() for _ in range(4)]
    cpu = -1.0
    if k.GetProcessTimes(h, *[ctypes.byref(x) for x in t]):
        ticks = lambda ft: (ft.dwHighDateTime << 32) | ft.dwLowDateTime
        cpu = (ticks(t[2]) + ticks(t[3])) / 10000.0
    k.CloseHandle(h)
    return machine, cpu


def emulation(w):
    inventory(w)
    say('==== round 16, task 3: what runs emulated, and for how long ====')
    root = home_root()
    native = os.path.join(w.bins, 'goofi' + EXE)
    say(f'the launcher in the wheel: {pe_machine(w.launcher)}; the launcher of the build: {pe_machine(native)}; goofi-app of the build: {pe_machine(os.path.join(w.bins, "goofi-app" + EXE))}')

    def round_(i):
        w.kill()
        w.clean()
        shutil.rmtree(root, ignore_errors=True)
        w.publish('v1')
        w.offer('1.0.0')
        code, out = w.install()
        w.start()
        seen = w.serves('1.0.0', root)
        app = os.path.join(root, 'versions', '1.0.0', 'goofi-app' + EXE)
        line = f'install exit={code}; first run serves {seen}; uv\'s file {pe_machine(w.entry) if os.path.exists(w.entry) else "absent"}, the installed version {pe_machine(app) if os.path.exists(app) else "absent"}'
        if w.goofi is not None and seen == '1.0.0':
            time.sleep(30)
            lm, lcpu = process_facts(w.goofi.pid)
            vm, vcpu = process_facts(api('GET', '/api/version').get('pid') or 0)
            say(f'    round {i}: in 30 s of serving, the launcher (process {lm}) took {lcpu:.0f} ms of processor time, the version (process {vm}) {vcpu:.0f} ms')
            line += f'; processes: launcher {lm}, version {vm}'
        line += f'; {w.quit()}'
        run([w.entry, '--uninstall'], env=w.env)
        w.uv_('tool', 'uninstall', 'goofi')
        return line
    five('the x64 launcher from uv on Windows on Arm', round_, must=['install exit=0', 'first run serves 1.0.0', "uv's file x64, the installed version arm64", 'processes: launcher x64, version arm64'])

    def timed(path):
        took = []
        for _ in range(5):
            t0 = time.perf_counter()
            code, out = run([path, '--launcher-version'])
            took.append((time.perf_counter() - t0) * 1000)
            if code != 0:
                return f'exit={code} {last(out)}'
        took.sort()
        return f'{", ".join(f"{t:.0f}" for t in took)} ms (median {took[2]:.0f})'
    say(f'`goofi --launcher-version`, five starts each: x64 launcher {timed(w.launcher)}; arm64 launcher {timed(native)}')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--part', required=True, choices=['facts', 'cycle', 'emulation', 'held'])
    parser.add_argument('--bins', required=True)
    parser.add_argument('--key', required=True)
    parser.add_argument('--wheel-tool', required=True)
    parser.add_argument('--uv', required=True)
    parser.add_argument('--work', required=True)
    parser.add_argument('--tag', required=True)
    parser.add_argument('--broken', action='store_true')
    parser.add_argument('--python', help='the interpreter request for the tool environment, as uv spells it')
    parser.add_argument('--launcher', help='the launcher to pack in the wheel, if not the one in --bins')
    parser.add_argument('--other-drive', action='store_true', help="the cycle expects the limit of uv's bin on another drive than the root (Windows)")
    parser.add_argument('--break', dest='defect', help='a defect to switch on in every goofi that this script starts')
    args = parser.parse_args()
    w = World(args)
    try:
        if args.part == 'facts':
            facts(w)
        elif args.part == 'emulation':
            emulation(w)
        elif args.part == 'held':
            held_after_exit(w)
        else:
            cycle(w, args.broken)
    finally:
        w.kill()
        w.server.shutdown()
    if BAD:
        say(f'==== NOT AS IT MUST BE: {BAD} ====')
        sys.exit(1)
    say('==== every course as it must be ====')


if __name__ == '__main__':
    main()
