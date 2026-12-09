# The object-loader probe: a node as NATIVE code that is never a file Windows loads.
#
# The idea: goofi's own signed rustc compiles a node file to relocatable objects (`--emit=obj`:
# no linker runs, no PE file is made), and the signed host links those objects in memory
# against ONE signed runtime DLL (std and the SDK as a Rust dylib). The policy sees two signed
# PE files and a signed compiler; the node's code is data until the host makes it executable,
# which run 4 of this probe measured as allowed (`rawmap`, `jit`).
#
# Where the files go in the repository (the host's Cargo.toml names `../../objload`):
#     .github/sac-probe/objnode/objload/      the loader crate
#     .github/sac-probe/objnode/win/          this fragment, the workspace sdk + rt + host, node/
#
# Use: dot-source this file in sac.ps1 after `Part` is defined, as `update-probe.ps1` is:
#     . "$here\objnode\win\sac-fragment.ps1"
# then call
#     Part 'objnode: prepare'   { ObjNode-Prepare }      # at the end of stage 'prepare'
#     Part 'objnode: no policy' { ObjNode-Run 'baseline' }   # at the end of stage 'baseline'
#     Part 'objnode: enforced'  { ObjNode-Run 'enforced' }   # in stage 'enforce', inside the try
# It uses `$here`, `$out`, `$tc`, `Say`, `Try-Run`, `Five`, `Test-Signer` of sac.ps1.
#
# How to read the output. Each `Five` line is `[label] x5 exit=0 :: <one line>`.
#   EXPECTED under the enforced policy:
#     [objnode: one rustc call ...]            x5 exit=0 :: N object files, 0 PE files
#     [objnode: signed host links ...]         x5 exit=0 :: linked N object(s): ... :: version 7; a[...] -> [...];
#                                              a[1.0] -> Err("panic: boom at call 2"); ... :: unloaded
#     [objnode: BROKEN no unwind table]        x5 exit=(not 0): the first panic ends the process
#     [objnode: BROKEN the node as a DLL]      x5 exit=1 :: FAILED: Windows did not load ...: os error 4551
#     [objnode: BROKEN runtime DLL unsigned]   x5 exit=1 :: FAILED: the runtime library: LoadLibraryExW(...): os error 4551
#     [objnode: BROKEN object of another build] x5 exit=1 :: FAILED: the link in memory: `probe_rt_tag_v0` is neither a symbol ...
#     [objnode: REFUSAL own thread_local]      x5 exit=1 :: FAILED: the link in memory: the object has section `.tls$` ...
#     [objnode: own thread_local, emulated TLS] x5 exit=0 :: linked N object(s): ... a[...] -> [1001.0]; ... b[1.0] -> [1008.0] :: unloaded
#     [objnode: host built with Control Flow Guard ...] x5 exit=0 :: the same answer as the plain host
#     [objnode: a node with writable statics]  x5 exit=0 :: ... a[...] -> [2001.0, 4.0, 9.0]; ... b[1.0] -> [2008.0, 15.0, 9.0] :: unloaded
#     [objnode: objects with the catch continuation table ...] x5 exit=0 :: ..., N catch continuation(s) registered :: the same answer
#   Shadow stacks (x64; Arm has none), by the host's `/CETCOMPAT` mark or by the mitigation UserShadowStack:
#     [... the control: the host catches its own panic] x5 exit=0 :: the host caught its own panic: true
#     [... a node that catches no panic]       x5 exit=0 :: the answer of the node with writable statics
#     [... BROKEN objects without the catch continuation table] x5 exit=-1073740791: Windows ends a
#                                              process that continues after a `catch` at an address
#                                              in memory no image owns (run 14 measured this)
#     [... objects with the catch continuation table] x5 exit=0 :: the same answer as the plain host
#     [objnode: mitigation DynamicCode: ...]   x5 exit=1 :: FAILED: the link in memory: VirtualProtect ...
#   If the proposed path fails, the line names the step:
#     "REFUSED :: ..."                          Windows did not start rustc.exe or objhost.exe at all
#     "FAILED: the runtime library: ... os error N"   the signed runtime DLL did not load (4551: the policy)
#     "FAILED: the link in memory: `NAME` is neither a symbol ..."   a symbol the loader's list lacks:
#                                              add NAME to `system_symbol` in objload/src/lib.rs after review
#     "FAILED: the link in memory: VirtualProtect: os error N"       the policy refused executable memory
#     "FAILED: the link in memory: RtlAddFunctionTable ..."          the unwind table was refused
#     "in reach of the runtime Some(false)"     no free memory within 1.75 GiB of the runtime DLL was found
#                                              (x64 reaches 2 GiB, ARM64 ADRP 4 GiB; calls go through stubs)
#   On ARM64 the unwind table is 8-byte .pdata entries (packed or .xdata); `stubs` are veneers.
#     exit=-1073741819 (0xC0000005) or another NTSTATUS: the linked code crashed; the lines before it
#                                              in the `said` list show the last call that answered

$objnodeSrc = "$here\objnode\win"
$objnode = "$out\objnode"

# ONE rustc call from the minimal signed toolchain: a node wrapper to relocatable objects, one
# for each codegen unit, in `$dir`. No cargo, no linker, and a PATH that holds Windows alone.
function ObjNode-Build([string]$wrapper, [string]$name, [string]$sdk, [string[]]$externs, [string]$dir, [string[]]$more = @()) {
    New-Item -ItemType Directory -Force $dir | Out-Null
    Get-ChildItem $dir -File | Remove-Item -Force
    $ext = foreach ($e in $externs) { '--extern'; "$e=$((Get-ChildItem $sdk -Filter "lib$e-*.rlib" | Select-Object -First 1).FullName)" }
    $saved = $env:PATH
    $env:PATH = "$env:SystemRoot\System32"
    # `-Z` flags of the bundled compiler: goofi ships the compiler, so it may set this.
    if ($more.Count) { $env:RUSTC_BOOTSTRAP = '1' }
    try {
        & "$objnode\mini\bin\rustc.exe" --edition 2021 --crate-name $name --crate-type cdylib --emit=obj `
            -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C target-feature=+crt-static `
            @more @ext -L "dependency=$sdk" --out-dir $dir $wrapper
    } finally {
        $env:PATH = $saved
        Remove-Item Env:\RUSTC_BOOTSTRAP -ErrorAction SilentlyContinue
    }
    $made = Get-ChildItem $dir -File
    "$(@($made | Where-Object Extension -eq '.o').Count) object files ($(($made | Measure-Object Length -Sum).Sum) bytes), $(@($made | Where-Object { $_.Extension -in '.dll', '.exe' }).Count) PE files"
}

# The release machine's part, before a policy is live: the host, the SDK and the runtime DLL
# (cargo and the machine's linker), the signatures, the minimal toolchain for the host target.
function ObjNode-Prepare {
    $triple = ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
    # The loader links COFF objects for x64 and for ARM64 (Windows on Arm): the same lines run on both.
    if ($triple -notin 'x86_64-pc-windows-msvc', 'aarch64-pc-windows-msvc') {
        Say "objnode: the loader has no backend for $triple; this part is skipped on this runner"
        return
    }
    $cert = Test-Signer
    New-Item -ItemType Directory -Force $objnode, "$objnode\bin", "$objnode\bin-unsigned", "$objnode\sdk" | Out-Null

    # A static C runtime: a default Rust build imports VCRUNTIME140.dll, which Windows does not ship.
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:CARGO_TARGET_DIR = "$objnode\t"
    & cargo build --release --manifest-path "$objnodeSrc\Cargo.toml" 2>"$objnode\build.err" | Out-Null
    Say "objnode: cargo build of host, sdk and runtime: exit=$LASTEXITCODE"
    Get-Content "$objnode\build.err" -Tail 4 | ForEach-Object { Say "    $_" }
    Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR
    $rel = "$objnode\t\release"
    Copy-Item "$rel\objhost.exe", "$rel\probe_rt.dll" "$objnode\bin" -Force
    Copy-Item "$rel\probe_rt.dll" "$objnode\bin-unsigned" -Force
    # Find the SDK rlib wherever cargo put it, not at a fixed deps path: on a Windows runner the
    # fixed `$rel\deps` was absent although `$rel` held the binaries. A diagnostic names the layout.
    $sdkRlib = Get-ChildItem "$objnode\t" -Recurse -Filter 'libprobe_sdk-*.rlib' -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($sdkRlib) { Copy-Item $sdkRlib.FullName "$objnode\sdk" -Force }
    else { Say "objnode: no libprobe_sdk rlib under $objnode\t (release\: $((Get-ChildItem $rel -Name -ErrorAction SilentlyContinue) -join ', '))" }
    foreach ($f in 'objhost.exe', 'probe_rt.dll') {
        $r = Set-AuthenticodeSignature -FilePath "$objnode\bin\$f" -Certificate $cert -HashAlgorithm SHA256
        Say "objnode: $f signed: $($r.Status), $((Get-Item "$objnode\bin\$f").Length) bytes"
    }

    # The same host with Control Flow Guard: its indirect calls into the node's code are checked.
    $env:RUSTFLAGS = '-C target-feature=+crt-static -C control-flow-guard'
    $env:CARGO_TARGET_DIR = "$objnode\t-cfg"
    & cargo build --release --manifest-path "$objnodeSrc\Cargo.toml" --bin objhost 2>"$objnode\cfg.err" | Out-Null
    Say "objnode: cargo build of the host with Control Flow Guard: exit=$LASTEXITCODE"
    Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR
    if (Test-Path "$objnode\t-cfg\release\objhost.exe") {
        Copy-Item "$objnode\t-cfg\release\objhost.exe" "$objnode\bin\objhost-cfg.exe" -Force
        Set-AuthenticodeSignature -FilePath "$objnode\bin\objhost-cfg.exe" -Certificate $cert -HashAlgorithm SHA256 | Out-Null
    }

    # The same host marked compatible with shadow stacks (`/CETCOMPAT`): what goofi's own program is
    # if it takes that mitigation for itself. x64 only: Windows on Arm has no shadow stack.
    if ($triple -eq 'x86_64-pc-windows-msvc') {
        $env:RUSTFLAGS = '-C target-feature=+crt-static -C link-arg=/CETCOMPAT'
        $env:CARGO_TARGET_DIR = "$objnode\t-cet"
        & cargo build --release --manifest-path "$objnodeSrc\Cargo.toml" --bin objhost 2>"$objnode\cet.err" | Out-Null
        Say "objnode: cargo build of the host with /CETCOMPAT: exit=$LASTEXITCODE"
        Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR
        if (Test-Path "$objnode\t-cet\release\objhost.exe") {
            Copy-Item "$objnode\t-cet\release\objhost.exe" "$objnode\bin\objhost-cet.exe" -Force
            Set-AuthenticodeSignature -FilePath "$objnode\bin\objhost-cet.exe" -Certificate $cert -HashAlgorithm SHA256 | Out-Null
        }
    }

    # The compiler a release would ship for native node builds: two PE files and the std of the
    # host target as .rlib files. No linker, no Windows SDK, no Visual Studio file.
    $mini = "$objnode\mini"
    New-Item -ItemType Directory -Force "$mini\bin", "$mini\lib\rustlib\$triple\lib" | Out-Null
    Copy-Item "$tc\bin\rustc.exe", "$tc\bin\rustc_driver-*.dll" "$mini\bin" -Force
    # `--emit=obj` needs each sysroot crate's FULL metadata. The sysroot .rlib is a stub; the .rmeta
    # beside it carries the metadata, so both must ship. With only .rlib a node build fails with
    # "only metadata stub found for `rlib` dependency `std`" (measured on Linux, run 11 on Windows).
    Copy-Item "$tc\lib\rustlib\$triple\lib\*.rlib", "$tc\lib\rustlib\$triple\lib\*.rmeta" "$mini\lib\rustlib\$triple\lib" -Force
    $files = Get-ChildItem $mini -Recurse -File
    Say "objnode: minimal native toolchain: $($files.Count) files, $([math]::Round(($files | Measure-Object Length -Sum).Sum / 1MB)) MB; PE files: $((Get-ChildItem $mini -Recurse -Include *.exe, *.dll | ForEach-Object { "$($_.Name) $([math]::Round($_.Length / 1MB)) MB" }) -join ', ')"

    # The broken variant: the same node as a DLL, made here by rustc and the machine's linker.
    Try-Run 'objnode: the node as a DLL (rustc and link.exe of this machine)' {
        # `victim.rs` and not the probe wrapper: link.exe leaves no symbol of the runtime open.
        & "$tc\bin\rustc.exe" --edition 2021 --crate-name victim --crate-type cdylib -C opt-level=3 -C target-feature=+crt-static `
            -o "$objnode\probe-node.dll" "$objnodeSrc\node\victim.rs"
        "signature: $((Get-AuthenticodeSignature "$objnode\probe-node.dll").Status)"
    }

    # Optional: goofi's real SDK as the runtime DLL, and three real nodes. A failure here does not
    # touch the probe above; the lines say which step failed.
    Try-Run 'objnode: goofi runtime DLL (std, goofi-sdk, rustfft, realfft, libm as one dylib)' {
        $repo = (Resolve-Path "$here\..\..").Path -replace '\\', '/'
        New-Item -ItemType Directory -Force "$objnode\goofi-rt\src", "$objnode\goofi-sdk" | Out-Null
        Set-Content "$objnode\goofi-rt\Cargo.toml" @"
[package]
name = "goofi_rt"
version = "0.0.0"
edition = "2021"
[lib]
crate-type = ["dylib"]
[dependencies]
goofi-sdk = { path = "$repo/backend/goofi-sdk" }
goofi-core = { path = "$repo/backend/goofi-core" }
rustfft = "6.4.1"
realfft = "3"
libm = "0.2"
[profile.release]
opt-level = 3
debug = false
panic = "unwind"
[workspace]
"@
        Copy-Item "$objnodeSrc\rt\src\emutls.rs" "$objnode\goofi-rt\src" -Force
        (Get-Content "$objnodeSrc\rt\src\lib.rs") -replace 'pub extern crate probe_sdk;', "pub extern crate goofi_core;`npub extern crate goofi_sdk;`npub extern crate libm;`npub extern crate realfft;`npub extern crate rustfft;" | Set-Content "$objnode\goofi-rt\src\lib.rs"
        $env:RUSTFLAGS = '-C target-feature=+crt-static'
        $env:CARGO_TARGET_DIR = "$objnode\tg"
        & cargo build --release --manifest-path "$objnode\goofi-rt\Cargo.toml" 2>"$objnode\goofi-build.err" | Out-Null
        $code = $LASTEXITCODE
        Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR
        Get-Content "$objnode\goofi-build.err" -Tail 4 | ForEach-Object { Say "    $_" }
        if ($code -eq 0) {
            $rtDll = Get-ChildItem "$objnode\tg" -Recurse -Filter 'goofi_rt.dll' -File | Sort-Object LastWriteTime -Descending | Select-Object -First 1
            Copy-Item $rtDll.FullName "$objnode\bin" -Force
            Get-ChildItem "$objnode\tg" -Recurse -Filter *.rlib -File | Copy-Item -Destination "$objnode\goofi-sdk" -Force
            # The proc-macro libraries rustc loads: PE files, so they are signed (run 4: unsigned ones fail).
            Get-ChildItem "$objnode\tg" -Recurse -Filter *.dll -File | Where-Object Name -ne 'goofi_rt.dll' | Copy-Item -Destination "$objnode\goofi-sdk" -Force
            Get-ChildItem "$objnode\goofi-sdk" -Filter *.dll | ForEach-Object { Set-AuthenticodeSignature -FilePath $_.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
            Set-AuthenticodeSignature -FilePath "$objnode\bin\goofi_rt.dll" -Certificate $cert -HashAlgorithm SHA256 | Out-Null
            $rlibs = Get-ChildItem "$objnode\goofi-sdk" -Filter *.rlib
            "built: goofi_rt.dll $((Get-Item "$objnode\bin\goofi_rt.dll").Length) bytes; SDK: $($rlibs.Count) rlibs, $([math]::Round(($rlibs | Measure-Object Length -Sum).Sum / 1MB)) MB; proc-macro DLLs: $((Get-ChildItem "$objnode\goofi-sdk" -Filter *.dll | ForEach-Object Name) -join ', ')"
        } else {
            "cargo exit=$code (the real-node part is skipped; the probe node part does not need it)"
        }
    }
}

# The user's machine: build with the minimal toolchain, link in memory, call. Run once with no
# policy (`baseline`) and once under the enforced policy (`enforced`).
function ObjNode-Run([string]$when) {
    $hostExe = "$objnode\bin\objhost.exe"
    $rt = "$objnode\bin\probe_rt.dll"
    if (-not (Test-Path $hostExe)) {
        Say "objnode: no objhost.exe (see the prepare stage); this part is skipped"
        return
    }
    Say "==== ${when}: a node as native objects, linked in memory by the signed host ===="
    Five 'objnode: one rustc call, no linker: the probe node to objects' { ObjNode-Build "$objnodeSrc\node\probe_wrap.rs" 'probe' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probe" }
    Five 'objnode: signed host links the objects in memory and calls the node' { & $hostExe obj $rt "$objnode\$when-probe" }
    Five 'objnode: BROKEN no unwind table (a panic cannot be caught)' { & $hostExe obj-no-unwind $rt "$objnode\$when-probe" }
    Five 'objnode: BROKEN the node as a DLL built on this machine' { & $hostExe dll "$objnode\probe-node.dll" victim_answer }
    Five 'objnode: BROKEN runtime DLL unsigned' { & $hostExe obj "$objnode\bin-unsigned\probe_rt.dll" "$objnode\$when-probe" }
    Five 'objnode: one rustc call: an object for another build of the runtime' { ObjNode-Build "$objnodeSrc\node\probestale_wrap.rs" 'probestale' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probestale" }
    Five 'objnode: BROKEN object of another build of the runtime (refused by its tag)' { & $hostExe obj $rt "$objnode\$when-probestale" }
    Five 'objnode: one rustc call: a node with its own thread_local' { ObjNode-Build "$objnodeSrc\node\probetls_wrap.rs" 'probetls' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probetls" }
    Five 'objnode: REFUSAL own thread_local (not linked on Windows yet)' { & $hostExe obj $rt "$objnode\$when-probetls" }
    # The same node with the emulated TLS model: no `.tls$` section, one call into the runtime.
    Five 'objnode: one rustc call: own thread_local, emulated TLS' { ObjNode-Build "$objnodeSrc\node\probetls_wrap.rs" 'probetls' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probetls-emu" @('-Z', 'tls-model=emulated') }
    Five 'objnode: own thread_local, emulated TLS' { & $hostExe obj $rt "$objnode\$when-probetls-emu" }

    # A node with writable statics: data the loader maps writable beside the read-only data.
    Five 'objnode: one rustc call: a node with writable statics' { ObjNode-Build "$objnodeSrc\node\probestatic_wrap.rs" 'probestatic' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probestatic" }
    Five 'objnode: a node with writable statics' { & $hostExe obj $rt "$objnode\$when-probestatic" }
    # The probe node with the table of its `catch` continuation addresses (`.gehcont$y`): the
    # loader gives them to Windows, which a process with shadow stacks needs to catch a panic.
    Five 'objnode: one rustc call: the probe node with the catch continuation table' { ObjNode-Build "$objnodeSrc\node\probe_wrap.rs" 'probe' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probe-ehcont" @('-Z', 'ehcont-guard') }
    Five 'objnode: objects with the catch continuation table (-Z ehcont-guard)' { & $hostExe obj $rt "$objnode\$when-probe-ehcont" }

    # Process mitigations of Windows. EXPECTED: Control Flow Guard answers as the plain host. With
    # shadow stacks a `catch` in the node needs its continuation address registered: the objects
    # without the table are the broken variant. Arbitrary Code Guard (DynamicCode) must FAIL at
    # VirtualProtect, and goofi never turns it on for itself.
    if (Test-Path "$objnode\bin\objhost-cfg.exe") {
        Five 'objnode: host built with Control Flow Guard links and calls the node' { & "$objnode\bin\objhost-cfg.exe" obj $rt "$objnode\$when-probe" }
    }
    $cases = {
        param([string]$exe, [string]$tag)
        Five "objnode: ${tag}: the control: the host catches its own panic" { & $exe catch }
        Five "objnode: ${tag}: a node that catches no panic" { & $exe obj $rt "$objnode\$when-probestatic" }
        Five "objnode: ${tag}: BROKEN objects without the catch continuation table" { & $exe obj $rt "$objnode\$when-probe" }
        Five "objnode: ${tag}: objects with the catch continuation table" { & $exe obj $rt "$objnode\$when-probe-ehcont" }
    }
    if (Test-Path "$objnode\bin\objhost-cet.exe") {
        & $cases "$objnode\bin\objhost-cet.exe" 'host marked /CETCOMPAT'
    }
    # A mitigation set for the program's name lives in this registry key. Run 14: `-Remove` of
    # Set-ProcessMitigation failed ("Invalid input parameters") and left the mitigation set.
    $ifeo = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\objhost.exe'
    Remove-Item $ifeo -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($m in 'UserShadowStack', 'UserShadowStackStrictMode', 'DynamicCode') {
        try {
            Set-ProcessMitigation -Name objhost.exe -Enable $m -ErrorAction Stop
            $set = (Get-ItemProperty $ifeo -ErrorAction SilentlyContinue).MitigationOptions
            Say "objnode: mitigation $m set for objhost.exe: MitigationOptions=$(if ($null -ne $set) { (@($set) | ForEach-Object { '{0:x2}' -f $_ }) -join '' } else { 'NOT FOUND in the registry' })"
            & $cases $hostExe "mitigation $m"
        } catch {
            Say "objnode: the mitigation $m was not set: $($_.Exception.Message)"
        } finally {
            Remove-Item $ifeo -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    Say "objnode: mitigations of objhost.exe after the cases: $(if (Test-Path $ifeo) { 'STILL SET' } else { 'none' })"

    if (Test-Path "$objnode\bin\goofi_rt.dll") {
        Say "==== ${when}: real goofi nodes, the same way ===="
        $repo = (Resolve-Path "$here\..\..").Path
        foreach ($node in @(@('signal', 'Fft'), @('signal', 'Math'), @('audio', 'Reverb'), @('audio', 'Gain'))) {
            $name = "$($node[0])_$($node[1])".ToLower()
            $wrapper = "$objnode\wrap-$name.rs"
            $path = "$repo\node-bundles\$($node[0])\$($node[1]).rs" -replace '\\', '/'
            Set-Content $wrapper "#[forbid(unsafe_code)]`n#[path = `"$path`"]`nmod node;`ngoofi_sdk::$($node[0])::cdylib!(node, `"$($node[0])`", `"probe-sdk-hash`");"
            Five "objnode: one rustc call, $name" { ObjNode-Build $wrapper $name "$objnode\goofi-sdk" @('goofi_sdk', 'goofi_core', 'rustfft', 'realfft', 'libm') "$objnode\$when-$name" }
            Five "objnode: signed host links and calls $name" { & $hostExe goofi "$objnode\bin\goofi_rt.dll" "$objnode\$when-$name" }
        }
    } else {
        Say 'objnode: no goofi_rt.dll (see the prepare stage); the real-node part is skipped'
    }
}
