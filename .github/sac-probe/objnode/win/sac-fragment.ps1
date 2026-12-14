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
#     [objnode: BROKEN object of another build] x5 exit=1 :: FAILED: the link in memory: the object was compiled for the
#                                              runtime build `probe_rt_tag_v0`; this runtime is `probe_rt_tag_<32 hex>`
#     [objnode: grant none, the control that uses C]  x5 exit=0 :: REFUSED: the node asks for C (...) and the grant holds `none`
#     [objnode: grant C, the control that uses C]     x5 exit=0 :: LOADED asks `C` grant `C`: call [0] -> [N]
#                                              (files: the entries of the directory; network 1.0; processes 3.0;
#                                              environment 1.0; threads 5050.0; time 1.0; stdio 1.0 after "uses stdio")
#     [objnode: grant all, the control that uses hooks|global|exit] x5 exit=0 :: REFUSED: the node asks for C,
#                                              which no grant holds (...)
#     [objnode: own thread_local, native TLS]  x5 exit=0 :: linked N object(s): ... a[...] -> [1001.0]; ... b[1.0] -> [1008.0] :: unloaded
#                                              (r4/S: linked in the runtime's arena; before r4 a REFUSAL)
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
#     [... objects with the catch continuation table] x5 exit=-1073740791 (run 17): the registration
#                                              a process makes for itself is refused (os error 5)
#     [... the shadow stack policy of the process] x5 exit=0 :: shadow stack policy 0xN [the names of its bits]
#     [... objects with the table, registered by a second process] the question of this run. The first
#                                              line is printed before the node runs: the policy, the
#                                              answer to this process and to the second process. If
#                                              the node's answer follows, the remedy works
#     [... the catch in the runtime library (r4/S)] x5 exit=0 :: the same answer as the plain host:
#                                              the SDK's one `catch` is in probe_rt.dll. The objects
#                                              keep the 2 continuations of std's thread start, which
#                                              run only when a thread of the node panics
#     [objnode: mitigation BlockDynamicCode: ...] x5 exit=1 :: FAILED: the link in memory: VirtualProtect ...
#   If the proposed path fails, the line names the step:
#     "REFUSED :: ..."                          Windows did not start rustc.exe or objhost.exe at all
#     "FAILED: the runtime library: ... os error N"   the signed runtime DLL did not load (4551: the policy)
#     "FAILED: the link in memory: the node asks for unknown, which no grant holds (NAME) ..."   an import
#                                              that no class of objload/src/caps.rs names:
#                                              review NAME, then add it to its class there
#     "... the node asks for system (NAME) ..."   a C name off the loader's base list (r6/C): only a
#                                              bundle with the system grant may take it
#     "FAILED: the link in memory: VirtualProtect: os error N"       the policy refused executable memory
#     "FAILED: the link in memory: RtlAddFunctionTable ..."          the unwind table was refused
#     "in reach of the runtime Some(false)"     a call into the runtime DLL is not direct: no free memory was
#                                              found within the reach of a call (x64 2 GiB, ARM64 `BL` 128 MiB;
#                                              r5/W). Calls then go through stubs; on ARM64 `stubs` then counts
#                                              every runtime function the node calls (run 13: 49 for the probe)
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
    # The build tag: a wrapper names `probe_rt_tag_BUILD`, and the build step writes there the tag
    # of the runtime the node is for (`objhost tag`): goofi_rt.dll for goofi's SDK, else the
    # probe_rt.dll of the SDK's own build, in the `bin` directory beside the SDK.
    if (Select-String -Path $wrapper -SimpleMatch 'probe_rt_tag_BUILD' -Quiet) {
        $bin = "$(Split-Path $sdk)\bin"
        $rtFor = if ($sdk -like '*goofi-sdk') { "$bin\goofi_rt.dll" } else { "$bin\probe_rt.dll" }
        $tag = & "$bin\objhost.exe" tag $rtFor
        $nodeDir = (Split-Path $wrapper) -replace '\\', '/'
        $text = (Get-Content -Raw $wrapper).Replace('probe_rt_tag_BUILD', $tag) -replace '#\[path = "(?![A-Za-z]:|/)', "#[path = `"$nodeDir/"
        $wrapper = "$dir.wrap.rs"
        Set-Content $wrapper $text
    }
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

# A node with one local pure-Rust dependency (r5/Z): `ObjDep-Prepare` and `ObjDep-Run`. No
# PowerShell parsed that file before its first run, so a defect of it must not end every stage.
try {
    . "$here\objnode\deps\objdep-fragment.ps1"
} catch {
    Say "objdep: the fragment was not loaded: $($_ | Out-String)"
    function ObjDep-Prepare { }
    function ObjDep-Run { }
}
try {
    . "$here\objnode\win\confine-fragment.ps1"
} catch {
    Say "objnode r5/Y: the fragment was not loaded: $($_ | Out-String)"
    function ObjConfine-Run { }
}

# ---- r6/B begin ----
# A bundle with dependencies built by the signed cargo with objhost as RUSTC_WRAPPER: `ObjBuild-Prepare`
# and `ObjBuild-Run`. No PowerShell parsed that file before its first run.
try {
    . "$here\objnode\deps\objbuild-fragment.ps1"
} catch {
    Say "objbuild: the fragment was not loaded: $($_ | Out-String)"
    function ObjBuild-Prepare { }
    function ObjBuild-Run { }
}
# ---- r6/B end ----

# A node that brings its own device code, under the system grant (r6/C): `ObjSys-Prepare` and
# `ObjSys-Run`, loaded the same way.
try {
    . "$here\objnode\deps\objsys-fragment.ps1"
} catch {
    Say "objsys: the fragment was not loaded: $($_ | Out-String)"
    function ObjSys-Prepare { }
    function ObjSys-Run { }
}
# ---- r7/H begin: the loader keeps only what the node reaches: `ObjReach-Prepare`, `ObjReach-Run` ----
try {
    . "$here\objnode\deps\objreach-fragment.ps1"
} catch {
    Say "objreach: the fragment was not loaded: $($_ | Out-String)"
    function ObjReach-Prepare { }
    function ObjReach-Run { }
}
# ---- r7/H end ----
# ---- r8/K begin: crates a node author names, with no system grant: `ObjCrates-Prepare`, `ObjCrates-Run` ----
try {
    . "$here\objnode\deps\objcrates-fragment.ps1"
} catch {
    Say "objcrates: the fragment was not loaded: $($_ | Out-String)"
    function ObjCrates-Prepare { }
    function ObjCrates-Run { }
}
# ---- r8/K end ----

# ---- r7/G begin: a node that brings its own GPU device (wgpu, DX12), under the system grant ----
try {
    . "$here\objnode\deps\objgpu-fragment.ps1"
} catch {
    Say "objgpu: the fragment was not loaded: $($_ | Out-String)"
    function ObjGpu-Prepare { }
    function ObjGpu-Run { }
    # ---- r8/M begin ----
    function ObjGpu-LoadTime { }
    # ---- r8/M end ----
}
# ---- r7/G end ----

# ---- r7/F begin ----
# Dependencies with C code (r7/F): `ObjC-Prepare` and `ObjC-Run`, loaded the same way.
try {
    . "$here\objnode\deps\objc-fragment.ps1"
} catch {
    Say "objc: the fragment was not loaded: $($_ | Out-String)"
    function ObjC-Prepare { }
    function ObjC-Run { }
}
# ---- r7/F end ----

# ---- r8/J begin ----
# What binds is what the grant names, every allowed name has an address, and the C controls
# (r8/J): `ObjBind-Prepare` and `ObjBind-Run`, loaded the same way.
try {
    . "$here\objnode\deps\objbind-fragment.ps1"
} catch {
    Say "objbind: the fragment was not loaded: $($_ | Out-String)"
    function ObjBind-Prepare { }
    function ObjBind-Run { }
}
# ---- r8/J end ----

# ---- r13/W begin ----
# The parity driver, the case list of the loader probe, beside the script sets (r13/W):
# `ObjParity-Prepare` and `ObjParity-Run`, loaded the same way.
try {
    . "$here\objnode\win\parity-fragment.ps1"
} catch {
    Say "objparity: the fragment was not loaded: $($_ | Out-String)"
    function ObjParity-Prepare { }
    function ObjParity-Run { }
}
# ---- r13/W end ----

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
        New-Item -ItemType Directory -Force "$objnode\goofi-rt", "$objnode\goofi-sdk" | Out-Null
        # The manifest alone: the library builds the sources of win/rt where they are, so every
        # file they take by a path is found (round 13 lost `places.rs` in a copy of them).
        $rtSrc = (Resolve-Path "$objnodeSrc\rt").Path -replace '\\', '/'
        Set-Content "$objnode\goofi-rt\Cargo.toml" @"
[package]
name = "goofi_rt"
version = "0.0.0"
edition = "2021"
build = "$rtSrc/build.rs"
[lib]
crate-type = ["dylib"]
path = "$rtSrc/src/lib.rs"
[dependencies]
goofi-sdk = { path = "$repo/backend/goofi-sdk" }
goofi-core = { path = "$repo/backend/goofi-core" }
rustfft = "6.4.1"
realfft = "3"
libm = "0.2"
[features]
default = ["goofi"]
goofi = []
c-glue = []
[profile.release]
opt-level = 3
debug = false
panic = "unwind"
[workspace]
"@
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
    # ---- r5/Z begin ----
    ObjDep-Prepare
    # ---- r5/Z end ----
    # ---- r6/B begin ----
    try { ObjBuild-Prepare } catch { Say "objbuild: the prepare part FAILED :: $($_ | Out-String)" }
    # ---- r6/B end ----
    # ---- r6/C begin ----
    try { ObjSys-Prepare } catch { Say "objsys: the prepare part FAILED :: $($_ | Out-String)" }
    # ---- r6/C end ----
    # ---- r7/G begin ----
    try { ObjGpu-Prepare } catch { Say "objgpu: the prepare part FAILED :: $($_ | Out-String)" }
    # ---- r7/G end ----
    # ---- r7/H begin ----
    try { ObjReach-Prepare } catch { Say "objreach: the prepare part FAILED :: $($_ | Out-String)" }
    # ---- r7/H end ----
    # ---- r8/K begin ----
    try { ObjCrates-Prepare } catch { Say "objcrates: the prepare part FAILED :: $($_ | Out-String)" }
    # ---- r8/K end ----
    # ---- r7/F begin ----
    try { ObjC-Prepare } catch { Say "objc: the prepare part FAILED :: $($_ | Out-String)" }
    # ---- r7/F end ----
    # ---- r8/J begin ----
    try { ObjBind-Prepare } catch { Say "objbind: the prepare part FAILED :: $($_ | Out-String)" }
    # ---- r8/J end ----
    # ---- r13/W begin ----
    try { ObjParity-Prepare } catch { Say "objparity: the prepare part FAILED :: $($_ | Out-String)" }
    # ---- r13/W end ----
    # ==== BEGIN node speed bench (round 4, agent R) ====
    ObjBench-Prepare
    # ==== END node speed bench (round 4, agent R) ====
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
    # r15/L task 5: the parity driver links and calls these objects in the same stage (`probe.obj`,
    # `probe.no-unwind`, `broken.stale`, `probetls.obj`, `probetls-emu.obj`, `tls.obj`,
    # `tls-emu.obj`, `probeguard.obj`, `probestatic.obj`, `uses.<class>.grant-*`). This part keeps
    # the builds, the cases that have no parity case, and the shadow stack stages (`$cases`).
    Five 'objnode: one rustc call, no linker: the probe node to objects' { ObjNode-Build "$objnodeSrc\node\probe_wrap.rs" 'probe' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probe" }
    Five 'objnode: BROKEN the node as a DLL built on this machine' { & $hostExe dll "$objnode\probe-node.dll" victim_answer }
    Five 'objnode: BROKEN runtime DLL unsigned' { & $hostExe obj "$objnode\bin-unsigned\probe_rt.dll" "$objnode\$when-probe" }
    Five 'objnode: one rustc call: an object for another build of the runtime' { ObjNode-Build "$objnodeSrc\node\probestale_wrap.rs" 'probestale' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probestale" }
    Five 'objnode: one rustc call: a node with its own thread_local' { ObjNode-Build "$objnodeSrc\node\probetls_wrap.rs" 'probetls' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probetls" }
    # The same node with the emulated TLS model: no `.tls$` section, one call into the runtime.
    Five 'objnode: one rustc call: own thread_local, emulated TLS' { ObjNode-Build "$objnodeSrc\node\probetls_wrap.rs" 'probetls' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probetls-emu" @('-Z', 'tls-model=emulated') }
    # ---- r4/S begin: a node's own thread_local in the native model ----
    # ProbeTlsNative has a const, a lazy and a destructor thread_local!; the host makes two
    # instances, and an input of 1 runs `touch` on a new thread. The access is the compiler's own
    # inline sequence (`_tls_index`, the TEB's array, a SECREL offset); `_tls_index` holds the
    # runtime DLL's index and the offsets point into its arena (`goofi_rt_tls_arena`). The parity
    # cases `tls.obj` and `tls-emu.obj` link and call it. EXPECTED, the same in both models, x5 exit=0:
    #   ... :: version 7; a[0.0, 0.5, 1.0, 2.0] -> [1001.0, 4.0]; a[1.0] -> [1001.0, 4.0, 7.0];
    #   a[0.0, 0.5, 1.0, 2.0] -> [1002.0, 5.0]; a[2.0] -> [1002.0, 7.0]; a[3.0] -> [1002.0, 7.0];
    #   a[3.0] -> [1002.0, 7.0]; b[0.0, 3.0] -> [1003.0, 6.0]; b[1.0] -> [1001.0, 4.0, 14.0] :: unloaded
    # `[1001.0, 4.0, 7.0]`: the new thread starts at the initial values (1000 + 1, "tls" + "!"),
    # and its destructor ran at its exit (+7); `b[1.0]`: a second new thread, 14. Other answers:
    #   "... the runtime library has no thread-local arena"   a probe_rt.dll without rt/src/os/arena.rs
    #   "... has no room for the node's N bytes"                the 16 KiB arena is full
    #   "... is not inside its thread-local block"             the DLL's TLS directory is not as read
    #   exit=-1073741819 at `a[1.0]`: the new thread's block was not filled (the `.CRT$XLC` callback)
    Five 'objnode: one rustc call: own thread_local, native model, three forms' { ObjNode-Build "$objnodeSrc\node\probetlsnative_wrap.rs" 'probetlsnative' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probetlsnative" }
    Five 'objnode: one rustc call: own thread_local, three forms, emulated TLS' { ObjNode-Build "$objnodeSrc\node\probetlsnative_wrap.rs" 'probetlsnative' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probetlsnative-emu" @('-Z', 'tls-model=emulated') }
    # The probe node with `export_guarded!`: the SDK's `catch` is `probe_sdk::guard`, code of
    # probe_rt.dll, so a caught panic continues in a signed image. The dry link (r4/S scheck, with
    # `-Z ehcont-guard`) counts the objects' catch continuations: the probe node 4 (the SDK's 2, and
    # 2 of std's thread spawn, which the node instantiates), the same node guarded 2 (std's), a
    # node with no thread 1 and guarded 0. The parity case `probeguard.obj` answers as `probe.obj`;
    # under shadow stacks see `$cases`. If that line ends with -1073740791 too, build probe_rt.dll
    # with `-Z ehcont-guard`, so that its own continuation is in its table.
    Five 'objnode: one rustc call: the probe node, catch in the runtime library' { ObjNode-Build "$objnodeSrc\node\probeguard_wrap.rs" 'probe' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probeguard" }
    # ---- r4/S end ----

    # A node with writable statics: data the loader maps writable beside the read-only data.
    Five 'objnode: one rustc call: a node with writable statics' { ObjNode-Build "$objnodeSrc\node\probestatic_wrap.rs" 'probestatic' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probestatic" }
    # The probe node with the table of its `catch` continuation addresses (`.gehcont$y`): the
    # loader gives them to Windows, which a process with shadow stacks needs to catch a panic.
    Five 'objnode: one rustc call: the probe node with the catch continuation table' { ObjNode-Build "$objnodeSrc\node\probe_wrap.rs" 'probe' "$objnode\sdk" @('probe_sdk') "$objnode\$when-probe-ehcont" @('-Z', 'ehcont-guard') }
    Five 'objnode: objects with the catch continuation table (-Z ehcont-guard)' { & $hostExe obj $rt "$objnode\$when-probe-ehcont" }

    # The capability gate (objload::caps): one control node for each class. Without its grant the
    # node is refused before any memory is mapped; with it the node runs. No grant holds `hooks`,
    # `global` or `exit`: those three are refused under `all` too. The parity cases
    # `uses.<class>.grant-none` and `uses.<class>.grant-<grant>` link them; these are the builds.
    $own = [ordered]@{ files = 'files'; network = 'network'; processes = 'processes'; environment = 'environment'; threads = 'threads,environment,stdio'; time = 'time'; stdio = 'stdio'; hooks = 'all'; global = 'all'; exit = 'all' }
    foreach ($class in $own.Keys) {
        Five "objnode: one rustc call: the control that uses $class" { ObjNode-Build "$objnodeSrc\node\uses_wrap.rs" 'uses' "$objnode\sdk" @('probe_sdk') "$objnode\$when-uses-$class" @('--cfg', "uses_$class") }
    }

    # ---- r5/Y begin: the confined child tier (confine-fragment.ps1) ----
    try { ObjConfine-Run $when $hostExe $rt } catch { Say "objnode r5/Y: the part FAILED :: $($_ | Out-String)" }
    # ---- r5/Y end ----

    # Process mitigations of Windows. EXPECTED: Control Flow Guard answers as the plain host. With
    # shadow stacks a `catch` in the node needs its continuation address registered: the objects
    # without the table are the broken variant. Arbitrary Code Guard (BlockDynamicCode) must FAIL
    # at VirtualProtect, and goofi never turns it on for itself.
    if (Test-Path "$objnode\bin\objhost-cfg.exe") {
        Five 'objnode: host built with Control Flow Guard links and calls the node' { & "$objnode\bin\objhost-cfg.exe" obj $rt "$objnode\$when-probe" }
    }
    # r15/L: the holds of the runtime under each stage. `held`: a thread of the node starts
    # through the forward of `Thread::new`, enters through the forward of its entry, outlives
    # the drop of the image, and a thread-local destructor of the image runs at its exit.
    # `reloads`: 20 edits, each called on a second thread that drains. `edge ... start`: 1000
    # thread starts the system refuses give their holds back. EXPECTED in every stage, x5 exit=0:
    #   held:    ... dropped while its thread waits: images still mapped 1, held 1; the thread
    #            answered 42 (true); it ended (true): images still mapped 0, held 0, ...
    #   reloads: 20 of 20 loads; ... after the second thread ended: images still mapped 0, held 0; ...
    #   edge:    call [0, 1000] (refused starts) -> [1000.0]; dropped: images still mapped 0, held 0
    # Under a shadow stack these rows count only where the stage's policy line holds
    # `EnableUserShadowStack`.
    Five 'objnode: one rustc call: the hold node' { ObjNode-Build "$objnodeSrc\node\hold_wrap.rs" 'hold' "$objnode\sdk" @('probe_sdk') "$objnode\$when-hold" }
    Five 'objnode: one rustc call: the edge node' { ObjNode-Build "$objnodeSrc\node\edge_wrap.rs" 'edge' "$objnode\sdk" @('probe_sdk') "$objnode\$when-edge" }
    # A stage that asks for a shadow stack (the /CETCOMPAT host, the UserShadowStack mitigations)
    # measures it only when the policy of the process holds `EnableUserShadowStack`. Run 54: the
    # policy of windows-2025 was 0x100, and Windows on Arm answers no policy. Then one line with
    # the fixed tag NOT MEASURED, and every row of the stage carries `(NOT MEASURED)` in its tag.
    $cases = {
        param([string]$exe, [string]$tag)
        if ($tag -match 'CETCOMPAT|UserShadowStack') {
            $policy = (& $exe shadow 2>&1 | Out-String).Trim()
            if ($policy -notmatch 'EnableUserShadowStack') {
                Say "[objnode: ${tag}: NOT MEASURED] the stage asks for a shadow stack and the process policy has no EnableUserShadowStack :: $policy"
                $tag = "$tag (NOT MEASURED)"
            }
        }
        Five "objnode: ${tag}: the control: the host catches its own panic" { & $exe catch }
        Five "objnode: ${tag}: a node that catches no panic" { & $exe obj $rt "$objnode\$when-probestatic" }
        Five "objnode: ${tag}: BROKEN objects without the catch continuation table" { & $exe obj $rt "$objnode\$when-probe" }
        Five "objnode: ${tag}: objects with the catch continuation table" { & $exe obj $rt "$objnode\$when-probe-ehcont" }
        # Run 17: Windows refuses the registration a process makes for itself (os error 5). The
        # same objects, with the addresses registered by a second process before the node runs.
        Five "objnode: ${tag}: the shadow stack policy of the process" { & $exe shadow }
        Five "objnode: ${tag}: objects with the table, registered by a second process" { & $exe obj-helper $rt "$objnode\$when-probe-ehcont" }
        Five "objnode: ${tag}: the catch in the runtime library (r4/S)" { & $exe obj $rt "$objnode\$when-probeguard" }
        Five "objnode: ${tag}: holds: a thread of the node outlives the drop, its destructor at its exit" { & $exe held $rt "$objnode\$when-hold" }
        Five "objnode: ${tag}: holds: 20 edits, each called on a second thread" { & $exe reloads $rt "$objnode\$when-hold" 20 }
        Five "objnode: ${tag}: holds: 1000 thread starts the system refuses" { & $exe edge $rt "$objnode\$when-edge" start 1000 }
    }
    & $cases $hostExe 'no mitigation'
    if (Test-Path "$objnode\bin\objhost-cet.exe") {
        & $cases "$objnode\bin\objhost-cet.exe" 'host marked /CETCOMPAT'
    }
    # A mitigation set for the program's name lives in this registry key. Run 14: `-Remove` of
    # Set-ProcessMitigation failed ("Invalid input parameters") and left the mitigation set.
    $ifeo = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\objhost.exe'
    Remove-Item $ifeo -Recurse -Force -ErrorAction SilentlyContinue
    # Strict mode is an addition to UserShadowStack: alone it sets nothing (run 17).
    foreach ($names in @('UserShadowStack'), @('UserShadowStack', 'UserShadowStackStrictMode'), @('BlockDynamicCode')) {
        $m = $names -join '+'
        try {
            Set-ProcessMitigation -Name objhost.exe -Enable $names -ErrorAction Stop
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
            Set-Content $wrapper "#[forbid(unsafe_code)]`n#[path = `"$path`"]`nmod node;`ngoofi_sdk::$($node[0])::cdylib!(node, `"$($node[0])`", `"probe-sdk-hash`");`nextern `"C`" {`n    #[link_name = `"probe_rt_tag_BUILD`"]`n    static RT_TAG: u8;`n}`n#[used]`nstatic RT_TAG_REF: &u8 = unsafe { &RT_TAG };"
            Five "objnode: one rustc call, $name" { ObjNode-Build $wrapper $name "$objnode\goofi-sdk" @('goofi_sdk', 'goofi_core', 'rustfft', 'realfft', 'libm') "$objnode\$when-$name" }
            Five "objnode: signed host links and calls $name" { & $hostExe goofi "$objnode\bin\goofi_rt.dll" "$objnode\$when-$name" }
        }
    } else {
        Say 'objnode: no goofi_rt.dll (see the prepare stage); the real-node part is skipped'
    }
    # ---- r5/Z begin ----
    ObjDep-Run $when $hostExe $rt
    # ---- r5/Z end ----
    # ---- r6/B begin ----
    try { ObjBuild-Run $when $hostExe $rt } catch { Say "objbuild: the run part FAILED :: $($_ | Out-String)" }
    # ---- r6/B end ----
    # ---- r6/C begin ----
    try { ObjSys-Run $when $hostExe $rt } catch { Say "objsys: the run part FAILED :: $($_ | Out-String)" }
    # ---- r6/C end ----
    # ---- r7/G begin ----
    try { ObjGpu-Run $when $hostExe $rt } catch { Say "objgpu: the run part FAILED :: $($_ | Out-String)" }
    # ---- r7/G end ----
    # ---- r8/M begin ----
    try { ObjGpu-LoadTime $when $hostExe $rt } catch { Say "objgpu r8/M: the load-time part FAILED :: $($_ | Out-String)" }
    # ---- r8/M end ----
    # ---- r7/H begin ----
    try { ObjReach-Run $when $hostExe $rt } catch { Say "objreach: the run part FAILED :: $($_ | Out-String)" }
    # ---- r7/H end ----
    # ---- r8/K begin ----
    try { ObjCrates-Run $when $hostExe $rt } catch { Say "objcrates: the run part FAILED :: $($_ | Out-String)" }
    # ---- r8/K end ----
    # ---- r7/F begin ----
    try { ObjC-Run $when $hostExe $rt } catch { Say "objc: the run part FAILED :: $($_ | Out-String)" }
    # ---- r7/F end ----
    # ---- r8/J begin ----
    try { ObjBind-Run $when $hostExe $rt } catch { Say "objbind: the run part FAILED :: $($_ | Out-String)" }
    # ---- r8/J end ----
    # ---- r13/W begin ----
    try { ObjParity-Run $when } catch { Say "objparity: the run part FAILED :: $($_ | Out-String)" }
    # ---- r13/W end ----
    # ==== BEGIN node speed bench (round 4, agent R) ====
    ObjBench-Run $when
    # ==== END node speed bench (round 4, agent R) ====
}

# ==== BEGIN node speed bench (round 4, agent R) ====
# The speed of one goofi node as today's library (a DLL that cargo builds with goofi's own profile,
# signed with the test signer, which stands for a signature the policy allows) against the same
# node file as objects linked in memory against goofi_rt.dll. `objhost-bench.exe` is objhost built
# by the workspace `objnode\bench` with its bench mode; it sends both forms the same request bytes
# through the node's C entry, checks that the first replies are bit-equal, and times them
# interleaved. The same rows as `objnode/bench/bench.sh` (macOS, Linux).
#
# How to read a line (one per row, no address in it):
#   [bench <row>] exit=0 :: row <row> :: ns per call: lib median M min A max B spread S% reference |
#       obj median ... spread S% ratio R (of minimums R2) :: 9 rounds of N calls each, order rotating ::
#       first replies bit-equal (K bytes) :: cpu busy X% of C CPUs during the row (this row is 1 CPU) :: steady
#   R is obj over lib: above 1.00 the objects are slower. T1 asks R <= 1.05 on every row.
#   NOISY at the end: a form's spread is over 10 %, or R2 and R differ by more than 3 %. A hosted
#   runner is a shared virtual machine: a NOISY row says nothing either way; read R2 (the ratio of
#   the minimums, the least disturbed calls) and repeat the job before drawing a conclusion.
#   "cpu busy" well above 100/C % means other work ran on the machine during the row.
#   EXPECTED: R within 0.95 to 1.05 on every row but BROKEN; the BROKEN row (objects at opt-level 1)
#   R clearly above 1 (Linux: about 1.3 to 2), which shows the bench can see a loss.
#   `thread_local, mode tls` gives ns per ACCESS of the node's own thread_local!: lib (native TLS of
#   a DLL) against obj-emulated (-Z tls-model=emulated, the form this loader links on Windows);
#   `mode plain` is the same loop on a plain static, the floor. Linux measured 1.98 against 3.98 ns.
#   "first replies DIFFER" or "outputs DIFFER": the two forms computed different bits; the ratio
#   of that row is not a like-for-like comparison.
#   "FAILED: form lib: Windows did not load ...: os error 4551": the policy refused the signed DLL.
$objBenchRows = @(
    @('signal', 'node-bundles/signal/Math.rs', 'signal Math 32x1024', @('--shape', '32x1024')),
    @('signal', 'node-bundles/signal/Math.rs', 'signal Math 32x1024 clamp', @('--shape', '32x1024', '--param', 'range.bound=clamp')),
    @('signal', 'node-bundles/signal/Filter.rs', 'signal Filter 32x1024 causal', @('--shape', '32x1024', '--param', 'filter.phase=causal')),
    @('signal', 'node-bundles/signal/Fft.rs', 'signal Fft 32x1024 complex', @('--shape', '32x1024', '--param', 'fft.form=complex')),
    @('signal', 'node-bundles/signal/Psd.rs', 'signal Psd 32x1024', @('--shape', '32x1024')),
    @('audio', 'node-bundles/audio/Reverb.rs', 'audio Reverb 1ch', @('--channels', '1')),
    @('audio', 'node-bundles/audio/Gain.rs', 'audio Gain 1ch', @('--channels', '1')),
    @('audio', 'node-bundles/audio/BandFilter.rs', 'audio BandFilter 1ch', @('--channels', '1')),
    @('signal', 'node-bundles/signal/Null.rs', 'micro: signal Null 1x1, the call alone', @('--shape', '1x1')),
    @('audio', 'node-bundles/audio/Null.rs', 'micro: audio Null 1ch, the call alone', @('--channels', '1')),
    @('signal', '.github/sac-probe/objnode/bench/nodes/TlsCount.rs', '', @())
)
$objBench = "$objnode\bench"

function ObjBench-Name($row) { "$($row[0])_$([IO.Path]::GetFileNameWithoutExtension($row[1]).ToLower())" }

# The node's compile in the proposed form, with the flags of today's profile: `-C incremental`
# included, without which rustc makes other code for some nodes (r2/I: Fft complex 1.13 slower).
function ObjBench-Obj($row, [string]$dir, [string[]]$more = @()) {
    $repo = (Resolve-Path "$here\..\..").Path -replace '\\', '/'
    $name = ObjBench-Name $row
    $wrapper = "$objBench\wrap-$name.rs"
    Set-Content $wrapper "#[forbid(unsafe_code)]`n#[path = `"$repo/$($row[1])`"]`nmod node;`ngoofi_sdk::$($row[0])::cdylib!(node, `"$($row[0])`", `"bench`");"
    $inc = "$objBench\inc\$(Split-Path $dir -Leaf)"
    Remove-Item $inc -Recurse -Force -ErrorAction SilentlyContinue
    ObjNode-Build $wrapper $name "$objnode\goofi-sdk" @('goofi_sdk', 'goofi_core', 'rustfft', 'realfft', 'libm') $dir (@('-C', "incremental=$inc") + $more)
}

# The release machine's part: today's DLLs (cargo and this machine's linker, goofi's profile, as
# goofi-build writes the crate), signed; the objects of the same files; the bench host, signed.
function ObjBench-Prepare {
    if (-not (Test-Path "$objnode\bin\goofi_rt.dll")) {
        Say 'objnode bench: no goofi_rt.dll (see the prepare stage); the bench is skipped'
        return
    }
    $t0 = Get-Date
    $cert = Test-Signer
    $repo = (Resolve-Path "$here\..\..").Path -replace '\\', '/'
    New-Item -ItemType Directory -Force $objBench, "$objBench\dll", "$objBench\obj" | Out-Null
    Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
    foreach ($row in $objBenchRows) {
        $name = ObjBench-Name $row
        if (Test-Path "$objBench\dll\$name.dll") { continue }
        $crate = "$objBench\crates\$name"
        New-Item -ItemType Directory -Force "$crate\src" | Out-Null
        $deps = if ($row[0] -eq 'signal') { "rustfft = `"6.4.1`"`nrealfft = `"3`"`nlibm = `"0.2`"" } else { 'libm = "0.2"' }
        Set-Content "$crate\Cargo.toml" "[package]`nname = `"$name`"`nversion = `"0.0.0`"`nedition = `"2021`"`npublish = false`n`n[lib]`ncrate-type = [`"cdylib`"]`n`n[dependencies]`ngoofi-sdk = { path = `"$repo/backend/goofi-sdk`" }`ngoofi-core = { path = `"$repo/backend/goofi-core`" }`n$deps`n`n[profile.release]`nopt-level = 3`ndebug = false`nincremental = true`ncodegen-units = 16`npanic = `"unwind`"`n`n[workspace]"
        Set-Content "$crate\src\lib.rs" "#[forbid(unsafe_code)]`n#[path = `"$repo/$($row[1])`"]`nmod node;`ngoofi_sdk::$($row[0])::cdylib!(node, `"$($row[0])`", `"bench`");"
        if (-not (Test-Path "$crate\Cargo.lock")) { Copy-Item "$repo/Cargo.lock" "$crate\Cargo.lock" }
        $env:CARGO_TARGET_DIR = "$objBench\tn"
        & cargo build --release --manifest-path "$crate\Cargo.toml" 2>"$objBench\dll-$name.err" | Out-Null
        $code = $LASTEXITCODE
        Remove-Item Env:\CARGO_TARGET_DIR
        # cargo 1.100 keeps no fixed `release\deps`: take the newest file of that name anywhere.
        $dll = Get-ChildItem "$objBench\tn" -Recurse -Filter "$name.dll" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if ($dll) {
            Copy-Item $dll.FullName "$objBench\dll" -Force
            $r = Set-AuthenticodeSignature -FilePath "$objBench\dll\$name.dll" -Certificate $cert -HashAlgorithm SHA256
            Say "objnode bench: today's DLL $name.dll: cargo exit=$code, $((Get-Item "$objBench\dll\$name.dll").Length) bytes, signed: $($r.Status)"
        } else {
            Say "objnode bench: today's DLL $name.dll: cargo exit=$code, no file"
            Get-Content "$objBench\dll-$name.err" -Tail 4 | ForEach-Object { Say "    $_" }
        }
        Say "objnode bench: objects of ${name}: $(ObjBench-Obj $row "$objBench\obj\$name" 2>&1)"
    }
    $math = $objBenchRows[0]
    Say "objnode bench: BROKEN variant, signal_math at opt-level 1: $(ObjBench-Obj $math "$objBench\obj\signal_math-o1" @('-C', 'opt-level=1') 2>&1)"
    $tls = $objBenchRows[-1]
    Say "objnode bench: TlsCount, emulated TLS: $(ObjBench-Obj $tls "$objBench\obj\signal_tlscount-emu" @('-Z', 'tls-model=emulated') 2>&1)"
    # The bench host: objhost's source with the bench mode and goofi's SDK. The target directory of
    # goofi_rt.dll has the same profile and flags, so the SDK closure is not compiled twice.
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:CARGO_TARGET_DIR = "$objnode\tg"
    & cargo build --release --manifest-path "$objnodeSrc\..\bench\Cargo.toml" 2>"$objBench\host.err" | Out-Null
    $code = $LASTEXITCODE
    Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR
    $exe = Get-ChildItem "$objnode\tg" -Recurse -Filter 'objhost.exe' -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($exe) {
        Copy-Item $exe.FullName "$objnode\bin\objhost-bench.exe" -Force
        $r = Set-AuthenticodeSignature -FilePath "$objnode\bin\objhost-bench.exe" -Certificate $cert -HashAlgorithm SHA256
        Say "objnode bench: objhost-bench.exe: cargo exit=$code, signed: $($r.Status)"
    } else {
        Say "objnode bench: objhost-bench.exe: cargo exit=$code, no file"
        Get-Content "$objBench\host.err" -Tail 6 | ForEach-Object { Say "    $_" }
    }
    Say "objnode bench: prepare took $([math]::Round(((Get-Date) - $t0).TotalSeconds)) s"
    ObjBenchW-Prepare # r5/W
}

# Every row once, with the host given. 9 rounds of 100 ms for each form: about 30 s for all rows.
function ObjBench-Run([string]$when) {
    $exe = "$objnode\bin\objhost-bench.exe"
    if (-not (Test-Path $exe)) {
        Say 'objnode bench: no objhost-bench.exe (see the prepare stage); the bench is skipped'
        return
    }
    Say "==== ${when}: node speed, today's DLL against objects linked in memory ===="
    $t0 = Get-Date
    $rt = "$objnode\bin\goofi_rt.dll"
    $common = @('--rt', $rt, '--rounds', '9', '--ms', '100')
    foreach ($row in $objBenchRows[0..($objBenchRows.Count - 2)]) {
        $name = ObjBench-Name $row
        $type = [IO.Path]::GetFileNameWithoutExtension($row[1])
        $more = $row[3]
        Try-Run "bench $($row[2])" { & $exe bench $row[0] $type --lib lib "$objBench\dll\$name.dll" --obj obj "$objBench\obj\$name" --row $row[2] @common @more }
    }
    Try-Run 'bench BROKEN signal Math, objects at opt-level 1' { & $exe bench signal Math --lib lib "$objBench\dll\signal_math.dll" --obj obj "$objBench\obj\signal_math" --obj obj-O1 "$objBench\obj\signal_math-o1" --row 'BROKEN signal Math 32x1024, objects at opt-level 1' --shape 32x1024 @common }
    foreach ($mode in 'tls', 'plain') {
        Try-Run "bench thread_local, mode $mode" { & $exe bench signal TlsCount --lib lib "$objBench\dll\signal_tlscount.dll" --obj obj-emulated "$objBench\obj\signal_tlscount-emu" --row "thread_local, mode $mode" --param "count.mode=$mode" --per 1000000 --shape 1x1 @common }
        # A row of its own: if the native model does not link here, the emulated row above still answers.
        Try-Run "bench thread_local, native model, mode $mode" { & $exe bench signal TlsCount --lib lib "$objBench\dll\signal_tlscount.dll" --obj obj-native "$objBench\obj\signal_tlscount" --row "thread_local, native model, mode $mode" --param "count.mode=$mode" --per 1000000 --shape 1x1 @common }
    }
    Say "objnode bench: the rows took $([math]::Round(((Get-Date) - $t0).TotalSeconds)) s"
    ObjBenchW-Run $when # r5/W
}
# ==== END node speed bench (round 4, agent R) ====

# ---- r5/W begin: what costs the objects time on the audio call of Windows on Arm (round 5, item A)
# Called by ObjBench-Prepare (ObjBenchW-Prepare, at its end) and by ObjBench-Run (ObjBenchW-Run
# $when, at its end). The probe nodes are in objnode\bench\nodes: Calls, Copy, Chain, entry.rs.
# Forms beside `lib` (the reference, today's DLL with VCRUNTIME140.dll) and `obj` (the objects
# at the loader's placement of round 5: within the reach of a call into goofi_rt.dll):
#   obj-far     the same objects at the placement before round 5 (1.75 GiB; on ARM64 every call
#               into goofi_rt.dll goes through a veneer). Run 19 measured this form.
#   lib-static  today's DLL built with the static C runtime: memcpy and memset are then the same
#               code in both forms (the objects take goofi_rt.dll's static copy).
#   obj-entry   objects whose audio entry (`process`) is compiled into the node, as in the DLL.
#   obj-more    the control: the Chain objects built 5 % longer.
# Each objects form adds `placement: <form> N stubs, M MiB from the runtime` to its line.
# EXPECTED (ARM64): placement of `obj` 1 stub (the unwind handler; a node that calls ucrtbase
#   math adds one for each such function) and under 128 MiB; `obj-far` about 12 to 20 stubs and
#   about 1700 MiB. x64: both under 2048 MiB, no stub for a runtime function: `obj` and `obj-far`
#   alike. CONTROL ratio 1.04 to 1.06 on both. What each row decides: see the report r5/W.
$objBenchW = @(
    @('Null', 'node-bundles/audio/Null.rs'),
    @('Gain', 'node-bundles/audio/Gain.rs'),
    @('Reverb', 'node-bundles/audio/Reverb.rs'),
    @('BandFilter', 'node-bundles/audio/BandFilter.rs'),
    @('Calls', '.github/sac-probe/objnode/bench/nodes/Calls.rs'),
    @('Copy', '.github/sac-probe/objnode/bench/nodes/Copy.rs'),
    @('Chain', '.github/sac-probe/objnode/bench/nodes/Chain.rs')
)

# Today's DLL of one audio node file into $out, built in the target directory $target with the
# RUSTFLAGS given ('' for none), signed. One line.
function ObjBenchW-Dll([string]$name, [string]$file, [string]$target, [string]$flags, [string]$out) {
    $repo = (Resolve-Path "$here\..\..").Path -replace '\\', '/'
    $crate = "$objBench\crates\$name"
    New-Item -ItemType Directory -Force "$crate\src", $out | Out-Null
    Set-Content "$crate\Cargo.toml" "[package]`nname = `"$name`"`nversion = `"0.0.0`"`nedition = `"2021`"`npublish = false`n`n[lib]`ncrate-type = [`"cdylib`"]`n`n[dependencies]`ngoofi-sdk = { path = `"$repo/backend/goofi-sdk`" }`ngoofi-core = { path = `"$repo/backend/goofi-core`" }`nlibm = `"0.2`"`n`n[profile.release]`nopt-level = 3`ndebug = false`nincremental = true`ncodegen-units = 16`npanic = `"unwind`"`n`n[workspace]"
    Set-Content "$crate\src\lib.rs" "#[forbid(unsafe_code)]`n#[path = `"$repo/$file`"]`nmod node;`ngoofi_sdk::audio::cdylib!(node, `"audio`", `"bench`");"
    if (-not (Test-Path "$crate\Cargo.lock")) { Copy-Item "$repo/Cargo.lock" "$crate\Cargo.lock" }
    if ($flags) { $env:RUSTFLAGS = $flags } else { Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue }
    $env:CARGO_TARGET_DIR = $target
    & cargo build --release --manifest-path "$crate\Cargo.toml" 2>"$out\$name.err" | Out-Null
    $code = $LASTEXITCODE
    Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    $dll = Get-ChildItem $target -Recurse -Filter "$name.dll" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $dll) { return "cargo exit=$code, no file" }
    Copy-Item $dll.FullName $out -Force
    $r = Set-AuthenticodeSignature -FilePath "$out\$name.dll" -Certificate (Test-Signer) -HashAlgorithm SHA256
    "cargo exit=$code, $((Get-Item "$out\$name.dll").Length) bytes, signed: $($r.Status)"
}

# The objects of one node file with the wrapper tail given, into $dir.
function ObjBenchW-Obj([string]$name, [string]$file, [string]$dir, [string]$tail) {
    $repo = (Resolve-Path "$here\..\..").Path -replace '\\', '/'
    $wrapper = "$objBench\wrap-$(Split-Path $dir -Leaf).rs"
    Set-Content $wrapper "#[forbid(unsafe_code)]`n#[path = `"$repo/$file`"]`nmod node;`n$tail"
    $inc = "$objBench\inc\$(Split-Path $dir -Leaf)"
    Remove-Item $inc -Recurse -Force -ErrorAction SilentlyContinue
    ObjNode-Build $wrapper $name "$objnode\goofi-sdk" @('goofi_sdk', 'goofi_core', 'rustfft', 'realfft', 'libm') $dir @('-C', "incremental=$inc")
}

function ObjBenchW-Prepare {
    if (-not (Test-Path "$objnode\bin\goofi_rt.dll")) { return }
    $t0 = Get-Date
    $repo = (Resolve-Path "$here\..\..").Path -replace '\\', '/'
    $cdylib = 'goofi_sdk::audio::cdylib!(node, "audio", "bench");'
    foreach ($node in $objBenchW) {
        $name = "audio_$($node[0].ToLower())"
        if ($node[1] -like '.github/*') {
            Say "objnode bench r5/W: today's DLL ${name}.dll: $(ObjBenchW-Dll $name $node[1] "$objBench\tn" '' "$objBench\dll")"
            Say "objnode bench r5/W: objects of ${name}: $(ObjBenchW-Obj $name $node[1] "$objBench\obj\$name" $cdylib 2>&1)"
        }
        if ($node[0] -ne 'Calls' -and $node[0] -ne 'Chain') {
            Say "objnode bench r5/W: today's DLL ${name}.dll with the static C runtime: $(ObjBenchW-Dll $name $node[1] "$objBench\tns" '-C target-feature=+crt-static' "$objBench\dll-static")"
        }
    }
    $env:GOOFI_BENCH_MORE = '1'
    try {
        Say "objnode bench r5/W: CONTROL objects of audio_chain, 5 % longer: $(ObjBenchW-Obj 'audio_chain' $objBenchW[6][1] "$objBench\obj\audio_chain-more" $cdylib 2>&1)"
    } finally {
        Remove-Item Env:\GOOFI_BENCH_MORE -ErrorAction SilentlyContinue
    }
    $entry = "include!(`"$repo/.github/sac-probe/objnode/bench/nodes/entry.rs`");"
    foreach ($node in $objBenchW[0..1]) {
        $name = "audio_$($node[0].ToLower())"
        Say "objnode bench r5/W: objects of $name with the audio entry in them: $(ObjBenchW-Obj $name $node[1] "$objBench\obj\$name-entry" $entry 2>&1)"
    }
    Say "objnode bench r5/W: prepare took $([math]::Round(((Get-Date) - $t0).TotalSeconds)) s"
}

function ObjBenchW-Run([string]$when) {
    $exe = "$objnode\bin\objhost-bench.exe"
    if (-not (Test-Path $exe)) { return }
    Say "==== ${when}: r5/W, the audio call: placement, C runtime, the entry's place ===="
    $t0 = Get-Date
    $common = @('--rt', "$objnode\bin\goofi_rt.dll", '--rounds', '9', '--ms', '100', '--channels', '1')
    $d = "$objBench\dll"
    $s = "$objBench\dll-static"
    $o = "$objBench\obj"
    Try-Run 'bench r5/W CONTROL Chain' { & $exe bench audio Chain --lib lib "$d\audio_chain.dll" --obj obj-more "$o\audio_chain-more" --row 'CONTROL audio Chain, objects 5 % longer (must be 1.04 to 1.06)' @common }
    foreach ($node in $objBenchW[0..3]) {
        $name = "audio_$($node[0].ToLower())"
        Try-Run "bench r5/W audio $($node[0])" { & $exe bench audio $node[0] --lib lib "$d\$name.dll" --obj obj "$o\$name" --obj-far obj-far "$o\$name" --lib lib-static "$s\$name.dll" --row "r5/W audio $($node[0]) 1ch" @common }
    }
    Try-Run 'bench r5/W audio Calls' { & $exe bench audio Calls --lib lib "$d\audio_calls.dll" --obj obj "$o\audio_calls" --obj-far obj-far "$o\audio_calls" --row 'r5/W audio Calls, 256 calls into the SDK' @common }
    foreach ($spec in @(@('64', '0'), @('256', '0'), @('4096', '0'), @('4096', '2'))) {
        Try-Run "bench r5/W audio Copy $($spec[0]) at $($spec[1])" { & $exe bench audio Copy --lib lib "$d\audio_copy.dll" --obj obj "$o\audio_copy" --obj-far obj-far "$o\audio_copy" --lib lib-static "$s\audio_copy.dll" --param "copy.floats=$($spec[0])" --param "copy.offset=$($spec[1])" --row "r5/W audio Copy, 16 x $($spec[0]) floats at offset $($spec[1])" @common }
    }
    foreach ($node in $objBenchW[0..1]) {
        $name = "audio_$($node[0].ToLower())"
        Try-Run "bench r5/W audio $($node[0]), the entry in the objects" { & $exe bench audio $node[0] --lib lib "$d\$name.dll" --obj obj "$o\$name" --obj obj-entry "$o\$name-entry" --row "r5/W audio $($node[0]), the entry in the objects" @common }
    }
    # The memory functions (lead, after run 24): today's DLL has the dynamic C runtime and calls
    # memcpy of vcruntime140.dll; the objects, and a DLL with the static C runtime, call the copy
    # the runtime DLL lends. Run 24: `obj` and `lib-static` read the same on every Copy row, up to
    # 1.20 on arm64 and 1.07 on x64 at 4096 floats. `obj-vcrt` is the same objects with memcpy,
    # memmove, memset and memcmp bound to vcruntime140.dll of System32.
    # EXPECTED when that is the cause: `obj` (the BROKEN variant) as in run 24, `obj-vcrt` 0.98
    # to 1.02 on the Copy rows, and nearer 1.00 than `obj` on Null and Gain.
    foreach ($spec in @(@('64', '0'), @('256', '0'), @('4096', '0'), @('4096', '2'))) {
        Try-Run "bench memory Copy $($spec[0]) at $($spec[1])" { & $exe bench audio Copy --lib lib "$d\audio_copy.dll" --obj obj "$o\audio_copy" --obj-vcrt obj-vcrt "$o\audio_copy" --lib lib-static "$s\audio_copy.dll" --param "copy.floats=$($spec[0])" --param "copy.offset=$($spec[1])" --row "memory: audio Copy, 16 x $($spec[0]) floats at offset $($spec[1])" @common }
    }
    foreach ($node in $objBenchW[0..3]) {
        $name = "audio_$($node[0].ToLower())"
        Try-Run "bench memory audio $($node[0])" { & $exe bench audio $node[0] --lib lib "$d\$name.dll" --obj obj "$o\$name" --obj-vcrt obj-vcrt "$o\$name" --lib lib-static "$s\$name.dll" --row "memory: audio $($node[0]) 1ch" @common }
    }
    Say "objnode bench r5/W: the rows took $([math]::Round(((Get-Date) - $t0).TotalSeconds)) s"
}
# ---- r5/W end
