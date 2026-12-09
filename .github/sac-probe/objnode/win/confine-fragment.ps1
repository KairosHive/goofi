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
}
