PARTIAL (paused by the coordinator; one probe run in progress)

# Round 15, install: finish of round 14 ("a user who never opens a terminal")

## State at the pause

Checkout: clean for my paths. Everything of mine is committed and pushed: 52aa8f4, a51c597,
77e51a8 (branch claude/affectionate-albattani-giwcir). No work in progress patch exists.
/dev/shm/r15B-target is removed. My background wait loops are stopped. I started no other
process that still runs.

Current patch against HEAD of .github/sac-probe/update (git apply --check clean at 53b45e6):
`/tmp/claude-0/s/819258799340/scratchpad/r15/B/update.patch` (1543 lines, only
`.github/sac-probe/update/**`). It is identical to `.github/doors-probe/update-r14.patch` at 77e51a8.
Work tree: `/tmp/claude-0/s/819258799340/scratchpad/r15/B/update`. Patch maker:
`/tmp/claude-0/s/819258799340/scratchpad/r15/B/bin/mkpatch.sh <base commit>`.

Run in progress: 48845111120 (commit 77e51a8). It must show:
- macOS job "macos-latest (controls, matrix, cost, door)": the matrix line
  `[matrix] 132 cases, 0 not as they must be`, the row `icon: the icon entry ... held 5 of 5`,
  and the text of the macOS `terminal BROKEN(one-program)` row (now with the screen in its error).
  It can again show `trial: the system refuses to run the version on trial: held 4 of 5`
  (see "Open defect" below): that is not fixed.
- every other job: the same lines as run 48823339368 (below).

Next step for the one who continues: read the macOS job log of 48845111120. If the matrix is
132/0 and the icon entry row holds 5 of 5, Task 1 to 4 are closed on macOS too. Then decide the
open defect of the spawn-refused row (round 13 code) with the lead.

Per task of round15-install-finish.md:
1. Establish the state: DONE (below).
2. Finish what is missing: DONE for Linux, Windows x64, Windows Arm (run 48823339368, and
   48814443347 for all but macOS). macOS: IN WORK (run 48845111120).
3. Local checks: DONE (logs/local/check2.txt, on the tree of 77e51a8).
4. Deliver: patch DONE; this report.

## 1. The state that round 14 left (from code and job logs)

Run 48442354461 (c42fd6d) was green, but its logs show one real defect: both cycles jobs
(148797072246, 148797072434) ran 0 cycles: `Error on line 45 ... goofi.iss: Source file
"...\stage-1.0.0\goofi-open.exe" does not exist`, `iscc 1.0.0: exit=2`, then 40 times
`setup exit=9009: not installed`, and `[cycles] 40 cycles: kept 0, LOST 0`. trial.ps1 did not
stage goofi-open.exe and ended with 0 because it counted only lost cycles. This is so since 715a64c.
Second: the macOS `terminal BROKEN(one-program)` row (observed) held 0 of 5 with an empty screen:
the case read the screen as soon as the port answered (a race of the fixture).

Why the three failed runs failed (all are defects of the harness, none of the change):
- 48416225645 (715a64c): door-linux 148704936889: the click with a PATH that has no xdg-open did
  not start goofi (`serves no-answer`): sh and setsid were found by PATH; fixed in 6eb1b4f.
  door Start menu arm 148704937004: 1 of 5 cycles counted a console window of wsl.exe, not of
  goofi; 6eb1b4f counts windows of goofi and console hosts and says others on their own line.
  matrix part 3 on x64 (148704937485) and arm (148704937352): `terminal ... held 0 of 5`,
  `the shell shows its prompt: not in 60 s`, the prompt went to the job log: the shell had the
  job's standard handles; 6eb1b4f gives it invalid handles.
- 48421920997 (6eb1b4f): door-linux 148725182913: `the notice names the URL 0 time`:
  dunstctl history lists only closed notices; fixed in 9576fa2.
- 48433458063 (9576fa2): door-linux 148765911837: `names the URL 2 time`: the history holds the
  text in two fields; fixed in c42fd6d.

## 2. What I changed

- trial.ps1: stages goofi-open.exe; stops with 1 when ISCC fails; with TRIAL_EXPECT=kept it ends
  with 1 when a cycle does not keep the update (stricter, not wider).
- matrix `terminal` case: waits for the screen (the text `serves <URL>` or the prompt), not for
  the port; the assertion is unchanged. On a timeout it says the screen.
- matrix `icon_entry` case: before "one version back" it waits until 2.0.0 is current, nothing
  waits and the update lock is free (run 48823339368, macOS: one run asked while next.json was
  still there and got `busy`). The doors already wait for that state.
- linux.sh desktop block: a click while another program holds port 8700 (the browser reads the
  notice page), BROKEN: the same click with an Exec with no `open` reads no notice; BROKEN: a
  desktop with no gdbus and no xdg-open shows no notice; an observation with Google Chrome as the
  handler of http; what each container image holds of gdbus. The probe browser logs the title.
- workflow header comment: names round 15 and the tree that holds rounds 12 and 13.
- copy.sh: unchanged. I simulated both states (round 14 merged and not merged) in
  `/tmp/claude-0/s/819258799340/scratchpad/r15/B/sim`: the three copies are identical either way.

## 3. Measured results by task and system

Runs: 48442354461 (c42fd6d, round 14), 48814443347 (52aa8f4; macOS job 150086199003 cancelled:
"not acquired by Runner", capacity), 48823339368 (a51c597; all green but the macOS matrix step),
48845111120 (77e51a8, in progress).

Matrix totals (cases per system, 0 not as they must be): Linux 132 (66+66), Windows x64 132
(27+27+26+26+26), Windows Arm 132, in 48442354461, 48814443347 and 48823339368. macOS 132 with 0
in 48442354461 (job 148797072292); 132 with 1 in 48823339368 (job 150117831482, see below).
Round 14 rows in 48823339368: 21 held 5 of 5, 22 BROKEN failed 5 of 5, 2 observed (Linux),
on Linux, x64 and Arm; the same in 48814443347.

Task 1, the icon entry.
- Windows (x64, Arm): built: goofi-open.exe (GUI subsystem) starts goofi.exe open with
  CREATE_NO_WINDOW; Start menu shortcut in goofi.iss; signed by update-probe.ps1. Two programs,
  not one: decided by the fixtures. Matrix: `icon: the icon entry ... held 5 of 5`,
  `BROKEN(entry-console) failed 5 of 5` (the version has a console `window`, windows of class
  ConsoleWindowClass / CASCADIA_HOSTING_WINDOW_CLASS appear); `terminal ... held 5 of 5`,
  `BROKEN(entry-typed)` and `BROKEN(one-program)` (attach to the parent console) failed 5 of 5:
  the prompt comes back before goofi's text. Door (Start-Process of the installed .lnk, as the
  runner account, administrator): 48823339368 jobs 150117831695 (x64), 150117831479 (Arm):
  `[Start menu entry] x5 ... console=hidden ... after update console=hidden ... rollback ...
  console=hidden ... new windows of goofi or a console host: none; goofi help: exit=0 ...;
  goofi quit: exit=0 ok, gone`; `[BROKEN shortcut to goofi.exe open] x5 ... console=window`.
  Measured by facts of the system: GetConsoleCP/GetConsoleWindow/IsWindowVisible in the version,
  EnumWindows polled every 100 ms, the PE Subsystem field.
- Linux: install.sh.in writes ~/.local/share/applications/goofi.desktop (Exec="..." open,
  Terminal=false, Icon) and removes it. Door job 150117831636 (48823339368) and 150086199052
  (48814443347), each x5: `validate: exit=0 ...; click: serves 1.0.0 console=none page read 1;
  second click: page read 2, launchers 1; ...; click with no xdg-open: ... notices on the screen
  1, notices in the history 1, of them name the URL 1; ...; click while another program holds the
  port: notice read 1, goofi left none; uninstall ... entry=absent`. BROKEN x5: invalid entry
  `validate exit=1`; Exec with no open `page read 0 ... notice read 0`; no gdbus `notices on the
  screen 0`. The click is `gio launch` of the installed file under Xvfb, a session bus and dunst.
  xdg-open in the five images: absent in all; packages: Debian xdg-utils 1.2.1-2, Fedora
  xdg-utils 1.2.1, openSUSE 1.2.0+20251025, Arch (no sync database). Without it, x5 per image:
  `says: goofi runs, but the browser did not open (...). Open http://127.0.0.1:28751/ in your
  browser.` gdbus: absent in Debian (libglib2.0-bin, Priority optional) and openSUSE
  (glib2-tools); present in Fedora (glib2) and Arch. Alpine: refused (musl).
  Real browser: NOT shown. Chrome as handler: `readers that name Chrome: 0`, 5 of 5, in both
  runs; Chrome started by the user for 20 s runs (exit 124, GPU and UPower messages). Cause not
  established (inference: a first-run dialog; not verified).
- macOS: Contents/MacOS/goofi-open is the main executable; it starts the launcher detached and
  ends. 48823339368 job 150117831482, x5: `open exit=0 serves 1.0.0 console=none page read 1;
  LaunchServices after: - x10; second open exit=0 page read 2; ...; Quit from the page: True,
  gone; ... goofi quit: True, gone; uninstall exit=0 seal=valid`. BROKEN exec form x5:
  `LaunchServices after: Foreground x10; second open ... page read 1`. Observations (once each):
  with the entry form, with LSUIElement or LSBackgroundOnly, the quit Apple event finds the app
  `not running`; with the exec form it times out after 15 s. Decision: the entry form, no keys, no
  window toolkit, no menu-bar item. "No icon bounces for ever" is inferred from the app not
  running after the open; nobody looked at the Dock.

Task 2, Quit: one op (`/api/quit`, `goofi quit [--force]`). Matrix rows on four systems:
Quit from the page, goofi quit, Quit while recording: held 5 of 5; BROKEN(quit-restarts),
(no-quit), (quit-records) failed 5 of 5 (Linux, x64, Arm in 48823339368; macOS in 48442354461
and 48823339368). Door cycles: Linux, Windows icon, macOS icon lines above.

Task 3, os::tell: Windows MessageBoxW (matrix: `a message box showed it and took a close
(MessageBoxW answered 1)`, 5 of 5, x64 and Arm); macOS CFUserNotificationDisplayAlert (declaration
read from the SDK header in the job; `answered 0, response 3`; not seen); Linux gdbus Notify
(dunst shows it, door lines above). BROKEN(untold) failed 5 of 5 on all four systems.

Task 4, the doors with the icon entries: lines above, five of five; the older doors still hold:
per-user setup x5 (150117831513, 150117831514), cycles 40 of 40 kept in both cycles jobs of 48823339368 (two
`[cycles] 40 cycles: kept 40, LOST 0` lines) and of 48814443347: 150086199083 `kept 40, LOST 0`, 150086199250 `kept 40, LOST 0`), macOS app, cask,
standard user x5.

## Open defect (not fixed)

macOS, round 13 row `trial: the system refuses to run the version on trial: held 4 of 5`
(48823339368, job 150117831482): the launcher said `the system refused to run version 2.0.0`,
1.0.0 served and the page asked, but the launcher did not print `did not finish its first start`.
Linux: 100 of 100 locally. Hypothesis (not proven): at the second plan() the update lock was busy,
and plan() then skips the check without a word. Needs a fixture before a fix.
macOS `terminal BROKEN(one-program)` (observed, not a control): 0 of 5, no text on the screen in
60 s; cause unknown; 48845111120 prints the screen.
Windows Arm icon door: a console window of wsl.exe appeared once in 48814443347 (not goofi's;
its parent was not recorded).

## cfg lines that remain

crates/update/src/os/mod.rs:26,29 (unix / windows module); crates/update/src/os/unix.rs:79
(opener path), :109, :138 (tell: macOS / other Unix); crates/matrix/src/os/mod.rs:6,9;
crates/matrix/src/os/unix.rs:31 (icon_is_the_entry); crates/mkrelease/src/main.rs:81,83;
crates/launcher/src/open.rs:10 `#![windows_subsystem = "windows"]` (no effect elsewhere).

## Local checks (tree of 77e51a8, logs/local/check2.txt)

clippy -D warnings with 0 warnings: Linux, x86_64-pc-windows-msvc, aarch64-pc-windows-msvc,
aarch64-apple-darwin, each with and without faults. cargo test 5 of 5 ok (the matrix test 1
passed each time). `[left] 3`: the check script and its shells matched their own pattern;
`pgrep` afterwards: 0. Locally 5 runs: icon entry held 5/5, terminal held 5/5, entry-typed failed
5/5.

## What a person must look at once

Windows: click the Start menu entry: no console flash shorter than 100 ms; the message box text;
Edge opens. macOS: the Dock while goofi serves and at the click; the alert text; a quarantined
download at first open. Linux: a click on GNOME and KDE; the notice on those desktops; a real
browser opens the page. The Quit button and the text after it.

## Not verified

The macOS result of 77e51a8 (run 48845111120 in progress). Any real screen. Chrome reading the
page. The cause of the spawn-refused 4 of 5 and of the macOS one-program row. The Windows icon
door ran as the runner's administrator account, not a standard account. trial.ps1 change is
measured only by the cycles jobs (no local pwsh).

## Roadmap text (proposed for "Install", replaces the "Start from an icon" item)

- Start from an icon: Windows: the Start menu entry runs goofi-open.exe, a GUI-subsystem program
  that starts `goofi open` with a console that has no window; goofi.exe stays the program of the
  terminal. Linux: install.sh writes ~/.local/share/applications/goofi.desktop (`goofi open`,
  Terminal=false). macOS: goofi-open is the main executable of Goofi.app and ends after the start,
  so the app does not stay in the Dock. Quit is one op: the page's button and `goofi quit`;
  refused while a recording runs unless the user confirms. When the browser does not open, goofi
  tells the URL natively: a message box (Windows), a CoreFoundation alert (macOS), a freedesktop
  notification through gdbus (Linux; without gdbus and a notification server the user sees
  nothing). Measured 5 of 5 with BROKEN controls on Linux, Windows x64 and Arm, macOS; not seen
  by a person.
