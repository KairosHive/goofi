# ---- r8/J: what binds is what the grant names; every allowed name has an address; C controls ----
# Loaded by win\sac-fragment.ps1 (dot-sourced in a try block). ObjBind-Prepare runs after
# ObjC-Prepare, before any policy; ObjBind-Run after ObjC-Run, in both stages. Only the prepare
# part starts the runner's cargo.
#
# One rule on the three systems: a system name binds from a library the grant names, or from a
# library that one of them re-exports, and from nothing else. On Windows a re-export is a
# forwarder in a granted DLL's export table: GetProcAddress follows it (kernel32 `HeapAlloc` lands
# in ntdll) and never searches the DLLs a granted DLL imports.
# `objhost names` asks this machine for every C name the loader allows without the system grant:
# each has an address, or is on the loader's list of names no compiler emits here (`caps::absent`).
# The runtime without c-glue has no C glue: the names MinGW-w64's headers declare and ucrtbase does
# not export (the stdio forms, frexpf, ldexpf, hypotf, sincos, sincosf, gettimeofday, and fabsf on
# x64) are its holes. A C node takes the runtime with c-glue.
# `objhost ccompare` gives the numbers of the C bundle as objects (zig 0.17.1, MinGW ABI) against
# the same bundle as a DLL that cargo and the runner's MSVC build (today's form; the stage with no
# policy only). Without fast-math both follow IEEE 754 in source order; a compiler may still
# contract a*b+c into one FMA (clang may, MSVC does not by default). BITS: every value has the same
# bits. ROUNDING: the largest difference is at most 1e-5 of the peak. `objhost cbench` times both
# forms, the order swapped each round (wall time on a shared runner: NOISY rows say nothing).
#
# EXPECTED (all INFERENCE; the counts are a prediction from MinGW-w64's def files):
#   [objbind: every allowed name binds or is stated, the runtime with c-glue] x5 exit=0 :: EVERY
#       ALLOWED NAME BINDS OR IS STATED :: Windows X86_64: 340 C names the loader allows without
#       the system grant; 193 have an address here; 147 have none ... STALE ... 0: ; MISSING ... 0:
#       (ARM64: Windows Aarch64, 191 and 149). A name under STALE or MISSING is a finding.
#   [objbind: the runtime without c-glue (its holes: the C glue names)] x5 exit=1 :: FAILED: HOLE ::
#       ... MISSING (no address, no reason) 13: fabsf, fprintf, frexpf, gettimeofday, hypotf, ldexpf,
#       printf, sincos, sincosf, snprintf, vfprintf, vprintf, vsnprintf (ARM64: 12, no fabsf)
#   [objbind: BROKEN a name nothing defines] x5 exit=1 :: FAILED: HOLE :: ... MISSING (no address,
#       no reason) 1: goofi_no_such_name
#   [objbind: binds, kernel32 HeapAlloc and CreateFileW] x5 exit=0 :: `HeapAlloc` binds from
#       `C:\Windows\SYSTEM32\ntdll.dll`, by a forwarder in the export table of a library the grant
#       names :: `CreateFileW` binds from `...KERNEL32.DLL`, a library the grant names (or from
#       `...KERNELBASE.dll` by a forwarder, where kernel32 forwards it)
#   [objbind: BROKEN binds, socket under a grant of kernel32 alone] x5 exit=0 :: REFUSED: `socket`
#       is in none of the libraries the grant names (kernel32.dll)
#   [objbind: BROKEN binds, a name setupapi imports and does not export] x5 exit=0 :: REFUSED:
#       `CreateFileW` is in none of the libraries the grant names (setupapi.dll)
#   prepare: [objbind: plain cargo, the C bundle with MSVC (today's form)] exit=0 :: cargo exit=0 in N s
#   baseline only:
#   [objbind: ccompare, test 6 (the whole soxr output)] x5 exit=0 :: input 6: obj against lib:
#       BITS or ROUNDING: 4410 values, ...
#   (test 1 is not compared: two of its values are a hash of the output's bytes, and rounding
#   changes a hash whole; test 6 compares every value. Run 41, Windows on Arm.)
#   [objbind: ccompare, test 0 (zstd: integers)] x5 exit=0 :: input 0: obj against lib: BITS: 6 values ...
#   [objbind: BROKEN ccompare, test 6, bound 0] x5 exit=0 :: BITS where the forms agree in every bit,
#       else DIFFERENT (a bound of 0 refuses any difference)
#   [objbind: cbench zstd 4,10 pass P] exit=0 :: linked N object(s) ... :: 9 rounds of 4,10, wall
#       time :: obj ms: median ... :: lib ms: median ... :: obj/lib median R[ NOISY] :: answer ...
#   [objbind: cbench soxr 5,10 pass P] exit=0 :: ... the same form
#   enforced: "objbind: the MSVC form is built in the stage with no policy; the compare and speed
#   lines are skipped"
# Other answers name the step: "FAILED: the forms answer differently" from cbench (zstd output of
# two compilers differs: a finding), "no dll of the C bundle" (the MSVC build failed: its log follows).

# The release machine's part, before a policy is live: the C bundle as today's form, a DLL that
# cargo and the runner's MSVC build. After ObjC-Prepare, which fetched the crates.
function ObjBind-Prepare {
    if (-not (Test-Path "$objc\home")) {
        Say 'objbind: no crates of the C bundle (see the objc prepare part); the MSVC form is not built'
        return
    }
    $target = "$objc\msvc-cb"
    Remove-Item $target -Recurse -Force -ErrorAction SilentlyContinue
    $env:CARGO_HOME = "$objc\home"
    $env:CARGO_TARGET_DIR = $target
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $t = Get-Date
    try {
        & cargo build --release --offline --locked --manifest-path "$objcSrc\cbundle\Cargo.toml" 2>"$target.log" | Out-Null
        $code = $LASTEXITCODE
    } finally {
        Remove-Item Env:\CARGO_HOME, Env:\CARGO_TARGET_DIR, Env:\RUSTFLAGS -ErrorAction SilentlyContinue
    }
    Say "[objbind: plain cargo, the C bundle with MSVC (today's form)] exit=$code :: cargo exit=$code in $([math]::Round(((Get-Date) - $t).TotalSeconds)) s"
}

function ObjBind-Run([string]$when, [string]$hostExe, [string]$rt) {
    Say "==== ${when}: what binds is what the grant names; every allowed name has an address (r8/J) ===="
    $h = "$objc\bin\objhost.exe"
    $crt = "$objc\bin\probe_rt.dll"
    if ((Test-Path $h) -and (Test-Path $crt)) {
        Five 'objbind: every allowed name binds or is stated, the runtime with c-glue' { & $h names $crt }
        Five 'objbind: BROKEN a name nothing defines' { & $h names $crt also goofi_no_such_name }
    } else {
        Say 'objbind: no c-glue host or runtime (see the objc prepare part); its names lines are skipped'
    }
    Five 'objbind: the runtime without c-glue (its holes: the C glue names)' { & $hostExe names $rt }
    Five 'objbind: binds, kernel32 HeapAlloc and CreateFileW' { & $hostExe binds kernel32.dll HeapAlloc,CreateFileW }
    Five 'objbind: BROKEN binds, socket under a grant of kernel32 alone' { & $hostExe binds kernel32.dll socket }
    Five 'objbind: BROKEN binds, a name setupapi imports and does not export' { & $hostExe binds setupapi.dll CreateFileW }

    if ($when -ne 'baseline') {
        Say 'objbind: the MSVC form is built in the stage with no policy; the compare and speed lines are skipped'
        return
    }
    $node = "$objc\$when-cb-node"
    if (-not ((Test-Path "$node\deps.list") -and (Test-Path $h))) {
        Say 'objbind: no node of the C bundle (see the objc lines); the compare and speed lines are skipped'
        return
    }
    $target = "$objc\msvc-cb"
    $lib = "$target\release\probe_cbundle.dll"
    if (-not (Test-Path $lib)) {
        Say 'objbind: no dll of the C bundle; the end of the log:'
        Get-Content "$target.log" -Tail 6 -ErrorAction SilentlyContinue | ForEach-Object { Say "    $_" }
        return
    }
    $g = 'environment,time,stdio'
    Five 'objbind: ccompare, test 6 (the whole soxr output)' { & $h ccompare - $g $crt $node $lib 6 }
    Five 'objbind: ccompare, test 0 (zstd: integers)' { & $h ccompare - $g $crt $node $lib 0 }
    Five 'objbind: BROKEN ccompare, test 6, bound 0' { & $h ccompare - $g $crt $node $lib 6 0 }
    # Speed: two passes of each row, the rows alternating; cbench swaps the order each round.
    foreach ($pass in 1, 2) {
        Try-Run "objbind: cbench zstd 4,10 pass $pass" { & $h cbench - $g $crt $node $lib '4,10' 9 }
        Try-Run "objbind: cbench soxr 5,10 pass $pass" { & $h cbench - $g $crt $node $lib '5,10' 9 }
    }
}
