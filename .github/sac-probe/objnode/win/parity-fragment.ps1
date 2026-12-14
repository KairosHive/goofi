# ---- r13/W begin: one case list under the policy: `ObjParity-Prepare`, `ObjParity-Run` ----
# The parity driver (objnode\win\parity: the node cases of the object loader, the same list and
# the same lines on Linux, Windows and macOS) in the stages of this probe, beside the script
# sets. No script case is removed.
#
# The release machine's part (`ObjParity-Prepare`, at the end of ObjNode-Prepare, no policy
# yet): parity.exe of the one cargo build of ObjNode-Prepare gets the signature that
# objhost.exe gets there, and stands in a directory of its own with a copy of the signed
# objhost.exe, of the signed probe_rt.dll and of the SDK rlib. The driver then makes every crate
# bundle of its list (`parity <tree> <work> bundles`: cargo and the machine's linker, as
# ObjReach-Prepare; `reach` and `pool-bundle`), and the proc macros of those bundles are signed
# as ObjReach-Prepare signs its own.
# The user's machine (`ObjParity-Run`, at the end of ObjNode-Run, so in each stage that runs the
# script sets): `parity <tree> <work> built`, with a PATH that holds the minimal toolchain and
# Windows alone, as ObjNode-Build. The driver starts rustc.exe once for each node and
# objhost.exe five times for each case, and nothing else.
#
# How to read the output. Every line of the driver is printed as it is:
#   PARITY-TARGET <triple> | <rustc> | windows
#   BUILD <step> | ok | ...
#   PARITY <case> | x5 | exit=<code> | <answer>
#   FACTS  <case> | <numbers of the link>
#   PARITY-END cases=<n> five-of-five=<n> other=<n> build-errors=<n>
# EXPECTED in each stage: the `PARITY` lines that the loader probe prints for the same system
# (.github/loader-probe, part parity), and
#   PARITY-END cases=97 five-of-five=97 other=0 build-errors=0
# Then, in a stage after `baseline`:
#   [objparity: <stage> against baseline] PARITY-SAME 97 lines equal, 0 differ
# with a line `PARITY-DIFF baseline: ...` or `PARITY-DIFF <stage>: ...` before it for each
# `PARITY` line that one of the two has and the other has not.
# Other answers name the step:
#   "BUILD setup | ..."                    objhost.exe, probe_rt.dll or the SDK rlib is not beside the driver
#   "BUILD <node> | FAILED | rustc ..."    rustc.exe did not make the objects of that node
#   "BUILD <bundle> | FAILED | ...externs.txt..."  the prepare stage made no such bundle
#   "PARITY <case> | x5 | exit=not started | ..."     Windows did not start objhost.exe
#   "[objparity: the driver] REFUSED :: ..."           Windows did not start parity.exe
$objparity = "$objnode\parity"

function ObjParity-Prepare {
    $made = "$objnode\t\release\parity.exe"
    if (-not (Test-Path $made)) {
        Say "objparity: the cargo build of the prepare stage made no parity.exe; this part is skipped"
        return
    }
    $cert = Test-Signer
    New-Item -ItemType Directory -Force "$objparity\bin", "$objparity\w" | Out-Null
    Copy-Item $made, "$objnode\bin\objhost.exe", "$objnode\bin\probe_rt.dll" "$objparity\bin" -Force
    Get-ChildItem "$objnode\sdk" -Filter 'libprobe_sdk-*.rlib' | Copy-Item -Destination "$objparity\bin" -Force
    $r = Set-AuthenticodeSignature -FilePath "$objparity\bin\parity.exe" -Certificate $cert -HashAlgorithm SHA256
    Say "objparity: parity.exe signed: $($r.Status), $((Get-Item "$objparity\bin\parity.exe").Length) bytes; beside it: $(States @(Get-ChildItem "$objparity\bin" -Include *.exe, *.dll -Recurse)), $(@(Get-ChildItem "$objparity\bin" -Filter *.rlib).Count) SDK rlib"
    $start = Get-Date
    Try-Run 'objparity: the crate bundles of the list (cargo and the linker of this machine)' {
        & "$objparity\bin\parity.exe" "$here\objnode" "$objparity\w" bundles
    }
    # Each bundle's directory walked by name: a wildcard in the middle of a path reads two ways.
    $inBundles = { param([string]$sub, [string]$filter) @(Get-ChildItem "$objparity\w" -Directory -ErrorAction SilentlyContinue | ForEach-Object { Get-ChildItem (Join-Path $_.FullName $sub) -Filter $filter -ErrorAction SilentlyContinue }) }
    $pm = @(& $inBundles 'pm' '*.dll')
    $rlibs = @(& $inBundles 'rlibs' '*.rlib')
    foreach ($f in $pm) { Set-AuthenticodeSignature -FilePath $f.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    Say "objparity: the bundles in $([int]((Get-Date) - $start).TotalSeconds) s: $($rlibs.Count) rlibs, proc macros signed: $($pm.Count)"
}

function ObjParity-Run([string]$when) {
    $driver = "$objparity\bin\parity.exe"
    if (-not (Test-Path $driver)) {
        Say "objparity: no parity.exe (see the prepare stage); this part is skipped"
        return
    }
    Say "==== ${when}: the parity driver, the case list of the loader probe ===="
    Say "objparity: parity.exe signature $((Get-AuthenticodeSignature $driver).Status); objhost.exe $((Get-AuthenticodeSignature "$objparity\bin\objhost.exe").Status); probe_rt.dll $((Get-AuthenticodeSignature "$objparity\bin\probe_rt.dll").Status)"
    $log = "$objparity\$when.log"
    Remove-Item $log -Force -ErrorAction SilentlyContinue
    $saved = $env:PATH
    $env:PATH = "$objnode\mini\bin;$env:SystemRoot\System32"
    $start = Get-Date
    $global:LASTEXITCODE = $null
    try {
        & $driver "$here\objnode" "$objparity\w" built 2>"$objparity\$when.err" | Set-Content $log
        $code = $LASTEXITCODE
    } catch {
        Say "[objparity: the driver] REFUSED :: $($_.Exception.Message)"
        return
    } finally {
        $env:PATH = $saved
    }
    Get-Content $log -ErrorAction SilentlyContinue | ForEach-Object { Say $_ }
    Say "objparity: ${when}: the driver ended with exit=$code in $([int]((Get-Date) - $start).TotalSeconds) s"
    Get-Content "$objparity\$when.err" -Tail 5 -ErrorAction SilentlyContinue | ForEach-Object { Say "    stderr: $_" }
    if (($when -ne 'baseline') -and (Test-Path "$objparity\baseline.log")) {
        $a = @(Get-Content "$objparity\baseline.log" | Where-Object { $_ -clike 'PARITY *' })
        $b = @(Get-Content $log -ErrorAction SilentlyContinue | Where-Object { $_ -clike 'PARITY *' })
        $gone = @($a | Where-Object { $b -cnotcontains $_ })
        $new = @($b | Where-Object { $a -cnotcontains $_ })
        foreach ($line in $gone) { Say "PARITY-DIFF baseline: $line" }
        foreach ($line in $new) { Say "PARITY-DIFF ${when}: $line" }
        Say "[objparity: $when against baseline] PARITY-SAME $($a.Count - $gone.Count) lines equal, $($gone.Count + $new.Count) differ"
    }
}
# ---- r13/W end ----
