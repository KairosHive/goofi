# ---- r7/G begin: a node that brings its own GPU device (wgpu, DX12), under the system grant ----
# The bundle objnode\deps\gpu is an ordinary Cargo package: wgpu 30.0.0 (goofi's version) with the
# DX12 backend and the WGSL front end, pollster, and `gpudep` (libloading). The node makes an
# instance, asks for an adapter (the default, else the software fallback: WARP, which the hosted
# runners have; they have no GPU), makes a device and runs work on it. wgpu opens d3d12.dll,
# dxgi.dll and d3dcompiler_47.dll with LoadLibraryExW (libloading): under the system grant that is
# goofi's checked version, which loads a DLL of System32 that the grant names, and nothing else.
# The D3D12 runtime then loads its own parts (d3d12core.dll, the WARP driver) by the system's rules.
# Today's form is a DLL made on this machine, which the policy refuses (4551).
#
# Tests by input: 0 one compute shader over 1024 floats, read back:
#   [checksum, wrong elements, backend, device type, fallback]: [1571328.0, 0.0, 3.0, T, F]
#   (backend 3 = DX12; device type 4 = CPU (WARP), 1/2 = a GPU; fallback 1 = only the software
#   adapter answered the default request);
# 1 one triangle into a 64x64 texture, two pixels read back:
#   [255.0, 51.0, 153.0, 255.0, 0.0, 0.0, 0.0, 255.0, 3.0];
# 4 the dependency opens the DLL `OBJGPU_LIB` names and looks up `D3D12CreateDevice`: [1.0].
#
# EXPECTED, each line x5, with no policy and under the enforced policy unless the line says:
#   [objgpu: BROKEN one rustc call, the proc macros of the closure unsigned]
#       no policy: exit=0 :: 16 object files (N bytes), 0 PE files
#       enforced:  exit=1 :: error[E0463] or a load error that names a proc macro (thiserror_impl,
#                  zerocopy_derive, ...), with event 3077 by rustc.exe: rustc loads every proc macro
#                  of the closure even though the node uses none (Linux: 4 of 4 mapped executable)
#   [objgpu: one rustc call: the GPU node against its rlibs] exit=0 :: 16 object files (N bytes), 0 PE files
#   [objgpu: objects + rlibs, grant system, test T: ...] exit=0 :: LOADED asks `environment,stdio,
#       system` grant `...,system`, N objects, ... :: call [T.0] -> R  (R as above)
#   [objgpu: today's form, a DLL built on this machine, test T: ...]
#       no policy:  exit=0 :: LIBRARY :: call [T.0] -> R   (R equal to the objects line, word for word)
#       enforced:   exit=1 :: FAILED: Windows did not load ...gpu-control.dll: os error 4551
#   If the runner has no adapter at all, test 0 and 1 answer in BOTH forms
#       Err("panic: wgpu: no adapter: No suitable graphics adapter found; ...") and the two forms
#       still agree word for word; that is the line to compare, not a failure of the loader.
#   [objgpu: d3d12.dll by name through the dependency (objects)] exit=0 :: LOADED ... :: call [4.0] -> [1.0]
#   [objgpu: BROKEN grant without system] exit=0 :: REFUSED: the node asks for system (NAME, NAME,
#       NAME, and N more) and the grant holds `files,network,processes,threads,environment,time,stdio`
#   [objgpu: BROKEN the grant leaves out d3d12.dll] exit=0 :: LOADED ... :: call [0.0] ->
#       Err("panic: wgpu: no adapter: ...") (wgpu's own answer for a machine whose d3d12.dll does
#       not load: the checked LoadLibraryExW answers error 5 for a DLL the grant does not name)
#   [objgpu: BROKEN a copy of d3d12.dll outside System32 (objects: checked LoadLibraryExW)]
#       exit=0 :: LOADED ... :: call [4.0] -> Err("panic: libloading: ... (os error 5)")
#   [objgpu: the same in today's form] no policy: exit=0 :: LIBRARY :: call [4.0] -> [1.0]
#       (the system loader opens the Microsoft-signed copy); enforced: os error 4551 (the DLL itself)
#   Other answers name the step: "is not in System32" (a DLL of the list that this Windows does not
#   have: d3dcompiler_47.dll is on every Windows 10 and later); "in none of the libraries the grant
#   names" (a C name of a DLL the list leaves out: add it, it is a DLL of System32); "asks for
#   unknown" (a Rust name of no class: review it in caps.rs); "cargo build of the GPU bundle:
#   exit=101" (the release machine's part: read build.err).
# Time: the cargo build of the wgpu closure is the largest part (Linux x86-64, 2 cores: 65 to 111 s);
# each run makes one D3D12 device (WARP: well under a second). The part stays under 5 minutes.
$objgpuSrc = "$here\objnode\deps\gpu"
$objgpuDlls = 'kernel32.dll,user32.dll,dxgi.dll,d3d12.dll,d3dcompiler_47.dll,setupapi.dll,oleaut32.dll,combase.dll,rpcrt4.dll,d2d1.dll,ucrtbase.dll,api-ms-win-core-winrt-error-l1-1-0.dll'
$objgpuGrant = 'files,network,processes,threads,environment,time,stdio,system'

# The release machine's part (no policy yet): cargo builds the bundle's dependencies to rlibs
# (data files, never loaded by Windows) and the control, the same node as a DLL made here.
function ObjGpu-Prepare {
    $gpu = "$objnode\gpu"
    New-Item -ItemType Directory -Force $gpu, "$gpu\rlibs", "$gpu\fake", "$gpu\pm", "$gpu\pm-unsigned" | Out-Null
    $triple = ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:CARGO_TARGET_DIR = "$gpu\t"
    $started = Get-Date
    try {
        $json = & cargo build --release --locked --target $triple --manifest-path "$objgpuSrc\Cargo.toml" --message-format=json 2>"$gpu\build.err"
        Say "objgpu: cargo build of the GPU bundle: exit=$LASTEXITCODE in $([int](((Get-Date) - $started).TotalSeconds)) s"
    } finally {
        Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    }
    Get-Content "$gpu\build.err" -Tail 4 | ForEach-Object { Say "    $_" }
    $direct = @('wgpu', 'pollster', 'gpudep')
    $externs = @()
    foreach ($line in $json) {
        if (-not $line.StartsWith('{')) { continue }
        $m = $line | ConvertFrom-Json
        # The proc macros of the closure (thiserror-impl, zerocopy-derive, bytemuck-derive,
        # document-features, windows-interface, windows-implement): rustc loads every one of them
        # when it compiles the node, used or not (measured on Linux). They stand for goofi's
        # prebuilt, signed set (r6/B); an unsigned copy is kept for the broken variant.
        if ($m.reason -eq 'compiler-artifact' -and ($m.target.kind -contains 'proc-macro')) {
            foreach ($f in $m.filenames) {
                if ($f.EndsWith('.dll')) {
                    Copy-Item $f "$gpu\pm" -Force
                    Copy-Item $f "$gpu\pm-unsigned" -Force
                }
            }
        }
        if ($m.reason -ne 'compiler-artifact' -or -not ($m.target.kind -contains 'lib')) { continue }
        foreach ($f in $m.filenames) {
            if ($f.EndsWith('.rlib') -and $f.Contains("\$triple\")) {
                Copy-Item $f "$gpu\rlibs" -Force
                if ($direct -contains $m.target.name) { $externs += "$($m.target.name)=$gpu\rlibs\$(Split-Path $f -Leaf)" }
            }
        }
    }
    Set-Content "$gpu\externs.txt" $externs
    $cert = Test-Signer
    Get-ChildItem "$gpu\pm" -Filter *.dll | ForEach-Object { Set-AuthenticodeSignature -FilePath $_.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    Say "objgpu: $(@(Get-ChildItem "$gpu\rlibs" -Filter *.rlib).Count) rlibs, externs: $($externs.Count), proc macros signed: $(@(Get-ChildItem "$gpu\pm" -Filter *.dll | Where-Object { (Get-AuthenticodeSignature $_.FullName).SignerCertificate.Thumbprint -eq $cert.Thumbprint }).Count) of $(@(Get-ChildItem "$gpu\pm" -Filter *.dll).Count)"
    Copy-Item "$env:SystemRoot\System32\d3d12.dll" "$gpu\fake\d3d12.dll" -Force
    Try-Run 'objgpu: the control, the GPU node as a DLL (rustc and link.exe of this machine)' {
        $ext = foreach ($e in $externs) { '--extern'; $e }
        $sdkRlib = (Get-ChildItem "$objnode\sdk" -Filter 'libprobe_sdk-*.rlib' | Select-Object -First 1).FullName
        & "$tc\bin\rustc.exe" --edition 2021 --crate-name gpu_control --crate-type cdylib -C opt-level=3 -C codegen-units=16 -C panic=unwind `
            -C target-feature=+crt-static --extern "probe_sdk=$sdkRlib" -L "dependency=$objnode\sdk" @ext -L "dependency=$gpu\rlibs" `
            -L "dependency=$gpu\pm-unsigned" -o "$gpu\gpu-control.dll" "$objgpuSrc\gpu_cdylib.rs"
        "signature: $((Get-AuthenticodeSignature "$gpu\gpu-control.dll").Status)"
    }
    # The rlibs and the proc macros are kept; the cargo target directory is not needed any more.
    Remove-Item "$gpu\t" -Recurse -Force -ErrorAction SilentlyContinue
}

# The user's machine: ONE rustc call of the minimal toolchain for the node, then the link in
# memory with the rlibs under the system grant; today's DLL beside it; the BROKEN controls.
function ObjGpu-Run([string]$when, [string]$hostExe, [string]$rt) {
    $gpu = "$objnode\gpu"
    if (-not (Test-Path "$gpu\externs.txt")) {
        Say "objgpu: no GPU bundle was prepared; this part is skipped"
        return
    }
    Say "==== ${when}: a node with its own GPU device (wgpu, DX12), under the system grant ===="
    $dir = "$objnode\$when-gpu"
    $more = @()
    foreach ($e in (Get-Content "$gpu\externs.txt")) { $more += '--extern'; $more += $e }
    $more += '-L'; $more += "dependency=$gpu\rlibs"
    $unsigned = $more + @('-L', "dependency=$gpu\pm-unsigned")
    $more += '-L'; $more += "dependency=$gpu\pm"
    Five 'objgpu: BROKEN one rustc call, the proc macros of the closure unsigned' { ObjNode-Build "$objgpuSrc\gpu_wrap.rs" 'gpu' "$objnode\sdk" @('probe_sdk') "$dir-unsigned" $unsigned }
    Five 'objgpu: one rustc call: the GPU node against its rlibs' { ObjNode-Build "$objgpuSrc\gpu_wrap.rs" 'gpu' "$objnode\sdk" @('probe_sdk') $dir $more }
    Copy-Item "$gpu\rlibs\*" $dir -Force
    $tests = @(
        @('0', 'a compute shader over 1024 floats, read back'),
        @('1', 'a triangle into an offscreen texture, two pixels read back')
    )
    foreach ($gpuTest in $tests) {
        $gpuInput = $gpuTest[0]
        Five "objgpu: objects + rlibs, grant system, test ${gpuInput}: $($gpuTest[1])" { & $hostExe sys $objgpuDlls $objgpuGrant $rt $dir $gpuInput }
        Five "objgpu: today's form, a DLL built on this machine, test ${gpuInput}: $($gpuTest[1])" { & $hostExe cdylib "$gpu\gpu-control.dll" $gpuInput }
    }
    $env:OBJGPU_LIB = 'd3d12.dll'
    try {
        Five 'objgpu: d3d12.dll by name through the dependency (objects)' { & $hostExe sys $objgpuDlls $objgpuGrant $rt $dir 4 }
    } finally {
        Remove-Item Env:\OBJGPU_LIB -ErrorAction SilentlyContinue
    }
    Five 'objgpu: BROKEN grant without system' { & $hostExe sys $objgpuDlls 'files,network,processes,threads,environment,time,stdio' $rt $dir 0 }
    Five 'objgpu: BROKEN the grant leaves out d3d12.dll' { & $hostExe sys ($objgpuDlls -replace 'd3d12\.dll,', '') $objgpuGrant $rt $dir 0 }
    $env:OBJGPU_LIB = "$gpu\fake\d3d12.dll"
    try {
        Five 'objgpu: BROKEN a copy of d3d12.dll outside System32 (objects: checked LoadLibraryExW)' { & $hostExe sys $objgpuDlls $objgpuGrant $rt $dir 4 }
        Five 'objgpu: the same in today''s form' { & $hostExe cdylib "$gpu\gpu-control.dll" 4 }
    } finally {
        Remove-Item Env:\OBJGPU_LIB -ErrorAction SilentlyContinue
    }
}
# ---- r7/G end ----
# ---- r8/M begin: what one load of the GPU node costs, and a second load in one process ----
# objhost loadtime prints `LOADTIME <ms> :: <phase> <ms>, ...`: read, directives, parse, symbols,
# mark (the reach mark), classify (the gate), place, map, relocate, protect, entry. libtime is
# today's form: LoadLibraryExW and GetProcAddress of the DLL. loadtwice loads twice in one process
# through the memo (objload::cache::Memo). r11/U: the owner of a Windows file can set each of its
# times, so the memo's key holds the file's update sequence number, which the file system takes
# from the volume's change journal. On a volume with no active journal (`fsutil usn queryjournal`
# answers error 1179; the work volume D: of a hosted runner is one) a file has no such stamp: the
# memo has no key there and the second load is a first load again. Test 4 without
# OBJGPU_LIB answers at once (an error of the node), so the call costs nothing.
# EXPECTED (INFERENCE: not run on Windows), each line x5, with no policy and enforced:
#   [objgpu r8/M: first load, the phases (objects)] exit=0 :: LOADTIME N ms :: libraries N, read N,
#       directives N, parse N, symbols N, mark N, place N, classify N, map N, relocate N,
#       protect N, entry N :: asks `files,environment,stdio,system`, N objects :: call [4.0] ->
#       Err("panic: OBJGPU_LIB: environment variable not found")
#   [objgpu r8/M: today's form, open and entry (libtime)] no policy: exit=0 :: LOADTIME N ms ::
#       open N, entry N :: call [4.0] -> Err("panic: OBJGPU_LIB: ..."); enforced: exit=1 ::
#       FAILED: Windows did not load ...gpu-control.dll
#   [objgpu r8/M: two loads in one process (loadtwice)] exit=0 :: on a volume with a change
#       journal the first LOADTIME line with all the phases and `memo kept`, the second
#       `LOADTIME N ms :: libraries N, key N, entry N :: memo used`, and the same reply; on a
#       volume without one two LOADTIME lines with all the phases, each
#       `memo not kept (no key: ...)`
#   [objgpu r8/M: BROKEN two loads, the second with a grant without environment] exit=0 :: the
#       first LOADTIME line, then REFUSED: the node asks for environment (...) and the grant
#       holds `...`. why environment: ... :: memo not used (the text of a load without a memo)
# Time: Linux x86-64 loads this bundle in 75 to 125 ms; the part takes well under a minute.
function ObjGpu-LoadTime([string]$when, [string]$hostExe, [string]$rt) {
    $dir = "$objnode\$when-gpu"
    if (-not (Test-Path "$objnode\gpu\gpu-control.dll") -or -not (Test-Path $dir)) {
        Say "objgpu r8/M: no GPU node was built; this part is skipped"
        return
    }
    Remove-Item Env:\OBJGPU_LIB -ErrorAction SilentlyContinue
    Five 'objgpu r8/M: first load, the phases (objects)' { & $hostExe loadtime $objgpuDlls $objgpuGrant $rt $dir 4 }
    Five 'objgpu r8/M: today''s form, open and entry (libtime)' { & $hostExe libtime "$objnode\gpu\gpu-control.dll" 4 }
    Five 'objgpu r8/M: two loads in one process (loadtwice)' { & $hostExe loadtwice $objgpuDlls $objgpuGrant $rt $dir 4 '-' '-' }
    Five 'objgpu r8/M: BROKEN two loads, the second with a grant without environment' { & $hostExe loadtwice $objgpuDlls $objgpuGrant $rt $dir 4 '-' 'grant=files,network,processes,threads,time,stdio,system' }
}
# ---- r8/M end ----
