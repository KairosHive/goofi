# ---- r7/H begin: the loader keeps only what the node reaches ----
# The loader links each section that the node's entries reach, as `link.exe /OPT:REF` does for
# today's DLL, and no other: a COMDAT section that no kept section names gets no memory, and the
# capability gate classifies only the names that kept sections ask for. The bundle is
# objnode\deps\reach: one node (Reach.rs) and plain crates (parking_lot, rand, tokio), each case
# a `--cfg reach_<case>` of the same node. A case calls its crate once; input 1 gives the reply.
#
# EXPECTED, each line x5, with no policy and under the enforced policy unless the line says:
#   [objreach: cargo build of the reach bundle (3 crates)] exit=0
#   [objreach: one rustc call, case C] exit=0 :: N object files (N bytes), 0 PE files
#   [objreach: objects + rlibs, case C, grant: the asked classes] exit=0 :: LOADED asks `A` grant `A`, ...
#       :: call [1.0] -> R
#     with (A, R): none (none, [2.0]); parking_lot (time,stdio,system, [2.0]); rand (stdio, [2.0]);
#     tokio (threads,environment,stdio, [2.0]). The set is that of rustc 1.100.1, the runner's:
#     there the parking_lot node holds std's abort path (`Stderr::write`); rustc 1.97 gives
#     `time,system`.
#   [objreach: today's form, a DLL built on this machine, case C]
#       no policy:  exit=0 :: LIBRARY :: call [1.0] -> R   (R equal to the line above)
#       enforced:   exit=1 :: FAILED: Windows did not load ...: os error 4551
#   [objreach: BROKEN parking_lot, grant without system] exit=0 :: REFUSED: the node asks for system
#       (GetModuleHandleA, GetProcAddress) and the grant holds `time,stdio`
#       r8/L, INFERENCE (from `capscan --grant` of objects cross-built with rustc 1.100.1, both
#       Windows targets): the line goes on ". why system: probe_node -> reach::probe_node::TABLE
#       [a table of 3 pointers] -> probe_sdk::call::<Reach> -> <Reach as Node>::process (reach) ->
#       <RawMutex>::lock_slow (parking_lot) -> <WordLock>::lock_slow (parking_lot_core) ->
#       <Backend>::create (parking_lot_core) -> `GetModuleHandleA`"
# ---- r8/L begin: the refusal says why ----
#   [objreach: BROKEN parking_lot, grant without stdio (r8/L: the refusal says why)] x5 exit=0 ::
#       REFUSED: the node asks for stdio (<std::sys::stdio::windows::Stderr as
#       core::io::write::Write>::write) and the grant holds `time,system`. why stdio: probe_node ->
#       reach::probe_node::TABLE [a table of 3 pointers] -> probe_sdk::call::<Reach> -> <Reach as
#       Node>::process (reach) -> <RawMutex>::lock_slow (parking_lot) -> <Storage<ThreadData,
#       ()>>::get_or_init_slow::<__rust_std_internal_init_fn> (std) -> <Stderr as Write>::write_fmt
#       (std) -> an anonymous constant [a table of 4 pointers] -> <Adapter<Stderr> as
#       Write>::write_str (core) -> <Stderr as Write>::write_all (std) -> `<Stderr as Write>::write`
#     INFERENCE, as above (x64 and ARM64 give the same text there). The step that holds the cause
#     is `get_or_init_slow` (std's lazy thread-local, instantiated in parking_lot's object for
#     parking_lot_core's THREAD_DATA): rustc 1.100.1 puts std's "fatal runtime error" output there,
#     rustc 1.97 does not. Any other answer than REFUSED with "why stdio:" is a finding.
# ---- r8/L end ----
# Before r7/H every case asked `threads,environment,time,stdio,system` (the sections of all the
# rlibs); a line that asks more than its A names a kept section to review (`capscan --imports`).
$objreachSrc = "$here\objnode\deps\reach"
$objreachCases = @(@('none', 'none'), @('parking_lot', 'time,stdio,system'), @('rand', 'stdio'), @('tokio', 'threads,environment,stdio'))

# The release machine's part: cargo builds the crates of the cases to rlibs, and each case as
# today's DLL (the control).
function ObjReach-Prepare {
    $dir = "$objnode\reach"
    New-Item -ItemType Directory -Force $dir, "$dir\rlibs", "$dir\pm" | Out-Null
    $triple = ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:CARGO_TARGET_DIR = "$dir\t"
    $start = Get-Date
    try {
        $json = & cargo build --release --target $triple --manifest-path "$objreachSrc\Cargo.toml" -p parking_lot -p rand -p tokio --message-format=json 2>"$dir\build.err"
        Say "objreach: cargo build of the reach bundle (3 crates): exit=$LASTEXITCODE in $([int]((Get-Date) - $start).TotalSeconds) s"
    } finally {
        Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    }
    Get-Content "$dir\build.err" -Tail 3 | ForEach-Object { Say "    $_" }
    $direct = @('parking_lot', 'rand', 'tokio')
    $externs = @()
    foreach ($line in $json) {
        if (-not $line.StartsWith('{')) { continue }
        $m = $line | ConvertFrom-Json
        if ($m.reason -ne 'compiler-artifact') { continue }
        foreach ($f in $m.filenames) {
            # Paths from cargo's messages: a cargo from 1.100 has no fixed `release\deps`.
            if (($m.target.kind -contains 'proc-macro') -and $f.EndsWith('.dll')) { Copy-Item $f "$dir\pm" -Force }
            if (($m.target.kind -contains 'lib') -and $f.EndsWith('.rlib') -and $f.Contains("\$triple\")) {
                Copy-Item $f "$dir\rlibs" -Force
                if ($direct -contains $m.target.name) { $externs += "$($m.target.name)=$dir\rlibs\$(Split-Path $f -Leaf)" }
            }
        }
    }
    Set-Content "$dir\externs.txt" $externs
    # The proc macros of the closure stand for goofi's prebuilt, signed set (rustc loads them).
    $cert = Test-Signer
    Get-ChildItem "$dir\pm" -Filter *.dll | ForEach-Object { Set-AuthenticodeSignature -FilePath $_.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    Say "objreach: $(@(Get-ChildItem "$dir\rlibs" -Filter *.rlib).Count) rlibs, externs: $($externs.Count), proc macros: $(@(Get-ChildItem "$dir\pm" -Filter *.dll).Count)"
    $ext = foreach ($e in $externs) { '--extern'; $e }
    $sdkRlib = (Get-ChildItem "$objnode\sdk" -Filter 'libprobe_sdk-*.rlib' | Select-Object -First 1).FullName
    foreach ($case in $objreachCases) {
        $c = $case[0]
        Try-Run "objreach: the control, case $c as a DLL (rustc and link.exe of this machine)" {
            & "$tc\bin\rustc.exe" --edition 2021 --crate-name reach_control --crate-type cdylib -C opt-level=3 -C codegen-units=16 -C panic=unwind `
                -C target-feature=+crt-static --cfg "reach_$c" --extern "probe_sdk=$sdkRlib" -L "dependency=$objnode\sdk" @ext -L "dependency=$dir\rlibs" `
                -L "dependency=$dir\pm" -o "$dir\reach-$c.dll" "$objreachSrc\reach_cdylib.rs"
        }
    }
}

# The user's machine: ONE rustc call per case, the link in memory with the rlibs, today's DLL
# beside it, and the BROKEN control.
function ObjReach-Run([string]$when, [string]$hostExe, [string]$rt) {
    $dir = "$objnode\reach"
    if (-not (Test-Path "$dir\externs.txt")) {
        Say "objreach: no reach bundle was prepared; this part is skipped"
        return
    }
    Say "==== ${when}: the loader keeps only what the node reaches ===="
    $more = @()
    foreach ($e in (Get-Content "$dir\externs.txt")) { $more += '--extern'; $more += $e }
    $more += '-L'; $more += "dependency=$dir\rlibs"
    $more += '-L'; $more += "dependency=$dir\pm"
    foreach ($case in $objreachCases) {
        $c = $case[0]
        $node = "$objnode\$when-reach-$c"
        Five "objreach: one rustc call, case $c" { ObjNode-Build "$objreachSrc\reach_wrap.rs" 'reach' "$objnode\sdk" @('probe_sdk') $node ($more + @('--cfg', "reach_$c")) }
        Copy-Item "$dir\rlibs\*" $node -Force
        Five "objreach: objects + rlibs, case $c, grant: the asked classes" { & $hostExe sys 'kernel32.dll' $case[1] $rt $node 1 }
        Five "objreach: today's form, a DLL built on this machine, case $c" { & $hostExe cdylib "$dir\reach-$c.dll" 1 }
    }
    Five 'objreach: BROKEN parking_lot, grant without system' { & $hostExe sys 'kernel32.dll' 'time,stdio' $rt "$objnode\$when-reach-parking_lot" 1 }
    # ---- r8/L begin ----
    Five 'objreach: BROKEN parking_lot, grant without stdio (r8/L: the refusal says why)' { & $hostExe sys 'kernel32.dll' 'time,system' $rt "$objnode\$when-reach-parking_lot" 1 }
    # ---- r8/L end ----
}
# ---- r7/H end ----
