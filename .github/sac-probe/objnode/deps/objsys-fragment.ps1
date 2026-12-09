# ---- r6/C begin: a node that brings its own device code, under the system grant ----
# A bundle may call the system's own libraries through its dependencies: serialport (setupapi,
# cfgmgr32, advapi32, kernel32), socket2 (ws2_32), midir (winmm), the `windows` crate (WinRT:
# combase and the winrt API sets), libloading (LoadLibraryExW). Today such a bundle is a cargo
# cdylib that Windows loads; under Smart App Control that DLL, made on the machine, is refused.
# Here the node is ONE rustc call (objects), its dependencies are rlibs, and the signed host links
# all of them in memory. The user grants the class `system` for this bundle with the list of DLLs
# it names: every system name is bound from those DLLs alone, each loaded from System32
# (Microsoft-signed), the DLL of each name read from the import records in the rlibs (raw-dylib
# crates) or in the import library of windows-targets 0.52. A `LoadLibrary*` call of the bundle
# goes to goofi's checked version, which opens a DLL of System32 alone.
#
# The bundle is objnode\deps\sys (Cargo.toml, Sys.rs, sysdep). Tests by input: 0 serial ports,
# 2 a UDP and a TCP round trip on the loopback, 3 MIDI input ports, 4 the default Bluetooth
# adapter through WinRT, 6 ucrtbase.dll opened by the dependency itself.
#
# EXPECTED, each line x5, with no policy and under the enforced policy unless the line says:
#   [objsys: one rustc call: the device node against its rlibs] exit=0 :: 14 object files (N bytes), 0 PE files
#   [objsys: objects + rlibs, grant system, test T: ...] exit=0 :: LOADED asks `network,processes,
#       environment,time,system` grant `...,system`, N objects, N symbols of the runtime, N C
#       symbols, N pointer slots, N stubs :: call [T.0] -> R
#     with R: test 0 [N] (the COM ports of the runner, often [0.0]); test 2 [3.0, 1.0, 1.0];
#     test 3 [N] (MIDI inputs, often [0.0]); test 4 Err("panic: WinRT BluetoothAdapter: ...") or
#     [0.0]/[1.0] when the runner has an adapter; test 6 [1.0]
#   [objsys: today's form, a DLL built on this machine, test T: ...]
#       no policy:  exit=0 :: LIBRARY :: call [T.0] -> R   (R equal to the line above, word for word)
#       enforced:   exit=1 :: FAILED: Windows did not load ...sys-control.dll: os error 4551
#   [objsys: BROKEN grant without system] exit=0 :: REFUSED: the node asks for system (NAME, NAME,
#       NAME, and N more) and the grant holds `files,network,processes,threads,environment,time,stdio`
#   [objsys: BROKEN a DLL by a path outside System32] exit=0 :: REFUSED: the grant's libraries:
#       `...\fake\ucrtbase.dll`: name a DLL by its file name alone; the loader takes it from System32
#   [objsys: BROKEN the grant names kernel32.dll alone] exit=1 :: FAILED: ... `NAME` is neither a
#       symbol of the runtime library nor one of the C symbols a node may use  (a name of winmm,
#       ws2_32, setupapi ...: its import record names a DLL the grant does not hold)
#   [objsys: BROKEN the dependency opens a DLL outside System32 (objects: checked LoadLibraryExW)]
#       exit=0 :: LOADED ... :: call [7.0] -> Err("panic: ...") (error 5, access denied: a copy of
#       System32's own ucrtbase.dll, Microsoft-signed, refused because of its place)
#   [objsys: the same in today's form] no policy: exit=0 :: LIBRARY :: call [7.0] -> [1.0]
#       (the system loader opens the copy: Smart App Control judges the signature, not the place);
#       enforced: os error 4551 (the control DLL itself)
#   Other answers name the step: "FAILED: the link in memory: the node asks for unknown, which no
#   grant holds (NAME)" (a Rust name of no class: review it in caps.rs); "is not in System32" (a DLL
#   of the list that this Windows does not have); "cargo build of the device bundle: exit=101" (the
#   release machine's part: read build.err).
$objsysSrc = "$here\objnode\deps\sys"
$objsysDlls = 'kernel32.dll,advapi32.dll,setupapi.dll,cfgmgr32.dll,ws2_32.dll,winmm.dll,combase.dll,oleaut32.dll,rpcrt4.dll,d2d1.dll,ucrtbase.dll,api-ms-win-core-winrt-l1-1-0.dll,api-ms-win-core-winrt-error-l1-1-0.dll'
$objsysGrant = 'files,network,processes,threads,environment,time,stdio,system'

# The release machine's part (no policy yet): cargo builds the bundle's dependencies to rlibs
# (data files, never loaded by Windows) and the control, the same node as a DLL made here.
function ObjSys-Prepare {
    $sys = "$objnode\sys"
    New-Item -ItemType Directory -Force $sys, "$sys\rlibs", "$sys\pm", "$sys\fake" | Out-Null
    $triple = ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:CARGO_TARGET_DIR = "$sys\t"
    try {
        $json = & cargo build --release --target $triple --manifest-path "$objsysSrc\Cargo.toml" --message-format=json 2>"$sys\build.err"
        Say "objsys: cargo build of the device bundle: exit=$LASTEXITCODE"
    } finally {
        Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    }
    Get-Content "$sys\build.err" -Tail 4 | ForEach-Object { Say "    $_" }
    $direct = @('serialport', 'socket2', 'midir', 'sysdep', 'windows')
    $externs = @()
    $native = @()
    foreach ($line in $json) {
        if (-not $line.StartsWith('{')) { continue }
        $m = $line | ConvertFrom-Json
        if ($m.reason -eq 'build-script-executed') {
            foreach ($p in $m.linked_paths) { $native += ($p -replace '^[a-z]+=', '') }
        }
        if ($m.reason -ne 'compiler-artifact') { continue }
        foreach ($f in $m.filenames) {
            # The target's rlibs and the host's proc macros, wherever this cargo keeps them: a
            # cargo from 1.100 has a directory per package, an older one has `release\deps`.
            if (($m.target.kind -contains 'lib') -and $f.EndsWith('.rlib') -and $f.Contains("\$triple\")) {
                Copy-Item $f "$sys\rlibs" -Force
                if ($direct -contains $m.target.name) { $externs += "$($m.target.name)=$sys\rlibs\$(Split-Path $f -Leaf)" }
            }
            if (($m.target.kind -contains 'proc-macro') -and $f.EndsWith('.dll')) { Copy-Item $f "$sys\pm" -Force }
        }
    }
    # An import library (windows-targets 0.52) holds the import records of windows-sys 0.52.
    foreach ($d in ($native | Sort-Object -Unique)) {
        Get-ChildItem $d -Filter *.lib -File -ErrorAction SilentlyContinue | Copy-Item -Destination "$sys\rlibs" -Force
    }
    Set-Content "$sys\externs.txt" $externs
    Set-Content "$sys\hostdeps.txt" "$sys\pm"
    # rustc loads the proc macros of the closure when it compiles the node (r7/G: measured on
    # Linux). They stand for goofi's prebuilt, signed set.
    $cert = Test-Signer
    Get-ChildItem "$sys\pm" -Filter *.dll | ForEach-Object { Set-AuthenticodeSignature -FilePath $_.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    Say "objsys: $(@(Get-ChildItem "$sys\rlibs" -Filter *.rlib).Count) rlibs, $(@(Get-ChildItem "$sys\rlibs" -Filter *.lib).Count) import libraries, externs: $($externs.Count), proc macros signed: $(@(Get-ChildItem "$sys\pm" -Filter *.dll | Where-Object { (Get-AuthenticodeSignature $_.FullName).SignerCertificate.Thumbprint -eq $cert.Thumbprint }).Count) of $(@(Get-ChildItem "$sys\pm" -Filter *.dll).Count)"
    Copy-Item "$env:SystemRoot\System32\ucrtbase.dll" "$sys\fake\ucrtbase.dll" -Force
    Try-Run 'objsys: the control, the device node as a DLL (rustc and link.exe of this machine)' {
        $ext = foreach ($e in $externs) { '--extern'; $e }
        $nat = foreach ($d in ($native | Sort-Object -Unique)) { '-L'; "native=$d" }
        $sdkRlib = (Get-ChildItem "$objnode\sdk" -Filter 'libprobe_sdk-*.rlib' | Select-Object -First 1).FullName
        & "$tc\bin\rustc.exe" --edition 2021 --crate-name sys_control --crate-type cdylib -C opt-level=3 -C codegen-units=16 -C panic=unwind `
            -C target-feature=+crt-static --extern "probe_sdk=$sdkRlib" -L "dependency=$objnode\sdk" @ext -L "dependency=$sys\rlibs" `
            -L "dependency=$sys\pm" @nat -o "$sys\sys-control.dll" "$objsysSrc\sys_cdylib.rs"
        "signature: $((Get-AuthenticodeSignature "$sys\sys-control.dll").Status)"
    }
}

# The user's machine: ONE rustc call of the minimal toolchain for the node, then the link in
# memory with the rlibs under the system grant; today's DLL beside it; the BROKEN controls.
function ObjSys-Run([string]$when, [string]$hostExe, [string]$rt) {
    $sys = "$objnode\sys"
    if (-not (Test-Path "$sys\externs.txt")) {
        Say "objsys: no device bundle was prepared; this part is skipped"
        return
    }
    Say "==== ${when}: a node with its own device code, under the system grant ===="
    $dir = "$objnode\$when-sys"
    $more = @()
    foreach ($e in (Get-Content "$sys\externs.txt")) { $more += '--extern'; $more += $e }
    $more += '-L'; $more += "dependency=$sys\rlibs"
    $more += '-L'; $more += "dependency=$(Get-Content "$sys\hostdeps.txt")"
    Five 'objsys: one rustc call: the device node against its rlibs' { ObjNode-Build "$objsysSrc\sys_wrap.rs" 'sys' "$objnode\sdk" @('probe_sdk') $dir $more }
    Copy-Item "$sys\rlibs\*" $dir -Force
    $tests = @(
        @('0', 'serial ports (setupapi, cfgmgr32, advapi32)'),
        @('2', 'a UDP and a TCP round trip on the loopback (ws2_32)'),
        @('3', 'MIDI input ports (winmm)'),
        @('4', 'the default Bluetooth adapter (WinRT)'),
        @('6', 'ucrtbase.dll opened by the dependency (checked LoadLibraryExW)')
    )
    foreach ($sysTest in $tests) {
        $sysInput = $sysTest[0]
        Five "objsys: objects + rlibs, grant system, test ${sysInput}: $($sysTest[1])" { & $hostExe sys $objsysDlls $objsysGrant $rt $dir $sysInput }
        Five "objsys: today's form, a DLL built on this machine, test ${sysInput}: $($sysTest[1])" { & $hostExe cdylib "$sys\sys-control.dll" $sysInput }
    }
    Five 'objsys: BROKEN grant without system' { & $hostExe sys $objsysDlls 'files,network,processes,threads,environment,time,stdio' $rt $dir 0 }
    Five 'objsys: BROKEN a DLL by a path outside System32' { & $hostExe sys "kernel32.dll,$sys\fake\ucrtbase.dll" $objsysGrant $rt $dir 0 }
    Five 'objsys: BROKEN the grant names kernel32.dll alone' { & $hostExe sys 'kernel32.dll' $objsysGrant $rt $dir 0 }
    $env:OBJSYS_LIB = "$sys\fake\ucrtbase.dll"
    try {
        Five 'objsys: BROKEN the dependency opens a DLL outside System32 (objects: checked LoadLibraryExW)' { & $hostExe sys $objsysDlls $objsysGrant $rt $dir 7 }
        Five 'objsys: the same in today''s form' { & $hostExe cdylib "$sys\sys-control.dll" 7 }
    } finally {
        Remove-Item Env:\OBJSYS_LIB -ErrorAction SilentlyContinue
    }
}
# ---- r6/C end ----
