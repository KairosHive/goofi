# Round 15, U: the uv door

Status: DONE. Every number below comes from a log I read. Probe commit 9809e2b, run 48817613363.
The macos-latest job was cancelled in the queue after 43 min with no start. I ran it again as job
150127200399 (same run, same commit). Run 1 (48813591609, commit 740b309) was cancelled by run 2.
I use run 1 only for the earlier faults and the first policy reading.

Jobs of run 48817613363 (uv 0.11.32 from Astral's release on every runner, sha256 checked):

| runner | job | result |
|---|---|---|
| ubuntu-latest (x64) | 150097466424 | all as it must be |
| ubuntu-24.04-arm | 150097466869 | all as it must be |
| macos-latest (arm64, macOS 26 image) | 150127200399 | all as it must be |
| macos-15-intel | 150097467109 | all as it must be |
| windows-2025 (x64) | 150097467002 | cycle not as it must be (half upgrade, half uninstall) |
| windows-11-arm | 150097467069 | default facts and cycle not as they must be |

No runner image has uv. pipx is on every image (1.16.7 to 1.19.3).

## Task 1: the wheel

Parts: `goofi-<v>.dist-info/{WHEEL,METADATA,RECORD}` and `goofi-<v>.data/scripts/goofi[.exe]`
(mode 0755). Tag `py3-none-<platform>`, Root-Is-Purelib false, no entry point, no Python file.
The packer is `.github/uv-probe/wheel.py` (stdlib zipfile, fixed time stamps). It packs the same
launcher file that install.sh ships (the mkrelease build).

Tags, read from the launcher by `.github/uv-probe/tag.py`, and wheel sizes:

| system | tag | wheel bytes |
|---|---|---|
| Linux x64 | manylinux_2_34_x86_64 | 523,359 |
| Linux arm64 | manylinux_2_39_aarch64 | 499,566 |
| macOS arm64 | macosx_11_0_arm64 | 490,764 |
| macOS x64 | macosx_10_12_x86_64 | 506,612 |
| Windows x64 | win_amd64 | 444,380 |
| Windows arm64 | win_arm64 | 427,570 |

The glibc tag must come from the version needs without the weak flag (0x2), not from symbol
binding. With symbol binding, run 1 gave 2_34 on arm and the launcher failed on ubuntu:22.04 with
`GLIBC_2.39 not found` 5/5. The tag depends on the build host: the x64 host marks its 2.39 need
weak, the arm host does not.

glibc courses (`.github/uv-probe/glibc.sh`, 5 rounds each):

- x64, good tag 2_34: runs on ubuntu:24.04 and 22.04. Refused before install on debian:bullseye
  (2.31) and alpine:3.20 with `hint: Wheels are available for goofi (v1.0.0) on the following
  platform: manylinux_2_34_x86_64`. BROKEN tag 2_17: installs on bullseye, then fails
  `weak version GLIBC_2.39 not found`.
- arm, good tag 2_39: runs on 24.04; refused on 22.04 and bullseye. BROKEN 2_17: installs, then
  fails `GLIBC_2.39 not found` (22.04) and `GLIBC_2.34` (bullseye).
- alpine (musl): refused either way. A musl launcher would need its own wheel (musllinux tag).

What each installer puts in its bin (5/5 on each system unless noted):

| door | Linux x64, arm | macOS arm, x64 | Windows x64 | Windows arm |
|---|---|---|---|---|
| uv tool install | symlink into the tool env, byte-equal, runs | same as Linux | copy (links=1), byte-equal, runs | byte-equal with `--python cpython-3.14-windows-aarch64-none`; refused without it |
| BROKEN entry point | script, sha differs | script, sha differs | uv's PE trampoline, sha differs | as x64 with the request |
| uvx --from | byte-equal file in the cache, runs | same | same | refused without the request |
| pip (venv) | plain file, byte-equal | same | same | same |
| pipx (by wheel path) | link into its venv, byte-equal | same | link, byte-equal | same |
| another goofi in bin | uv exit 2 `Executable already exists: goofi (use --force to overwrite)` | same | same | same |

Tool env interpreter: CPython 3.14.6 that uv downloads (`--managed-python`), 21.5 MiB on Windows
x64 and 20.5 MiB on Windows arm. On windows-11-arm, uv with no request takes the x64 interpreter,
and then it refuses the win_arm64 wheel: `hint: Wheels are available for goofi (v1.0.0) on the
following platform: win_arm64` (install, entry point, uvx: 5/5 exit 1). pip and pipx with the
image's arm64 Python work there.

pipx by index failed 5/5 in run 1 on every system: pipx upgrades its shared pip and fails under
`--no-index`. By the wheel path it works.

## Task 2: the door cycle

The root rule (the patch): the root is the launcher's folder if it holds `install.json`, else the
home root (`~/.local/lib/goofi`, `~/Library/Application Support/goofi`,
`%LOCALAPPDATA%\Programs\goofi`). The first start with no version installs the one it carries.

Good variant, Linux x64, Linux arm, macOS arm, macOS x64, 5/5 each:

1. `uv tool install` exit 0; the first run prints `goofi 1.0.0 is installed in <home root>` and
   serves 1.0.0.
2. The button (check, apply) serves 2.0.0.
3. `uv tool upgrade` while it serves: exit 0, the bin entry and the tool env are 1.1.0, goofi
   still serves 2.0.0. After quit: current=2.0.0, an offline start serves 2.0.0.
4. `install --force` and `upgrade --reinstall`: exit 0, current stays 2.0.0.
5. `uv tool uninstall` while it serves: exit 0, entry and env are gone, goofi still serves.
6. Left after uv uninstall: the root, current=2.0.0, versions 1.0.0 and 2.0.0, about 2.3 to
   2.5 MB in the probe.
7. `goofi --uninstall` first, then `uv tool uninstall`: nothing is left.
8. Install again: the first run serves 2.0.0 (the newer version from the manifest).

BROKEN variant (root inside the tool env), same four systems, 5/5: a plain `uv tool upgrade` keeps
2.0.0. `install --force` and `upgrade --reinstall` lose it: current=absent, the offline start ends
with exit 70.

Windows x64 and arm, good variant, 5/5 (job 150097467002, 150097467069):

- Upgrade while goofi serves: exit 1 `Failed to install entrypoint ... failed to copy file ...
  bin\goofi.exe: The process cannot access the file ... (os error 32)`. The tool env is 1.1.0,
  the bin entry stays 1.0.0. After quit, `uv tool upgrade` says `Nothing to upgrade` and the entry
  stays 1.0.0. This half state lasts. The goofi version itself (2.0.0) is not touched.
- Uninstall while goofi serves: exit 2 `failed to remove file bin/goofi.exe: Access is denied.
  (os error 5)`. The tool env is removed; an orphan `goofi.exe` stays in bin and still runs.
  After quit: `uv tool uninstall` exit 2 `goofi is not installed`; `uv tool install` exit 2
  `Executable already exists: goofi.exe (use --force to overwrite)`.
- So the result on Windows is not whole and not a clear refusal. The error text is readable,
  but uv leaves the state changed. This is a fact about uv, not about the root rule.
- BROKEN on Windows: uninstall while serving fails on `goofi-root` (Access is denied) and the
  env stays; `install --force` and `--reinstall` lose the version.

## Task 3: who owns the version

One rule in the launcher, applied by goofi_update: the version lives in the root, never in the
tool env. uv owns only the launcher copy in its bin. The patch is
`/tmp/claude-0/s/819258799340/scratchpad/r15/U/update.patch` (also
`.github/uv-probe/uv-door.patch`). It touches only `.github/sac-probe/update/**` and applies to the
checkout with `git apply`.

| file | added | removed |
|---|---|---|
| crates/launcher/src/main.rs | 12 | 1 |
| crates/update/src/layout.rs | 9 | 4 |
| crates/update/src/os/mod.rs | 5 | 0 |
| crates/update/src/os/unix.rs | 6 | 0 |
| crates/update/src/os/windows.rs | 5 | 0 |

37 added lines (3 of them comments), not zero. The parts: a home root per system, the discover
rule, the first-start install, and the manifest URL built in (`option_env!`), because a wheel has
no install step that writes `install.json`. Clippy `-D warnings` is clean for linux,
x86_64-pc-windows-msvc and aarch64-apple-darwin (local).

## Task 4: Windows policy facts (stand-in and Microsoft's audit policy)

Same on windows-2025 and windows-11-arm (run 2). Signature status from Get-AuthenticodeSignature:

| file | status |
|---|---|
| launcher in uv's bin (scripts form) | UnknownError: CN=goofi-test-signer (as the signed launcher; sha equal) |
| tool env `Scripts\goofi.exe` | UnknownError: CN=goofi-test-signer |
| BROKEN entry point in uv's bin | NotSigned |
| tool env `Scripts\python.exe` | NotSigned |
| uv's managed `python.exe` | NotSigned |
| Astral's `uv.exe`, `uvx.exe` | NotSigned |
| goofi-app.exe of version 1.0.0 | UnknownError: CN=goofi-test-signer |

The stand-in (SmartAppControl.xml based, with the test signer), audit: 3076 for the entry point,
the managed python.exe and python314.dll, both tool env python.exe, the unsigned control and uv.exe.
No event for the launcher from uv's bin.

The stand-in, enforced, 5 rounds: the launcher from uv's bin runs (exit 0) and starts goofi-app
1.0.0 (exit 0). Blocked with `An Application Control policy has blocked this file`, 3077 x15
each: the entry point, the unsigned control, uv.exe, the managed python.exe, the tool env
python.exe.

Microsoft's SmartAppControlAuditNoISG policy (VerifiedAndReputableDesktopEvaluationAuditNoISG),
audit: 3076 for goofi-app.exe, the launcher in uv's bin (the test signer is not in the trusted
root program), the entry point, the managed python.exe and dll, both tool env python.exe,
`goofi_door\bin\goofi.exe`, the unsigned control and uv.exe. `where.exe` (control): no event.

## Task 5: macOS

`xattr -l` of the file uv links into its bin: nothing, on macos-latest and macos-15-intel. When the
wheel itself carries `com.apple.quarantine`, the installed file has no xattr and
`--launcher-version` runs, 5/5. The launcher starts on both (exit 0, prints 1).

## Task 6: the Python tier

uv archive sizes (Astral's release): linux-gnu x64 26,296,576; linux-musl x64 26,493,763;
linux-gnu arm64 24,555,223; linux-musl arm64 24,412,571; macOS x64 24,228,395; macOS arm64
22,510,462; Windows x64 zip 25,726,255; Windows arm64 zip 23,901,645.

Another uv version (`.github/uv-probe/pytier.sh`, ubuntu-latest and local, 5 rounds): uv 0.4.30,
0.5.31, 0.6.17, 0.7.22, 0.8.24, 0.9.30, 0.10.12, 0.11.32, 0.11.33, 0.13.14 all pass
`uv sync --locked` on a lock made by 0.11.32 and print one ` + iniconfig==2.0.0` line; the lock
(version 1, revision 3) is not changed. I found no break, but this is one simple lock, with no
BROKEN variant that failed, so it proves nothing for a real lock.

Recommendation (principle 2): goofi's own pinned uv component stays the one owner of the Python
tier. The door's uv only installs the launcher. goofi does not read the user's uv from PATH for the
tier, because its version and config belong to the user. This costs one uv download per system
(about 22 to 26 MB) also for a user who has uv.

## Task 7: registry limits (PyPI)

docs.pypi.org was not reachable from here (ENOTFOUND). I read the same pages from a clone of the
warehouse repository, commit cdf1d77 (2026-12-10), `docs/user/project-management/`:

- storage-limits.md: 100.0 MB per file and 10.0 GB per project by default (200 MB and 20 GB for an
  organization); more by a request issue. The launcher wheel is about 0.5 MB.
- yanking.md: only whole releases are yanked; an installer ignores a yanked release unless it is
  the only match for `==` or `===` (PEP 592); yanking frees no storage.
- troubleshooting.md: a deletion is permanent, a deleted file name cannot be uploaded again, and a
  deleted project frees its name.

I did not look up, register or publish any name.

## Task 8: what the door saves and costs

Saves (estimates): no installer script for a user who has uv; no PATH edit (uv's bin is on PATH
after `uv tool update-shell`); one command on all three systems; an upgrade path the user knows.
The release work is one wheel per platform, about 0.5 MB, from the same file (estimate: one packer
of about 100 lines, one upload step).

Costs (measured unless labelled):

- 37 lines in the launcher and goofi_update (above).
- A tool env with a Python interpreter only to hold one exe: 20.5 to 21.5 MiB managed download on
  Windows, plus the uv archive (22 to 26 MB) if the user has no uv.
- Windows: upgrade or uninstall while goofi runs leaves a half state that lasts (above).
- Windows on Arm: the user must ask for an arm64 Python, or uv refuses the wheel.
- Under an enforced policy like the stand-in, uv.exe and the managed python are blocked, so a user
  on such a machine cannot use the door at all; the launcher itself would run.
- Linux: the glibc tag follows the build host; musl needs its own wheel.
- PATH collision with install.sh: both put `goofi` in `~/.local/bin` on Linux; uv refuses with
  exit 2 when the other door is there.
- No icon, no start menu or desktop entry (estimate: the door gives only a terminal command).

## Where the lead's hypothesis is wrong

1. "A door is data, no code": the door needs 37 lines (a root rule and a first-start install).
2. "An upgrade loses the version when the root is in the tool env": a plain `uv tool upgrade`
   keeps it on all four unix runners; `install --force` and `upgrade --reinstall` lose it.
3. "Upgrade and uninstall while serving are whole or a refusal": on Windows they are neither.
4. "The same launcher, so the same policy result": the launcher from uv's bin is the same signed
   file, but the door's tools (uv.exe, the managed python) are unsigned and blocked under the
   stand-in.
5. On Windows on Arm, the default `uv tool install` does not work.

## Not verified

Real Smart App Control on a consumer machine; Gatekeeper with a downloaded, notarized launcher on a
Mac with SIP and a real quarantine path; a real PyPI or other remote index; `uv tool update-shell`;
a uv other than 0.11.32 for the door itself; a lock with native wheels for the Python tier; a
musllinux wheel.
