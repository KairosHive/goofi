# ---- r8/K begin: crates a node author names, with no system grant ----
# The bundle is objnode\deps\crates: one node (Crates.rs) and the crates goofi's users are likely
# to name, each case a `--cfg crates_<case>` of the same node that calls its crate once. This part
# runs the cases whose class set on Windows the r8/K changes decide (the checked GetModuleHandleA
# and GetProcAddress of `objload::bounded`), each against today's DLL.
#
# EXPECTED, each line x5, with no policy and under the enforced policy unless the line says.
# INFERENCE: not run on Windows. The sets A are those of the cross build with rustc 1.100.1 (the
# runner's compiler) and the patched `capscan`; another compiler may give another set (run 36).
#   [objcrates: cargo build of the crates bundle (N crates)] exit=0
#   [objcrates: one rustc call, case C] exit=0 :: N object files (N bytes), 0 PE files
#   [objcrates: objects + rlibs, case C, grant: the asked classes] exit=0 :: LOADED asks `A` grant
#       `A`, ... :: call [1.0] -> R
#     with (C, A, R): parking_lot (time,stdio, [2.0]); dashmap (time,stdio, [2.0, 1.0]);
#       atomic_wait (none, [2.0]); num_cpus (none, [2.0]); getrandom (none, [2.0]); uuid (none,
#       [37.0]); socket2 (network,system, [2.0]; the libraries of every line are
#       kernel32.dll,ws2_32.dll, used only under a system grant).
#       The base loader (59f32e5) asks time,stdio,system for parking_lot 0.13 and dashmap
#       (GetModuleHandleA, GetProcAddress) and system for num_cpus (GetSystemInfo).
#       socket2 is the control that still asks system: WSASocketW makes a socket.
#   [objcrates: today's form, a DLL built on this machine, case C]
#       no policy:  exit=0 :: LIBRARY :: call [1.0] -> R   (R equal to the line above)
#       enforced:   exit=1 :: FAILED: Windows did not load ...: os error 4551
#   [objcrates: BROKEN parking_lot 0.13, grant none] exit=0 :: REFUSED: the node asks for time
#       (Sleep) ... and the grant holds `none`  (the gate still holds the classes that remain)
$objcratesSrc = "$here\objnode\deps\crates"
# Each case: the name, the grant (the asked classes), the package `name@version` cargo builds.
$objcratesCases = @(
    @('parking_lot', 'time,stdio', 'parking_lot@0.13.0'),
    @('dashmap', 'time,stdio', 'dashmap@6'),
    @('atomic_wait', 'none', 'atomic-wait@1'),
    @('num_cpus', 'none', 'num_cpus@1'),
    @('getrandom', 'none', 'getrandom@0.4.4'),
    @('uuid', 'none', 'uuid@1'),
    @('socket2', 'network,system', 'socket2@0.6')
)

# The release machine's part: cargo builds the crates of the cases to rlibs, and each case as
# today's DLL (the control).
function ObjCrates-Prepare {
    $dir = "$objnode\crates"
    New-Item -ItemType Directory -Force $dir, "$dir\rlibs", "$dir\pm" | Out-Null
    $triple = ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
    $direct = @($objcratesCases | ForEach-Object { $_[2] })
    $pkgs = foreach ($p in $direct) { '-p'; $p }
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:CARGO_TARGET_DIR = "$dir\t"
    $start = Get-Date
    try {
        $json = & cargo build --release --target $triple --manifest-path "$objcratesSrc\Cargo.toml" @pkgs --message-format=json 2>"$dir\build.err"
        Say "objcrates: cargo build of the crates bundle ($($direct.Count) crates): exit=$LASTEXITCODE in $([int]((Get-Date) - $start).TotalSeconds) s"
    } finally {
        Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    }
    Get-Content "$dir\build.err" -Tail 3 | ForEach-Object { Say "    $_" }
    $externs = @()
    # The directories of import libraries that a build script names (`windows.lib` of an older
    # windows-sys, which atomic-wait uses): only the control's linker reads them (run 44: the
    # control of atomic_wait did not link without them). The object path has no linker.
    $native = @()
    foreach ($line in $json) {
        if (-not $line.StartsWith('{')) { continue }
        $m = $line | ConvertFrom-Json
        if ($m.reason -eq 'build-script-executed') { foreach ($l in $m.linked_paths) { if ($native -notcontains $l) { $native += $l } } }
        if ($m.reason -ne 'compiler-artifact') { continue }
        foreach ($f in $m.filenames) {
            if (($m.target.kind -contains 'proc-macro') -and $f.EndsWith('.dll')) { Copy-Item $f "$dir\pm" -Force }
            if (($m.target.kind -contains 'lib') -and $f.EndsWith('.rlib') -and $f.Contains("\$triple\")) {
                Copy-Item $f "$dir\rlibs" -Force
                # The direct dependency of the bundle: the package `name@version` names, as cargo
                # spells it in the package id (`...#getrandom@0.4.4`).
                foreach ($spec in $direct) {
                    if ($m.package_id.Contains("#$spec")) { $externs += "$($m.target.name)=$dir\rlibs\$(Split-Path $f -Leaf)" }
                }
            }
        }
    }
    Set-Content "$dir\externs.txt" $externs
    $cert = Test-Signer
    Get-ChildItem "$dir\pm" -Filter *.dll | ForEach-Object { Set-AuthenticodeSignature -FilePath $_.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    Say "objcrates: $(@(Get-ChildItem "$dir\rlibs" -Filter *.rlib).Count) rlibs, externs: $($externs.Count), proc macros: $(@(Get-ChildItem "$dir\pm" -Filter *.dll).Count)"
    $ext = foreach ($e in $externs) { '--extern'; $e }
    $nat = foreach ($l in $native) { '-L'; $l }
    Say "objcrates: import library directories for the control: $($native.Count)"
    $sdkRlib = (Get-ChildItem "$objnode\sdk" -Filter 'libprobe_sdk-*.rlib' | Select-Object -First 1).FullName
    foreach ($case in $objcratesCases) {
        $c = $case[0]
        Try-Run "objcrates: the control, case $c as a DLL (rustc and link.exe of this machine)" {
            & "$tc\bin\rustc.exe" --edition 2021 --crate-name crates_control --crate-type cdylib -C opt-level=3 -C codegen-units=16 -C panic=unwind `
                -C target-feature=+crt-static --cfg "crates_$c" --extern "probe_sdk=$sdkRlib" -L "dependency=$objnode\sdk" @ext @nat -L "dependency=$dir\rlibs" `
                -L "dependency=$dir\pm" -o "$dir\crates-$c.dll" "$objcratesSrc\crates_cdylib.rs"
        }
    }
}

# The user's machine: ONE rustc call per case, the link in memory with the rlibs, today's DLL
# beside it, and the BROKEN control.
function ObjCrates-Run([string]$when, [string]$hostExe, [string]$rt) {
    $dir = "$objnode\crates"
    if (-not (Test-Path "$dir\externs.txt")) {
        Say "objcrates: no crates bundle was prepared; this part is skipped"
        return
    }
    Say "==== ${when}: crates a node author names, with no system grant (r8/K) ===="
    $more = @()
    foreach ($e in (Get-Content "$dir\externs.txt")) { $more += '--extern'; $more += $e }
    $more += '-L'; $more += "dependency=$dir\rlibs"
    $more += '-L'; $more += "dependency=$dir\pm"
    foreach ($case in $objcratesCases) {
        $c = $case[0]
        $node = "$objnode\$when-crates-$c"
        Five "objcrates: one rustc call, case $c" { ObjNode-Build "$objcratesSrc\crates_wrap.rs" 'crates' "$objnode\sdk" @('probe_sdk') $node ($more + @('--cfg', "crates_$c")) }
        Copy-Item "$dir\rlibs\*" $node -Force
        Five "objcrates: objects + rlibs, case $c, grant: the asked classes" { & $hostExe sys 'kernel32.dll,ws2_32.dll' $case[1] $rt $node 1 }
        Five "objcrates: today's form, a DLL built on this machine, case $c" { & $hostExe cdylib "$dir\crates-$c.dll" 1 }
    }
    Five 'objcrates: BROKEN parking_lot 0.13, grant none' { & $hostExe sys 'kernel32.dll' 'none' $rt "$objnode\$when-crates-parking_lot" 1 }
}
# ---- r8/K end ----
