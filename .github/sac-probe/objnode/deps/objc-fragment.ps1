# ---- r7/F begin: C code of a dependency, compiled by a bundled C compiler, linked in memory ----
# A dependency with C code (a `-sys` crate) needs a C compiler. goofi would ship one as a signed
# part of its toolchain: zig 0.17.1 (MIT), whose `zig cc` is clang 22 with its own headers. The
# host is the C front: objhost.exe by the names goofi-cc.exe and goofi-c++.exe (hard links), which
# cargo's `cc` crate starts as CC and CXX. The front refuses a step that links, gives zig the
# MinGW triple (zig ships the MinGW-w64 headers and no Microsoft headers; on x64 the gnu and the
# MSVC ABI differ only in `long double`, on ARM64 not at all) and starts zig only to compile (`-c`):
# a COFF object, no PE file. Archives come from `zig lib`. rustc puts the C objects into the -sys
# rlibs; the signed host reads them beside the node's objects and links all in memory.
#
# The runtime of this part is the objnode runtime with the feature `c-glue` (RUSTC_BOOTSTRAP=1 for
# `c_variadic`): it lends `fprintf`, `vfprintf`, `printf`, `snprintf`, `vsnprintf` over the UCRT's
# `__stdio_common_*` (what MinGW's libucrt.a adds; ucrtbase.dll does not export `fprintf`), and on
# x64 `___chkstk_ms` (the MinGW stack probe; the MSVC `__chkstk` keeps the same contract).
#
# The prepare stage (network, no policy) downloads the ziglang wheel from PyPI at a pinned SHA-256,
# unpacks it with tar.exe, signs zig.exe with the stand-in certificate (as the fragment signs the
# host) and keeps an unsigned copy: the broken variant. It builds the c-glue workspace, signs its
# objhost.exe and probe_rt.dll, makes the two front links, and fetches the crates of the bundle.
#
# EXPECTED with no policy (baseline) and under the enforced policy (enforced); Linux x86-64 gives
# the same call answers (MEASURED: zig objects and the gcc cdylib answer the same); the Windows
# lines are INFERENCE until CI runs them:
#   [objc: goofi-cc: the C kernel to one COFF object] x5 exit=0 :: 1 object file (N bytes), 0 PE files
#   [objc: one rustc call: the Rust side to an rlib] x5 exit=0 :: 1 rlib (N bytes), 0 PE files
#   [objc: one rustc call: the node against the rlib] x5 exit=0 :: N object files (N bytes), 0 PE files
#   [objc: grant none: the C kernel linked in memory] x5 exit=0 :: LOADED asks `none` grant `none`,
#       ... :: call [0.0] -> [52212.0, 14630.0, 34070.0, 5973.0, 901.0043]
#     (52212, 14630 is 0xCBF43926, the CRC-32 of "123456789"; 34070, 5973 the CRC-32 of the 100000
#     bytes the node makes; 901.0043 the sum of the C low-pass filter.)
#   [objc: BROKEN the C kernel's node without its C object] x5 exit=1 :: FAILED: REFUSED: the node asks for
#       unknown, which no grant holds (r6d_crc32, r6d_lowpass) ...
#   [objc: BROKEN goofi-cc with the unsigned zig.exe]
#       baseline: x5 exit=0 :: 1 object file ...
#       enforced: x5 exit=1 :: ... goofi cc: ...zig.exe: ... (os error 4551) ... 0 object file
#   [objc: BROKEN the unsigned zig.exe started by itself] baseline: x5 exit= :: exit=0 :: 0.17.1
#       enforced: x5 exit= :: REFUSED :: os error 4551
#   [objc: wrapped cargo, zstd-sys and soxr-sys with goofi-cc] exit=0 :: cargo exit=0; goofi-cc calls: N zig;
#       PE files made: N (objhost by link or copy N, other 0); programs started: cargo.exe 1, rustc.exe N,
#       objhost.exe N, build-script-build.exe 3, a linker 0
#     (Linux: 3 build scripts in memory, 64 C front calls, cargo exit=0, no system tool started.)
#   [objc: grant environment,time,stdio: zstd and soxr linked in memory] x5 exit=0 :: LOADED asks
#       `environment,time,stdio` ... :: call [0.0] -> [10600.0, 262144.0, 52942.0, 1.0, 59008.0, 27056.0]
#   [objc: the same, test 1 (soxr)] x5 exit=0 :: LOADED ... :: call [1.0] -> [4410.0, 0.0010142028,
#       -0.007123451, -0.070996314, 62980.0, 43667.0]  (soxr floats: the same on Windows is INFERENCE)
#   [objc: the same, test 3 (a panic in Rust over a C error)] x5 exit=0 :: ... Err("panic: zstd: decompress failed")
#   [objc: BROKEN grant time,stdio] x5 exit=1 :: FAILED: REFUSED: the node asks for environment (getenv) ...
#   [objc: BROKEN the node without zstd-sys's archive] x5 exit=1 :: FAILED: REFUSED: ... unknown ... (ZSTD_...)
#   Other answers name the step: "objc: no zig.exe" (the download failed or its SHA-256 differs),
#   "goofi cc: refused: a step that links" (a build script asked to link), "objc: no c-glue host".
$objcSrc = "$here\objnode\deps"
$objc = "$objnode\objc"
$objcZig = "$objc\zigtree\ziglang\zig.exe"
# The broken variant: an unsigned copy beside the signed zig.exe, where zig finds its `lib`.
$objcZigUnsigned = "$objc\zigtree\ziglang\zig-unsigned.exe"
# The ziglang 0.17.1 wheels on PyPI: file, SHA-256 (read from PyPI's JSON and checked by download).
$objcWheels = @{
    'x86_64-pc-windows-msvc'  = @('https://files.pythonhosted.org/packages/c8/6c/2013114fa780f0cf490cdc98bdd5bf7dce706a5dbd86e50ec4132cf7d4b1/ziglang-0.17.1-py3-none-win_amd64.whl', '69c3dfc3aff6a297ec4017aa904782c0e450eb988982d7f675d83edce27526fb')
    'aarch64-pc-windows-msvc' = @('https://files.pythonhosted.org/packages/70/34/a1d775ceaf325b08c3aca909865e057919d0fe1355e2b59081500ef230a1/ziglang-0.17.1-py3-none-win_arm64.whl', '27a8da5f8eaa0e76ebbc7c2594130ed4646c1101ada2ce0aa86fe580c74154b9')
}

# The host triple. The runner's own rustc answers only with no policy: the prepare stage asks it
# once and keeps the answer in a file.
function ObjC-Triple {
    if (-not (Test-Path "$objc\triple.txt")) {
        New-Item -ItemType Directory -Force $objc | Out-Null
        Set-Content "$objc\triple.txt" ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
    }
    (Get-Content "$objc\triple.txt" -First 1).Trim()
}

# Start a program by its path and answer its output, or the Windows error code of a refused start.
function ObjC-Launch([string]$exe, [string[]]$argv) {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $exe
    $info.Arguments = ($argv | ForEach-Object { '"' + $_ + '"' }) -join ' '
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    try {
        $p = [System.Diagnostics.Process]::Start($info)
    } catch {
        $e = $_.Exception
        while ($e.InnerException) { $e = $e.InnerException }
        if ($e -is [System.ComponentModel.Win32Exception]) { return "REFUSED :: os error $($e.NativeErrorCode)" }
        return "REFUSED :: $($e.Message)"
    }
    $text = $p.StandardOutput.ReadToEnd() + $p.StandardError.ReadToEnd()
    $p.WaitForExit()
    "exit=$($p.ExitCode) :: $($text.Trim())"
}

# The release machine's part: zig at its pinned hash, signed; the c-glue host and runtime, signed;
# the front links; the crates of the bundle.
function ObjC-Prepare {
    $triple = ObjC-Triple
    if (-not $objcWheels.ContainsKey($triple)) {
        Say "objc: no zig wheel for $triple; this part is skipped"
        return
    }
    New-Item -ItemType Directory -Force $objc, "$objc\dl", "$objc\bin", "$objc\sdk", "$objc\pm" | Out-Null
    $url = $objcWheels[$triple][0]
    $want = $objcWheels[$triple][1]
    $wheel = "$objc\dl\$(Split-Path -Leaf $url)"
    $saved = $ProgressPreference
    $ProgressPreference = 'SilentlyContinue'
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $wheel
    } catch {
        Say "objc: the download failed: $($_.Exception.Message)"
    } finally {
        $ProgressPreference = $saved
    }
    if (-not (Test-Path $wheel)) {
        Say 'objc: no wheel; this part is skipped'
        return
    }
    $got = (Get-FileHash -Algorithm SHA256 $wheel).Hash.ToLower()
    Say "objc: $(Split-Path -Leaf $wheel): $((Get-Item $wheel).Length) bytes, SHA-256 $got, pinned $want"
    if ($got -ne $want) {
        Remove-Item $wheel -Force
        Say 'objc: the SHA-256 differs from the pinned value; the wheel is deleted and this part is skipped'
        return
    }
    # A wheel is a zip file; tar.exe of Windows (bsdtar) reads zip and is faster than
    # Expand-Archive on the 16000 files of the zig tree.
    New-Item -ItemType Directory -Force "$objc\zigtree" | Out-Null
    & "$env:SystemRoot\System32\tar.exe" -xf $wheel -C "$objc\zigtree"
    Say "objc: tar.exe unpacked the wheel: exit=$LASTEXITCODE"
    if (-not (Test-Path $objcZig)) {
        Say 'objc: no zig.exe in the wheel; this part is skipped'
        return
    }
    Copy-Item $objcZig $objcZigUnsigned -Force
    $all = @(Get-ChildItem "$objc\zigtree" -Recurse -File | Where-Object { $_.FullName -ne $objcZigUnsigned })
    $pe = @($all | Where-Object { $_.Extension -in '.exe', '.dll' })
    Say "objc: the zig tree: $($all.Count) files, $(($all | Measure-Object Length -Sum).Sum) bytes, PE files: $(($pe | ForEach-Object { $_.Name }) -join ', ')"
    $cert = Test-Signer
    foreach ($f in $pe) {
        $r = Set-AuthenticodeSignature -FilePath $f.FullName -Certificate $cert -HashAlgorithm SHA256
        Say "objc: $($f.Name) signed: $($r.Status), $($f.Length) bytes"
    }

    # The objnode workspace with the runtime's C glue: host, sdk and runtime of one build.
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:CARGO_TARGET_DIR = "$objc\t"
    $env:RUSTC_BOOTSTRAP = '1'
    & cargo build --release --manifest-path "$objnodeSrc\Cargo.toml" --features probe_rt/c-glue 2>"$objc\build.err" | Out-Null
    Say "objc: cargo build of host, sdk and runtime with c-glue: exit=$LASTEXITCODE"
    Get-Content "$objc\build.err" -Tail 3 | ForEach-Object { Say "    $_" }
    Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR, Env:\RUSTC_BOOTSTRAP
    if (-not (Test-Path "$objc\t\release\objhost.exe")) {
        Say 'objc: no c-glue host; the bundle part is skipped'
        return
    }
    Copy-Item "$objc\t\release\objhost.exe", "$objc\t\release\probe_rt.dll" "$objc\bin" -Force
    $sdkRlib = Get-ChildItem "$objc\t" -Recurse -Filter 'libprobe_sdk-*.rlib' -File | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($sdkRlib) { Copy-Item $sdkRlib.FullName "$objc\sdk" -Force }
    foreach ($f in 'objhost.exe', 'probe_rt.dll') {
        $r = Set-AuthenticodeSignature -FilePath "$objc\bin\$f" -Certificate $cert -HashAlgorithm SHA256
        Say "objc: $f (c-glue) signed: $($r.Status)"
    }
    # The front: the signed host by two more names. A hard link is the same file: one signature.
    foreach ($n in 'goofi-cc.exe', 'goofi-c++.exe') {
        Remove-Item "$objc\bin\$n" -Force -ErrorAction SilentlyContinue
        New-Item -ItemType HardLink -Path "$objc\bin\$n" -Target "$objc\bin\objhost.exe" | Out-Null
    }
    Say "objc: front links: $((Get-ChildItem "$objc\bin" -Filter 'goofi-c*.exe' | ForEach-Object { "$($_.Name) $((Get-AuthenticodeSignature $_.FullName).Status)" }) -join ', ')"

    $env:CARGO_HOME = "$objc\home"
    Try-Run 'objc: cargo fetch --locked, the C bundle (the registry download)' { & cargo fetch --locked --manifest-path "$objcSrc\cbundle\Cargo.toml" 2>&1 | Select-Object -Last 2 }
    Remove-Item Env:\CARGO_HOME
}

# The environment of the C front for one call or one cargo run, on a PATH of Windows alone.
function ObjC-FrontEnv([string]$zig, [string]$cache, [string]$log) {
    $env:PATH = "$env:SystemRoot\System32"
    $env:OBJHOST_CC_ZIG = $zig
    $env:OBJHOST_CC_LOG = $log
    $env:ZIG_GLOBAL_CACHE_DIR = $cache
    $env:ZIG_LOCAL_CACHE_DIR = $cache
}

function ObjC-FrontClear {
    Remove-Item Env:\OBJHOST_CC_ZIG, Env:\OBJHOST_CC_LOG, Env:\ZIG_GLOBAL_CACHE_DIR, Env:\ZIG_LOCAL_CACHE_DIR -ErrorAction SilentlyContinue
}

# ONE goofi-cc call: the C kernel to one object in `$dir` (a fresh zig cache), with `$zig`.
function ObjC-Compile([string]$dir, [string]$zig) {
    New-Item -ItemType Directory -Force $dir | Out-Null
    Remove-Item "$dir\ckernel.o", "$dir-zc" -Recurse -Force -ErrorAction SilentlyContinue
    $triple = ObjC-Triple
    $saved = $env:PATH
    ObjC-FrontEnv $zig "$dir-zc" ''
    try {
        & "$objc\bin\goofi-cc.exe" "--target=$triple" -O2 -c "$objcSrc\ckernel\ckernel.c" -o "$dir\ckernel.o" 2>&1 | ForEach-Object { "$_" }
        $code = $LASTEXITCODE
    } finally {
        $env:PATH = $saved
        ObjC-FrontClear
    }
    $made = @(Get-ChildItem $dir -File -Filter 'ckernel.o' -ErrorAction SilentlyContinue)
    $pe = @(Get-ChildItem $dir, "$dir-zc" -Recurse -File -Include *.exe, *.dll -ErrorAction SilentlyContinue)
    $global:LASTEXITCODE = $code
    "$($made.Count) object file ($(($made | Measure-Object Length -Sum).Sum) bytes), $($pe.Count) PE files"
}

# ONE rustc call: the Rust side of the C kernel to an rlib in `$dir`.
function ObjC-Rlib([string]$dir) {
    New-Item -ItemType Directory -Force $dir | Out-Null
    Get-ChildItem $dir -File | Remove-Item -Force
    $saved = $env:PATH
    $env:PATH = "$env:SystemRoot\System32"
    try {
        & "$objnode\mini\bin\rustc.exe" --edition 2021 --crate-name ckernel --crate-type rlib --emit=link `
            -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C embed-bitcode=no -C extra-filename=-local `
            -C target-feature=+crt-static --out-dir $dir "$objcSrc\ckernel\lib.rs"
    } finally {
        $env:PATH = $saved
    }
    $made = Get-ChildItem $dir -File
    "$(@($made | Where-Object Extension -eq '.rlib').Count) rlib ($(($made | Measure-Object Length -Sum).Sum) bytes), $(@($made | Where-Object { $_.Extension -in '.dll', '.exe' }).Count) PE files"
}

# ONE wrapped cargo run of the C bundle in `$target`: the signed cargo and rustc, objhost as
# RUSTC_WRAPPER (build scripts in memory), goofi-cc as CC, `zig lib` as AR; offline, no linker.
function ObjC-Cargo([string]$target) {
    Remove-Item $target, "$target-node", "$target-zc" -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $target | Out-Null
    $log = "$target.log"
    $flog = "$target.cc.log"
    Remove-Item $log, $flog, "$target.wrap.log" -Force -ErrorAction SilentlyContinue
    $cargo = "$objnode\mini\bin\cargo.exe"
    if (-not (Test-Path $cargo)) { $cargo = "$tc\bin\cargo.exe" }
    $saved = $env:PATH
    ObjC-FrontEnv $objcZig "$target-zc" $flog
    $env:CARGO_HOME = "$objc\home"
    $env:CARGO_TARGET_DIR = $target
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:RUSTC = "$objnode\mini\bin\rustc.exe"
    $env:RUSTC_WRAPPER = "$objc\bin\objhost.exe"
    $env:OBJHOST_WRAP_RT = "$objc\bin\probe_rt.dll"
    $env:OBJHOST_WRAP_SDK = (Get-ChildItem "$objc\sdk" -Filter 'libprobe_sdk-*.rlib' | Select-Object -First 1).FullName
    $env:OBJHOST_WRAP_PM = "$objc\pm"
    $env:OBJHOST_WRAP_NODE = "$target-node"
    $env:OBJHOST_WRAP_LOG = "$target.wrap.log"
    $env:CC = "$objc\bin\goofi-cc.exe"
    $env:CXX = "$objc\bin\goofi-c++.exe"
    $env:AR = "$objcZig lib"
    $t = Get-Date
    try {
        & $cargo build --release --offline --locked --manifest-path "$objcSrc\cbundle\Cargo.toml" 2>$log | Out-Null
        $code = $LASTEXITCODE
    } finally {
        $env:PATH = $saved
        ObjC-FrontClear
        Remove-Item Env:\CARGO_HOME, Env:\CARGO_TARGET_DIR, Env:\RUSTFLAGS, Env:\RUSTC, Env:\RUSTC_WRAPPER, Env:\OBJHOST_WRAP_RT, Env:\OBJHOST_WRAP_SDK, Env:\OBJHOST_WRAP_PM, Env:\OBJHOST_WRAP_NODE, Env:\OBJHOST_WRAP_LOG, Env:\CC, Env:\CXX, Env:\AR -ErrorAction SilentlyContinue
    }
    $secs = [math]::Round(((Get-Date) - $t).TotalSeconds)
    $calls = @(Get-Content $flog -ErrorAction SilentlyContinue | ForEach-Object { ($_ -split ' ')[0] } | Group-Object | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', '
    $me = (Get-FileHash "$objc\bin\objhost.exe").Hash
    $pe = @(Get-ChildItem $target, "$target-zc" -Recurse -File -Include *.exe, *.dll -ErrorAction SilentlyContinue)
    $mine = @($pe | Where-Object { (Get-FileHash $_.FullName).Hash -eq $me }).Count
    $other = @($pe | Where-Object { (Get-FileHash $_.FullName).Hash -ne $me } | ForEach-Object { $_.Name -replace '-[0-9a-f]{16}', '-*' }) -join ', '
    $text = "cargo exit=$code in $secs s; goofi-cc calls: $(if ($calls) { $calls } else { 'none' }); PE files made: $($pe.Count) (objhost by link or copy $mine, other $($pe.Count - $mine)$(if ($other) { ": $other" }))"
    if (Get-Command ObjBuild-Started -ErrorAction SilentlyContinue) { $text += "; $(ObjBuild-Started $t)" }
    $err = Get-Content $log -ErrorAction SilentlyContinue | Where-Object { $_ -cmatch 'refused|REFUSED|error(\[|:)|os error \d+' } | Select-Object -First 1
    if ($err) { $text += "; first error: $(($err -replace '[0-9a-f]{16}', '*').Trim())" }
    $global:LASTEXITCODE = [int]($code -ne 0)
    $text
}

# The user's machine: compile, link in memory, call; the broken variants. This part uses its own
# host and runtime (the c-glue build): objects carry their runtime build's tag, so the objnode
# runtime `$rt` refuses them by that tag before any C name.
function ObjC-Run([string]$when, [string]$hostExe, [string]$rt) {
    Say "==== ${when}: dependencies with C code: goofi-cc (signed host + signed zig) to objects, linked in memory ===="
    if (-not (Test-Path "$objc\bin\goofi-cc.exe")) {
        Say 'objc: no goofi-cc.exe or no zig.exe (see the prepare stage); this part is skipped'
        return
    }
    $h = "$objc\bin\objhost.exe"
    $crt = "$objc\bin\probe_rt.dll"
    Say "objc: signatures: objhost.exe $((Get-AuthenticodeSignature $h).Status), goofi-cc.exe $((Get-AuthenticodeSignature "$objc\bin\goofi-cc.exe").Status), zig.exe $((Get-AuthenticodeSignature $objcZig).Status), the unsigned copy $((Get-AuthenticodeSignature $objcZigUnsigned).Status)"

    # The C kernel: one C file with no header, its Rust side, the node.
    $rlib = "$objc\$when-ckernel-rlib"
    $dir = "$objc\$when-ck"
    Five 'objc: one rustc call: the Rust side to an rlib' { ObjC-Rlib $rlib }
    Five 'objc: one rustc call: the node against the rlib' { ObjNode-Build "$objcSrc\ckernel\ckernel_wrap.rs" 'ck' "$objc\sdk" @('probe_sdk') $dir @('--extern', "ckernel=$rlib\libckernel-local.rlib", '-L', "dependency=$rlib") }
    Five 'objc: goofi-cc: the C kernel to one COFF object' { ObjC-Compile $dir $objcZig }
    Copy-Item "$rlib\libckernel-local.rlib" $dir -Force
    New-Item -ItemType Directory -Force "$dir-noc" | Out-Null
    Get-ChildItem "$dir-noc" -File | Remove-Item -Force
    Copy-Item "$dir\*" "$dir-noc" -Force
    Remove-Item "$dir-noc\ckernel.o" -Force -ErrorAction SilentlyContinue
    Five 'objc: grant none: the C kernel linked in memory' { & $h sys - none $crt $dir }
    Five "objc: BROKEN the C kernel's node without its C object" { & $h sys - none $crt "$dir-noc" }
    Five 'objc: BROKEN goofi-cc with the unsigned zig.exe' { ObjC-Compile "$objc\$when-ck-unsigned" $objcZigUnsigned }
    Five 'objc: BROKEN the unsigned zig.exe started by itself' { ObjC-Launch $objcZigUnsigned @('version') }

    # A bundle whose dependencies are two real -sys crates: zstd-sys and soxr-sys (deps\cbundle).
    $target = "$objc\$when-cb"
    Try-Run 'objc: wrapped cargo, zstd-sys and soxr-sys with goofi-cc' { ObjC-Cargo $target }
    $node = "$target-node"
    if (-not (Test-Path "$node\deps.list")) {
        Say 'objc: the bundle made no node objects; its link lines are skipped'
        return
    }
    $g = 'environment,time,stdio'
    Five "objc: grant ${g}: zstd and soxr linked in memory" { & $h sys - $g $crt $node 0 }
    Five 'objc: the same, test 1 (soxr)' { & $h sys - $g $crt $node 1 }
    Five 'objc: the same, test 3 (a panic in Rust over a C error)' { & $h sys - $g $crt $node 3 }
    Five 'objc: BROKEN grant time,stdio' { & $h sys - 'time,stdio' $crt $node 0 }
    $noc = "$target-node-nozstd"
    New-Item -ItemType Directory -Force $noc | Out-Null
    Get-ChildItem $noc -File | Remove-Item -Force
    Copy-Item "$node\*.o" $noc -Force
    Get-Content "$node\deps.list" | Where-Object { $_ -notmatch 'zstd_sys' } | Set-Content "$noc\deps.list"
    Five "objc: BROKEN the node without zstd-sys's archive" { & $h sys - $g $crt $noc 0 }
}
# ---- r7/F end ----
