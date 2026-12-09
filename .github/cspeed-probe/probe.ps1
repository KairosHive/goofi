# r11/W: the C code of a node's dependencies on Windows: ONE rule, the bundled zig. The Linux and
# macOS side is probe.sh. A study, not a gate.
#
# The probe copies .github/sac-probe/objnode, applies objnode.patch (the proposed change: the C
# front with one rule) and probe.patch (probe tooling: `objhost xbench`, inputs 7 and 8 of the C
# bundle) to the copy, builds the host and the runtime with c-glue, and builds the C bundle
# (deps/cbundle: zstd-sys and soxr-sys) in several forms. `objhost xbench` times the forms in one
# process, one call of each per round, the order rotated each round, against the first form:
# today's DLL. Every line is a ratio of medians to that DLL. A control form is the same DLL with
# 5 % more work (input n+1 of n = 20): a ratio is believed only when the control reads 1.03 to
# 1.07 in the same run.
#
# Forms:
#   lib             today's form: plain cargo, MSVC cl.exe and link.exe, +crt-static
#   lib2            a copy of the same DLL file (A/A: the ratio must be 1.00)
#   obj-zig         THE RULE: wrapped cargo, goofi-cc (the bundled zig), linked in memory
#   obj-zig-srcfix  the same with line 108 of zstd's bits.h also accepting `_WIN64` (r10/Q)
#   obj-zig-again   the rule once more: are the C archives the same bytes from build to build?
#   obj-zig-nofma   the rule with `-ffp-contract=off` (the bits fixture)
#   obj-zig-g       the rule with `-g` after the front's `-s`: the debug information that zig
#                   adds when the front does not pass `-s` (the load time fixture)
# -Part names the job: a and b on two x64 machines, arm on Windows on Arm.
param([string]$Part = 'a')

$ErrorActionPreference = 'Continue'
# cargo's `cc` crate prints each compile it runs (`running: ...`) to the build script's output.
$env:CC_ENABLE_DEBUG_OUTPUT = '1'
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
$w = "$env:RUNNER_TEMP\cs"
if (-not $env:RUNNER_TEMP) { throw 'RUNNER_TEMP is not set: this script runs on a CI runner' }
$on = "$w\objnode"
$bin = "$w\bin"
$zig = "$w\zigtree\ziglang\zig.exe"

function Say([string]$text) { Write-Output $text }

function Prep {
    New-Item -ItemType Directory -Force $w, $bin, "$w\sdk", "$w\pm", "$w\dl" | Out-Null
    & auditpol.exe /set /subcategory:"Process Creation" /success:enable | Out-Null
    Say "process audit: auditpol exit=$LASTEXITCODE"
    # The command line of each started program in its 4688 event: which call started a linker.
    & reg.exe add 'HKLM\Software\Microsoft\Windows\CurrentVersion\Policies\System\Audit' /v ProcessCreationIncludeCmdLine_Enabled /t REG_DWORD /d 1 /f | Out-Null
    Say "process audit command lines: reg exit=$LASTEXITCODE"
    $cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1)
    Say "machine: $($cpu.Name), $($cpu.NumberOfLogicalProcessors) logical processors; $((Get-CimInstance Win32_OperatingSystem).Caption) $([Environment]::OSVersion.Version)"
    Copy-Item "$root\.github\sac-probe\objnode" $on -Recurse -Force
    Push-Location $on
    foreach ($p in 'objnode.patch', 'probe.patch') {
        & git apply --whitespace=nowarn "$PSScriptRoot\$p" 2>&1 | ForEach-Object { Say "    $_" }
        Say "patch: git apply $p exit=$LASTEXITCODE"
    }
    Pop-Location

    $triple = ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
    $wheels = @{
        'x86_64-pc-windows-msvc'  = @('https://files.pythonhosted.org/packages/c8/6c/2013114fa780f0cf490cdc98bdd5bf7dce706a5dbd86e50ec4132cf7d4b1/ziglang-0.17.1-py3-none-win_amd64.whl', '69c3dfc3aff6a297ec4017aa904782c0e450eb988982d7f675d83edce27526fb')
        'aarch64-pc-windows-msvc' = @('https://files.pythonhosted.org/packages/70/34/a1d775ceaf325b08c3aca909865e057919d0fe1355e2b59081500ef230a1/ziglang-0.17.1-py3-none-win_arm64.whl', '27a8da5f8eaa0e76ebbc7c2594130ed4646c1101ada2ce0aa86fe580c74154b9')
    }
    $url, $want = $wheels[$triple]
    $wheel = "$w\dl\zig.whl"
    $saved = $ProgressPreference
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $wheel
    $ProgressPreference = $saved
    $got = (Get-FileHash -Algorithm SHA256 $wheel).Hash.ToLower()
    if ($got -ne $want) { throw "zig wheel: SHA-256 $got, pinned $want" }
    New-Item -ItemType Directory -Force "$w\zigtree" | Out-Null
    & "$env:SystemRoot\System32\tar.exe" -xf $wheel -C "$w\zigtree"
    Say "zig: $(& $zig version)"

    $t = Get-Date
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:CARGO_TARGET_DIR = "$w\t"
    $env:RUSTC_BOOTSTRAP = '1'
    & cargo build --release --manifest-path "$on\win\Cargo.toml" --features probe_rt/c-glue 2>"$w\build.err" | Out-Null
    $code = $LASTEXITCODE
    Remove-Item Env:\RUSTFLAGS, Env:\CARGO_TARGET_DIR, Env:\RUSTC_BOOTSTRAP
    Say "host and runtime with c-glue: cargo exit=$code in $([math]::Round(((Get-Date) - $t).TotalSeconds)) s"
    if ($code -ne 0) {
        Get-Content "$w\build.err" -Tail 30 | ForEach-Object { Say "    $_" }
        throw 'no host'
    }
    Copy-Item "$w\t\release\objhost.exe", "$w\t\release\probe_rt.dll" $bin -Force
    $sdk = Get-ChildItem "$w\t" -Recurse -Filter 'libprobe_sdk-*.rlib' -File | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    Copy-Item $sdk.FullName "$w\sdk" -Force
    foreach ($n in 'goofi-cc.exe', 'goofi-c++.exe') {
        New-Item -ItemType HardLink -Path "$bin\$n" -Target "$bin\objhost.exe" | Out-Null
    }
    $env:CARGO_HOME = "$w\home"
    & cargo fetch --locked --manifest-path "$on\deps\cbundle\Cargo.toml" 2>&1 | Select-Object -Last 1 | ForEach-Object { Say "fetch: $_" }
    Remove-Item Env:\CARGO_HOME
    $cl = (Get-ChildItem 'C:\Program Files\Microsoft Visual Studio' -Recurse -Filter cl.exe -ErrorAction SilentlyContinue | Where-Object { $_.FullName -match 'Hostx64\\x64|Hostarm64\\arm64' } | Select-Object -First 1)
    if ($cl) { Say "cl.exe: $($cl.FullName) $($cl.VersionInfo.FileVersion)" }
    $clangcl = 'C:\Program Files\LLVM\bin\clang-cl.exe'
    if (Test-Path $clangcl) { Say "clang-cl: $((& $clangcl --version | Select-Object -First 1))" }
}

function Clear-Build {
    Remove-Item Env:\CARGO_HOME, Env:\CARGO_TARGET_DIR, Env:\RUSTFLAGS, Env:\RUSTC, Env:\RUSTC_WRAPPER, Env:\OBJHOST_WRAP_RT, Env:\OBJHOST_WRAP_SDK, Env:\OBJHOST_WRAP_PM, Env:\OBJHOST_WRAP_NODE, Env:\OBJHOST_WRAP_LOG, Env:\CC, Env:\CXX, Env:\AR, Env:\OBJHOST_CC_ZIG, Env:\OBJHOST_CC_LOG, Env:\CFLAGS, Env:\ZIG_GLOBAL_CACHE_DIR, Env:\ZIG_LOCAL_CACHE_DIR -ErrorAction SilentlyContinue
}

# The front's environment for build `$name`; `$cflags`: zig's extra flags.
function Front-Env([string]$name, [string]$cflags) {
    $env:CC = "$bin\goofi-cc.exe"
    $env:CXX = "$bin\goofi-c++.exe"
    $env:AR = "$zig lib"
    $env:OBJHOST_CC_ZIG = $zig
    $env:OBJHOST_CC_LOG = "$w\$name.cc.log"
    # cargo's `cc` crate puts CFLAGS after its own flags, for every compiler.
    if ($cflags) { $env:CFLAGS = $cflags }
    $env:ZIG_GLOBAL_CACHE_DIR = "$w\$name-zc"
    $env:ZIG_LOCAL_CACHE_DIR = "$w\$name-zc"
}

function Report-Build([string]$name, [int]$code, [datetime]$t) {
    $calls = @(Get-Content "$w\$name.cc.log" -ErrorAction SilentlyContinue | ForEach-Object { ($_ -split ' ')[0] } | Group-Object | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', '
    Say "[build $name] cargo exit=$code in $([math]::Round(((Get-Date) - $t).TotalSeconds)) s; goofi-cc calls: $(if ($calls) { $calls } else { 'none' })"
    if ($code -ne 0) {
        Get-Content "$w\$name.log" -ErrorAction SilentlyContinue | Where-Object { $_ -match 'error|refused|warning: (zstd|soxr)' } | Select-Object -First 25 | ForEach-Object { Say "    $_" }
    }
}

# Wrapped cargo: objects linked in memory (`$w\$name-node`). `$bundle`: a directory of deps.
function Build-Obj([string]$name, [string]$cflags, [string]$bundle = 'cbundle') {
    $t = Get-Date
    $env:CARGO_HOME = "$w\home"
    $env:CARGO_TARGET_DIR = "$w\$name"
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:RUSTC = "$((& rustc --print sysroot).Trim())\bin\rustc.exe"
    $env:RUSTC_WRAPPER = "$bin\objhost.exe"
    $env:OBJHOST_WRAP_RT = "$bin\probe_rt.dll"
    $env:OBJHOST_WRAP_SDK = (Get-ChildItem "$w\sdk" -Filter 'libprobe_sdk-*.rlib' | Select-Object -First 1).FullName
    $env:OBJHOST_WRAP_PM = "$w\pm"
    $env:OBJHOST_WRAP_NODE = "$w\$name-node"
    $env:OBJHOST_WRAP_LOG = "$w\$name.wrap.log"
    Front-Env $name $cflags
    & cargo build --release --offline --locked --manifest-path "$on\deps\$bundle\Cargo.toml" 2>"$w\$name.log" | Out-Null
    $code = $LASTEXITCODE
    Clear-Build
    Report-Build $name $code $t
    $pe = @(Get-ChildItem "$w\$name", "$w\$name-zc", "$w\$name-node" -Recurse -File -Include *.exe, *.dll -ErrorAction SilentlyContinue)
    $me = (Get-FileHash "$bin\objhost.exe").Hash
    $other = @($pe | Where-Object { (Get-FileHash $_.FullName).Hash -ne $me } | ForEach-Object { $_.Name })
    Say "[build $name] PE files made: $($pe.Count) (objhost by link or copy $($pe.Count - $other.Count), other $($other.Count)$(if ($other) { ': ' + ($other -join ', ') })); $(Started $t)"
}

# The programs started since `$since`, by the process audit events (4688) that Prep turned on.
function Started([datetime]$since) {
    Start-Sleep -Seconds 2
    $found = @(Get-WinEvent -FilterHashtable @{ LogName = 'Security'; Id = 4688; StartTime = $since } -ErrorAction SilentlyContinue)
    if (-not $found.Count) { return 'programs started: no 4688 event' }
    $linker = '^(link|lld-link|rust-lld|ld|ld\.lld)\.exe$'
    $names = @()
    $links = @()
    foreach ($e in $found) {
        $data = @{}
        foreach ($d in ([xml]$e.ToXml()).Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
        $leaf = Split-Path -Leaf ([string]$data['NewProcessName'])
        $names += $leaf
        if ($leaf -match $linker) {
            $cmd = ([string]$data['CommandLine']) -replace '\s+', ' '
            if ($cmd.Length -gt 300) { $cmd = $cmd.Substring(0, 300) + ' ...' }
            $links += "$leaf from $(Split-Path -Leaf ([string]$data['ParentProcessName'])): $cmd"
        }
    }
    $groups = $names | Group-Object | Sort-Object Count -Descending | ForEach-Object { "$($_.Name) $($_.Count)" }
    "programs started: $($groups -join ', '); a linker $($links.Count)$(if ($links) { ' (' + ($links -join ' | ') + ')' })"
}

# Plain cargo, cl.exe and link.exe: a DLL (`$w\$name\release\probe_cbundle.dll`).
function Build-Lib([string]$name) {
    $t = Get-Date
    $env:CARGO_HOME = "$w\home"
    $env:CARGO_TARGET_DIR = "$w\$name"
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    & cargo build --release --offline --locked --manifest-path "$on\deps\cbundle\Cargo.toml" 2>"$w\$name.log" | Out-Null
    $code = $LASTEXITCODE
    Clear-Build
    Report-Build $name $code $t
}

# The C archives of a build: size and SHA-256.
function Archives([string]$name) {
    @(Get-ChildItem "$w\$name\release\build" -Recurse -File -Include zstd.lib, soxr.lib, libzstd.a, libsoxr.a -ErrorAction SilentlyContinue | Sort-Object Name |
        ForEach-Object { "$($_.Name) $($_.Length) bytes sha256 $((Get-FileHash $_.FullName).Hash.ToLower())" }) -join '; '
}

function Xbench([string]$row, [string]$in, [string]$control, [string[]]$forms) {
    $list = @("lib=lib:$w\lib\release\probe_cbundle.dll", "control=lib:$w\lib\release\probe_cbundle.dll@$control", "lib2=lib:$w\lib2.dll")
    foreach ($f in $forms) {
        if ($f -like 'obj*') {
            if (Test-Path "$w\$f-node\deps.list") { $list += "$f=obj:$w\$f-node" }
        } elseif (Test-Path "$w\$f\release\probe_cbundle.dll") {
            $list += "$f=lib:$w\$f\release\probe_cbundle.dll"
        }
    }
    foreach ($i in 1..5) {
        $out = & "$bin\objhost.exe" xbench - 'environment,time,stdio' "$bin\probe_rt.dll" $in 11 @list 2>&1
        Say "[xbench $row run $i] exit=$LASTEXITCODE :: $out"
    }
}

# Five runs of `$body`: each distinct answer with its count.
function Five([string]$label, [scriptblock]$body) {
    $answers = foreach ($n in 1..5) {
        $global:LASTEXITCODE = $null
        try {
            $text = (& $body 2>&1 | Out-String).Trim() -replace '\s*\r?\n\s*', ' '
            "exit=$LASTEXITCODE :: $text"
        } catch {
            "REFUSED :: $($_.Exception.Message)"
        }
    }
    $answers | Group-Object | ForEach-Object { Say "[$label] x$($_.Count) $($_.Name)" }
}

Prep
$triple = ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
$h = "$bin\objhost.exe"
$rt = "$bin\probe_rt.dll"
$grant = 'environment,time,stdio'
Build-Lib 'lib'
Copy-Item "$w\lib\release\probe_cbundle.dll" "$w\lib2.dll" -Force
$forms = @('obj-zig')
Build-Obj 'obj-zig' ''
# Run 48295710227: zstd bits.h takes `__builtin_ctzll` only with `__LP64__`, which no Windows
# compiler defines. The form obj-zig-srcfix has the exact source edit, bits.h line 108 also
# accepting `_WIN64`. The registry copy is changed after the other forms are built and is put back
# after this one.
$bits = Get-ChildItem "$w\home\registry\src" -Recurse -Filter bits.h -File | Where-Object { $_.FullName -match 'zstd-sys-[^\\]+\\zstd\\lib\\common\\bits\.h$' } | Select-Object -First 1
$old = '#elif defined(__GNUC__) && (__GNUC__ >= 4) && defined(__LP64__)'
$new = '#elif defined(__GNUC__) && (__GNUC__ >= 4) && (defined(__LP64__) || defined(_WIN64))'
if ($bits) {
    $orig = [IO.File]::ReadAllBytes($bits.FullName)
    $lines = [IO.File]::ReadAllLines($bits.FullName)
    $hits = @(0..($lines.Count - 1) | Where-Object { $lines[$_] -eq $old })
    Say "[srcfix] $($bits.FullName): lines equal to the old condition: $(($hits | ForEach-Object { $_ + 1 }) -join ', ')"
    if ($hits.Count -eq 1 -and $hits[0] -eq 107) {
        $text = [Text.Encoding]::GetEncoding(28591).GetString($orig)
        $edited = $text.Replace($old, $new)
        [IO.File]::WriteAllBytes($bits.FullName, [Text.Encoding]::GetEncoding(28591).GetBytes($edited))
        Say "[srcfix] bits.h sha256 before $((Get-FileHash -InputStream ([IO.MemoryStream]::new($orig))).Hash) after $((Get-FileHash $bits.FullName).Hash); line 108 now: $(([IO.File]::ReadAllLines($bits.FullName))[107])"
        Build-Obj 'obj-zig-srcfix' ''
        [IO.File]::WriteAllBytes($bits.FullName, $orig)
        Say "[srcfix] bits.h put back: sha256 $((Get-FileHash $bits.FullName).Hash)"
        $forms += 'obj-zig-srcfix'
    } else { Say "[srcfix] FAILED: the old condition is not on line 108 alone" }
} else { Say "[srcfix] FAILED: no zstd bits.h in the registry copy" }
Build-Obj 'obj-zig-g' '-g'
foreach ($f in $forms + 'obj-zig-g') {
    if (Test-Path "$w\$f-node\deps.list") {
        $o = @(Get-ChildItem "$w\$f-node" -File)
        $deps = (Get-Content "$w\$f-node\deps.list" | Where-Object { $_ } | ForEach-Object { (Get-Item $_).Length } | Measure-Object -Sum).Sum
        Say "[node $f] $($o.Count) files, $(($o | Measure-Object Length -Sum).Sum) bytes in the node directory, $deps bytes of rlibs"
    }
}
Say "[archives obj-zig] $(Archives 'obj-zig')"
# A second build with the whole tree: are the archives the same bytes from build to build?
Build-Obj 'obj-zig-again' ''
Say "[archives obj-zig-again] $(Archives 'obj-zig-again')"

# The front gives zig one target for each triple and oldest-OS flag; a triple with no header set
# is refused. zig is a cross compiler: the same lines on every runner.
Say '==== the targets ===='
Front-Env 'targets' ''
$n = 0
foreach ($a in '--target=x86_64-unknown-linux-gnu', '--target=aarch64-unknown-linux-gnu', '--target=x86_64-pc-windows-msvc', '--target=aarch64-pc-windows-msvc',
    '--target=arm64-apple-macosx -mmacosx-version-min=11.0', '--target=arm64-apple-macosx12.3 -mmacosx-version-min=11.0', '--target=arm64-apple-macosx',
    '--target=x86_64-apple-macosx10.12', '--target=aarch64-apple-darwin', '--target=aarch64-apple-darwin23', '--target=x86_64-unknown-linux-musl',
    '--target=arm64-apple-macosx -mmacosx-version-min=eleven') {
    $n++
    Set-Content "$w\target$n.c" "int target$n(int x) { return x + $n; }"
    $argv = $a -split ' '
    $line = & "$bin\goofi-cc.exe" @argv -O2 -c "$w\target$n.c" -o "$w\target.o" -v 2>&1 | ForEach-Object { "$_" } | Where-Object { $_ -match '-cc1|goofi cc' } | Select-Object -First 1
    if ("$line" -match '-triple\W+([\w.\-]+)') { $line = "zig compiles for $($Matches[1])" }
    Say "[target $a] $line"
}
Clear-Build

# The study bundles with the one rule: they build and answer.
Say '==== the study bundles with the one rule ===='
$node = "$w\obj-zig-node"
foreach ($t in 0, 1, 3) {
    Five "cbundle: grant $grant, test $t" { & $h sys - $grant $rt $node $t }
}
Five 'cbundle: BROKEN grant time,stdio' { & $h sys - 'time,stdio' $rt $node 0 }
$env:OBJHOST_CC_ZIG = $zig
Five 'goofi-cc: BROKEN asked to link' { & "$bin\goofi-cc.exe" -o "$w\linked.exe" "$on\deps\ckernel\ckernel.c" }
Five 'goofi-cc: BROKEN a target with no header set' { & "$bin\goofi-cc.exe" '--target=riscv64gc-unknown-linux-gnu' -c "$on\deps\ckernel\ckernel.c" -o "$w\riscv.o" }
Clear-Build
# The C kernel: one C file with no header (one goofi-cc call), its Rust side (an rlib), the node.
$ck = "$w\ck"
$ckr = "$w\ck-rlib"
New-Item -ItemType Directory -Force $ck, $ckr | Out-Null
$tag = & $h tag $rt
$ckSrc = "$on\deps\ckernel" -replace '\\', '/'
$text = (Get-Content -Raw "$on\deps\ckernel\ckernel_wrap.rs").Replace('probe_rt_tag_BUILD', $tag) -replace '#\[path = "(?![A-Za-z]:|/)', "#[path = `"$ckSrc/"
Set-Content "$w\ck.wrap.rs" $text
& rustc --edition 2021 --crate-name ckernel --crate-type rlib --emit=link -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C embed-bitcode=no -C extra-filename=-local -C target-feature=+crt-static --out-dir $ckr "$on\deps\ckernel\lib.rs"
Say "ckernel: one rustc call, the Rust side to an rlib: exit=$LASTEXITCODE"
$sdkFile = (Get-ChildItem "$w\sdk" -Filter 'libprobe_sdk-*.rlib' | Select-Object -First 1).FullName
& rustc --edition 2021 --crate-name ck --crate-type cdylib --emit=obj -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C target-feature=+crt-static --extern "probe_sdk=$sdkFile" -L "dependency=$w\sdk" --extern "ckernel=$ckr\libckernel-local.rlib" -L "dependency=$ckr" --out-dir $ck "$w\ck.wrap.rs"
Say "ckernel: one rustc call, the node against the rlib: exit=$LASTEXITCODE"
Front-Env 'ck' ''
Five 'ckernel: goofi-cc, the C kernel to one object' { & "$bin\goofi-cc.exe" "--target=$triple" -O2 -c "$on\deps\ckernel\ckernel.c" -o "$ck\ckernel.o" }
Clear-Build
Copy-Item "$ckr\libckernel-local.rlib" $ck -Force
Five 'ckernel: grant none, the C kernel linked in memory' { & $h sys - none $rt $ck }
New-Item -ItemType Directory -Force "$ck-noc" | Out-Null
Copy-Item "$ck\*" "$ck-noc" -Force
Remove-Item "$ck-noc\ckernel.o" -Force -ErrorAction SilentlyContinue
Five 'ckernel: BROKEN the node without its C object' { & $h sys - none $rt "$ck-noc" }
# The bundle with a build script (crossbeam-utils), built with the front in its environment.
$env:CARGO_HOME = "$w\home"
& cargo fetch --locked --manifest-path "$on\deps\scriptbundle\Cargo.toml" 2>&1 | Select-Object -Last 1 | ForEach-Object { Say "fetch scriptbundle: $_" }
Remove-Item Env:\CARGO_HOME
Build-Obj 'script' '' 'scriptbundle'
Five 'scriptbundle: the node' { & $h obj $rt "$w\script-node" }

# The bits: the objects of zig against the DLL of MSVC.
Say '==== the answers: zig objects against the DLL of MSVC ===='
$lib = "$w\lib\release\probe_cbundle.dll"
Five 'ccompare: test 6 (the whole soxr output)' { & $h ccompare - $grant $rt $node $lib 6 }
Five 'ccompare: test 0 (zstd: integers)' { & $h ccompare - $grant $rt $node $lib 0 }
Five 'ccompare: test 6 with bound 0 (ROUNDING then reads DIFFERENT)' { & $h ccompare - $grant $rt $node $lib 6 0 }
# Run 48305421595, Linux on Arm: with no contraction of a multiply and an add to one fused
# operation in both compilers (`-ffp-contract=off`), every bit agrees. Here: the objects of zig
# with no contraction against the DLL of MSVC as it is.
Build-Obj 'obj-zig-nofma' '-ffp-contract=off'
Five 'ccompare: test 6, the objects with -ffp-contract=off against the DLL as it is, bound 0' { & $h ccompare - $grant $rt "$w\obj-zig-nofma-node" $lib 6 0 }

# The load time: the rule (`-s`) against the same with debug information.
Say '==== the load time ===='
foreach ($f in 'obj-zig', 'obj-zig-g') {
    foreach ($i in 1..5) {
        $out = (& $h loadtime - $grant $rt "$w\$f-node" 0 2>&1 | Out-String).Trim() -replace '\s*\r?\n\s*', ' '
        Say "[loadtime $f run $i] $($out -replace '^(LOADTIME [0-9.]+ ms) :: .*(read [0-9.]+),.* :: (asks .*)$', '$1, $2 :: $3')"
    }
}

# The cut tree: the part of zig that the C front needs for Windows, at the same path. The C
# archives must be the same bytes as from the whole tree, and the node must answer.
Say '==== the cut tree ===='
function Tree-Size([string]$dir) {
    $f = @(Get-ChildItem $dir -Recurse -File)
    "$(($f | Measure-Object Length -Sum).Sum) bytes, $($f.Count) files"
}
$gitbash = 'C:\Program Files\Git\bin\bash.exe'
if (Test-Path $gitbash) {
    Move-Item "$w\zigtree\ziglang" "$w\zigtree\whole"
    & $gitbash ("$PSScriptRoot\cut.sh" -replace '\\', '/') ("$w\zigtree\whole" -replace '\\', '/') ("$w\zigtree\ziglang" -replace '\\', '/') windows 2>&1 | ForEach-Object { Say "    $_" }
    Say "cut.sh: exit=$LASTEXITCODE"
    Say "cut tree (windows): $(Tree-Size "$w\zigtree\ziglang"); the whole tree: $(Tree-Size "$w\zigtree\whole")"
    Build-Obj 'obj-zig-cut' ''
    Say "[archives obj-zig-cut] $(Archives 'obj-zig-cut')"
    foreach ($t in 0, 1) {
        Five "cut tree: cbundle, test $t" { & $h sys - $grant $rt "$w\obj-zig-cut-node" $t }
    }
    Front-Env 'ckcut' ''
    Five 'cut tree: goofi-cc, the C kernel to one object' { & "$bin\goofi-cc.exe" "--target=$triple" -O2 -c "$on\deps\ckernel\ckernel.c" -o "$w\ckcut.o" }
    Say "cut tree: the C kernel object: sha256 $((Get-FileHash "$w\ckcut.o").Hash.ToLower()), from the whole tree $((Get-FileHash "$ck\ckernel.o").Hash.ToLower())"
    Set-Content "$w\cxx.cpp" "#include <vector>`n#include <string>`nint cxx(const std::vector<std::string>& v) { return (int)v.size(); }"
    Five 'cut tree: goofi-c++, a C++ file with the standard library headers' { & "$bin\goofi-c++.exe" "--target=$triple" -O2 -c "$w\cxx.cpp" -o "$w\cxx.o" }
    Clear-Build
    Remove-Item "$w\zigtree\ziglang" -Recurse -Force
    Move-Item "$w\zigtree\whole" "$w\zigtree\ziglang"
} else { Say "cut tree: skipped (no $gitbash)" }

Say '==== the rows ===='
Xbench 'zstd 4,20 (control 4,21)' '4,20' '4,21' $forms
Xbench 'zstd one context 8,20 (control 8,21)' '8,20' '8,21' $forms
Xbench 'soxr 5,20 (control 5,21)' '5,20' '5,21' $forms
Xbench 'rust part 7,20 (control 7,21)' '7,20' '7,21' $forms
Say 'probe: done'
