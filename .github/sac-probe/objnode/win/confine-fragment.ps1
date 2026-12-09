# ---- r7/I begin: EXPECTED for the lines `objnode r7/I: ...` (after the r5/Y lines) ----
# Run 27 (x64 and arm64, both passes, 5 of 5): every confined child ended with -1073741502
# (0xC0000142 STATUS_DLL_INIT_FAILED) before its `main`; `CreateProcessW` succeeded. Cause judged
# most likely (REPORT from other projects, not measured here): a console program started with
# CREATE_NO_WINDOW gets a conhost.exe that its kernelbase starts as it loads; the child-process
# policy refuses that process, so kernelbase's init fails. The fix in confine.rs: a confined child
# starts with DETACHED_PROCESS (no console, no conhost) and STARTF_USESTDHANDLES (input none,
# output and error the parent's pipes or files). It gives the container nothing.
# EXPECTED with the fix:
#   r5/Y lines: `reach box :: token AppContainer true, in a job true :: [file, network, process]
#   -> [-5.0, -N, -M] :: child exit 0` (and strict); acg: `FAILED ... VirtualProtect ...`.
#   objnode r7/I: objhost.exe needs: KERNEL32, ADVAPI32, USERENV, WS2_32, bcryptprimitives, ntdll,
#   api-ms-win-core-synch :: at start of these: WS2_32.dll (no user32, gdi32, shell32, ole32).
#   objnode r7/I: context :: session N; window station ...; ALL APPLICATION PACKAGES on ...
#   objnode r7/I: context program folder ...\bin :: ALL APPLICATION PACKAGES: yes (the icacls line)
#   objnode r7/I: context Program Files C:\Program Files :: ALL APPLICATION PACKAGES: yes
#   step exit none :: x5 exit 0                                   (control: no layer)
#   step exit ac,childpol,job,mit-ext,ev :: x5 exit -1073741502   (BROKEN: the start of run 27)
#   step exit level:box|strict|acg :: x5 exit 0                   (the start `spawn` makes now)
#   step exit childpol :: x5 exit -1073741502 and step exit childpol,detached :: x5 exit 0
#   step exit ac,childpol,detached :: x5 exit 0; step cmd ac,childpol :: x5 exit -1073741502;
#   step cmd ac,childpol,detached :: x5 exit 7
#   step report ... :: said: report :: token AppContainer true, ...
# How to read the steps if they differ (each step adds ONE thing to the step above it):
#   only steps with childpol and without detached fail     -> the conhost cause; the fix holds
#   `exit ac` fails, `exit ac,detached` works               -> conhost in the container (desktop of
#                                                              conhost); the fix holds as well
#   `exit ac,detached` fails, `exit ac,desk-private` works  -> user32 loads at start and the
#                                                              container cannot open this desktop
#                                                              (see `needs` and `report ... user32`)
#   `exit ac` fails, `exit ac,cwd-bin` works                -> the current directory
#   one `exit ac,mit-*` or `exit job-*` fails alone         -> that mitigation bit or job limit
#   `report ...: named event in Local: ... os error`        -> the container's object directory
# Steps that GIVE the container more (named so in the step): desk-private (a new empty desktop of
# its own on this window station, with an entry for the container's SID). No step changes the ACL
# of an existing object; no step gives a capability.
# ---- r7/I end ----
# The confined child tier (r5/Y): `ObjConfine-Run`, called from ObjNode-Run after the probe node
# is built. A file of its own, loaded under try/catch, so that a mistake here costs
# this part and not the node lines. It reads the fragment's $objnode, $objnodeSrc, $objBench and
# $objBenchRows.
function ObjConfine-Run([string]$when, [string]$hostExe, [string]$rt) {
    # ---- r5/Y begin: the confined child tier ----
    # The same signed objhost.exe as a child in an AppContainer with no capability, in a job object
    # of one process, with the child-process policy; only the shared region's and the two events'
    # handles are inherited. The parent sends the node's objects through the region; the child
    # links them in memory where it runs. Reach.rs is the control: it reads a file the parent wrote
    # in the home directory, connects to a TCP port the parent listens on, and starts `cmd /C exit 3`.
    # Each answer is the result, or minus the Windows error code.
    # The AppContainer reads goofi's own files through the ACE that a per-user installer can set
    # on its own folder (ALL APPLICATION PACKAGES, read and execute): no administrator.
    & icacls "$objnode\bin" /grant '*S-1-15-2-1:(OI)(CI)(RX)' | Out-Null
    Say "objnode r5/Y: icacls ALL APPLICATION PACKAGES on bin: exit=$LASTEXITCODE"
    Five 'objnode r5/Y: one rustc call: the reach control' { ObjNode-Build "$objnodeSrc\node\reach_wrap.rs" 'reach' "$objnode\sdk" @('probe_sdk') "$objnode\$when-reach" }
    # EXPECTED x5 exit=0:
    #   open:   reach open :: token AppContainer false, in a job <true|false> :: [file, network, process] -> [18.0, 1.0, 3.0] :: child exit 0
    #           (the BROKEN variant: no confinement, all three succeed)
    #   box:    reach box :: token AppContainer true, in a job true :: [file, network, process] -> [-5.0, -N, -M] :: child exit 0
    #           file -5 (ERROR_ACCESS_DENIED); network a negative Winsock code (10013 refused or
    #           10060 timed out: an AppContainer without a capability reaches no loopback port);
    #           process a negative code (5: the child-process policy, or 1816: the job's quota)
    #   strict: the same as box (Win32k lockdown, extension points off, no remote images)
    #   acg:    reach acg :: FAILED in the child: the link in memory: VirtualProtect ...: os error N
    #           (BROKEN control: Arbitrary Code Guard forbids the executable memory the loader makes)
    # Other answers: "FAILED in the child: the runtime library: LoadLibraryExW(...): os error 5":
    # the AppContainer cannot read bin (the icacls line); "CreateProcessW: ..." or
    # "CreateAppContainerProfile: HRESULT ...": the start was refused (the line names the call).
    foreach ($level in 'open', 'box', 'strict', 'acg') {
        Five "objnode r5/Y: reach control, child $level" { & $hostExe reach $level $rt "$objnode\$when-reach" }
    }
    # A panic and a thread of the node inside the AppContainer (Probe.rs: input 1 panics, 2 starts a thread).
    # EXPECTED x5 exit=0: input 1 -> Err("panic: boom at call 1"); input 2 -> [500501.0].
    Five 'objnode r5/Y: probe node in the AppContainer, a panic' { & $hostExe reach box $rt "$objnode\$when-probe" 1 }
    Five 'objnode r5/Y: probe node in the AppContainer, a thread' { & $hostExe reach box $rt "$objnode\$when-probe" 2 }
    # The hop: one empty request and its reply through the region, events as the bell. Each run
    # prints its own numbers, so five lines with x1 each. EXPECTED: `child: token AppContainer
    # true, in a job true` for box, the round trip in ns. Linux x86-64 (r5/Y, a VM): spin 0.7 to
    # 1.4 us back to back; a wake from a park 20 to 30 us for each direction on this VM.
    foreach ($mode in 'block', 'spin:50000') {
        foreach ($level in 'open', 'box') {
            Five "objnode r5/Y: hop event $mode $level, back to back" { & $hostExe hop event $mode $level --rounds 9 --calls 20000 }
        }
        Five "objnode r5/Y: hop event $mode box, one request every 1333 us" { & $hostExe hop event $mode box --rounds 9 --calls 750 --pace-us 1333 }
    }
    # The bench rows of round 4 with two more forms: the objects in the AppContainer child, the
    # event bell blocking and with a 50 us spin. Read the lines as the round 4 bench lines (see
    # ObjBench-Run); `box-event` and `box-event-spin` are over today's DLL. EXPECTED: replies
    # bit-equal on every row; on Linux (r5/Y) the blocking form lost most on the cheap rows (the
    # wake of a parked child), the spin form lost the copy of the frame and about 1 us.
    if (Test-Path "$objnode\bin\objhost-bench.exe") {
        foreach ($row in $objBenchRows[0..($objBenchRows.Count - 2)]) {
            $name = ObjBench-Name $row
            $type = [IO.Path]::GetFileNameWithoutExtension($row[1])
            $more = $row[3]
            $o = "$objBench\obj\$name"
            Try-Run "bench r5/Y $($row[2]), confined child" { & "$objnode\bin\objhost-bench.exe" bench $row[0] $type --lib lib "$objBench\dll\$name.dll" --obj obj $o --child box-event $o event block box --child box-event-spin $o event spin:50000 box --row $row[2] --rt "$objnode\bin\goofi_rt.dll" --rounds 9 --ms 100 @more }
        }
    }
    # ---- r5/Y end ----

    # ---- r7/I begin: why the confined child does not start (see the head of this file) ----
    # The import tables: a DLL a program imports is loaded and initialized before `main`.
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $dumpbin = $null
    if (Test-Path $vswhere) { $dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\dumpbin.exe' | Select-Object -First 1 }
    Say "objnode r7/I: dumpbin: $dumpbin"
    if ($dumpbin) {
        $files = @("$objnode\bin\objhost.exe", "$objnode\bin\probe_rt.dll", "$objnode\bin\goofi_rt.dll", "$objnode\bin\objhost-bench.exe")
        foreach ($d in 'userenv.dll', 'ws2_32.dll', 'advapi32.dll', 'bcryptprimitives.dll', 'profapi.dll') { $files += "$env:SystemRoot\System32\$d" }
        foreach ($f in $files) {
            if (-not (Test-Path $f)) { continue }
            $now = 'needs'
            $lists = @{ 'needs' = @(); 'delay' = @() }
            foreach ($line in (& $dumpbin /nologo /dependents $f)) {
                if ($line -match 'delay load dependencies') { $now = 'delay' }
                elseif ($line -match '^\s+(\S+\.dll)\s*$') { $lists[$now] += $Matches[1] }
            }
            $gui = @($lists['needs'] | Where-Object { $_ -match '^(user32|gdi32|shell32|ole32|ws2_32|win32u|imm32|combase)\.dll$' })
            Say "objnode r7/I: $(Split-Path -Leaf $f) needs: $($lists['needs'] -join ', ') :: delay-loads: $($lists['delay'] -join ', ') :: at start of these: $($gui -join ', ')"
        }
    }
    # What the parent sees: session, window station, desktop, and the ACLs a child meets.
    $global:LASTEXITCODE = $null
    & $hostExe reach-diag context 2>&1 | ForEach-Object { Say "objnode r7/I: $_" }
    Say "objnode r7/I: context exit=$LASTEXITCODE"
    # The steps: a child and a spec, each spec adds ONE thing (tokens: see confine.rs, `reach-diag`).
    # `exit` is the minimal child (it ends with 0 at the start of `main`); `cmd` is System32's
    # cmd.exe /d /c exit 7 (a system program, read through System32's own ACL); `report` prints the
    # child's own view. Each step runs 5 times; the run stops after 45 s (a line says so).
    $steps = @(
        'exit', 'none',
        'exit', 'level:open',
        'exit', 'ac,childpol,job,mit-ext,ev',
        'exit', 'level:box',
        'exit', 'level:strict',
        'exit', 'level:acg',
        'exit', 'ac',
        'exit', 'childpol',
        'exit', 'job',
        'exit', 'job-one',
        'exit', 'job-ui',
        'exit', 'ac,childpol',
        'exit', 'ac,job',
        'exit', 'ac,mit-ext',
        'exit', 'ac,mit-win32k',
        'exit', 'ac,mit-noremote',
        'exit', 'ac,mit-acg',
        'exit', 'ac,ev',
        'exit', 'ac,std-null',
        'exit', 'ac,cwd-bin',
        'exit', 'ac,desk-empty',
        'exit', 'ac,desk-same',
        'exit', 'ac,desk-private',
        'exit', 'ac,detached',
        'exit', 'ac,childpol,detached',
        'exit', 'childpol,detached',
        'exit', 'ac,job,detached',
        'exit', 'ac,console',
        'exit', 'level:box,cwd-bin',
        'exit', 'level:box,desk-private',
        'cmd', 'ac',
        'cmd', 'ac,childpol',
        'cmd', 'ac,childpol,detached',
        'cmd', 'level:box',
        'report', 'level:box,std-pipe',
        'report', 'level:strict,std-pipe',
        'report', 'ac,detached,std-pipe',
        'report', 'ac,detached,std-pipe,cwd-bin',
        'report', 'level:open,std-pipe'
    )
    $global:LASTEXITCODE = $null
    & $hostExe reach-diag steps 5 $steps 2>&1 | ForEach-Object { Say "objnode r7/I: $_" }
    Say "objnode r7/I: steps exit=$LASTEXITCODE"
    # ---- r7/I end ----
}
