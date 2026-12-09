# r9/Q and r10/Q: why C code of a dependency is slower on Windows x64 as zig objects linked in
# memory than as today's DLL that cargo and MSVC build, and which rule of the C front closes the
# gap with the bundled zig alone. A study, not a gate.
#
# The probe copies .github/sac-probe/objnode, applies objnode.patch (the proposed change) and then
# probe.patch (probe tooling: `objhost xbench`, inputs 7 and 8 of the C bundle, the front's probe
# mode `clang`) to the copy, builds the host and the runtime with c-glue, and builds the C bundle
# (deps/cbundle: zstd-sys and soxr-sys) in several forms. `objhost xbench` times the forms in one
# process, one call of each per round, the order rotated each round, against the first form:
# today's DLL. Every line is a ratio of medians to that DLL. A control form is the same DLL with
# 5 % more work (input n+1 of n = 20): a ratio is believed only when the control reads 1.04 to
# 1.06 in the same run.
#
# Forms:
#   lib          today's form: plain cargo, MSVC cl.exe and link.exe, +crt-static
#   lib2         a copy of the same DLL file (A/A: the ratio must be 1.00)
#   dll-clangcl  plain cargo with CC=clang-cl (the runner's LLVM), link.exe: a reference
#   obj-zig      the object form: wrapped cargo, goofi-cc with zig, linked in memory
#   obj-zig-*    the same with one difference in CFLAGS (see the list below)
#   obj-clang    goofi-cc mode `clang`: the runner's clang with zig's arguments and headers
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
    Remove-Item Env:\CARGO_HOME, Env:\CARGO_TARGET_DIR, Env:\RUSTFLAGS, Env:\RUSTC, Env:\RUSTC_WRAPPER, Env:\OBJHOST_WRAP_RT, Env:\OBJHOST_WRAP_SDK, Env:\OBJHOST_WRAP_PM, Env:\OBJHOST_WRAP_NODE, Env:\OBJHOST_WRAP_LOG, Env:\CC, Env:\CXX, Env:\AR, Env:\OBJHOST_CC_ZIG, Env:\OBJHOST_CC_LOG, Env:\OBJHOST_CC_MODE, Env:\CFLAGS, Env:\OBJHOST_CC_WINABI, Env:\OBJHOST_CC_CLANG, Env:\OBJHOST_CC_CLANGRES, Env:\OBJHOST_CC_MIX, Env:\OBJHOST_CC_MIXWITH, Env:\OBJHOST_CC_MIXFLAGS, Env:\ZIG_GLOBAL_CACHE_DIR, Env:\ZIG_LOCAL_CACHE_DIR -ErrorAction SilentlyContinue
}

# The front's environment: the compiler mode, zig's extra flags.
function Front-Env([string]$name, [string]$mode, [string]$cflags, [string]$winabi) {
    $env:CC = "$bin\goofi-cc.exe"
    $env:CXX = "$bin\goofi-c++.exe"
    $env:AR = "$zig lib"
    $env:OBJHOST_CC_ZIG = $zig
    $env:OBJHOST_CC_LOG = "$w\$name.cc.log"
    if ($mode) { $env:OBJHOST_CC_MODE = $mode }
    # cargo's `cc` crate puts CFLAGS after its own flags, for every compiler.
    if ($cflags) { $env:CFLAGS = $cflags }
    if ($winabi) { $env:OBJHOST_CC_WINABI = $winabi }
    $env:OBJHOST_CC_CLANG = $clang
    $env:OBJHOST_CC_CLANGRES = $clangres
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

# Wrapped cargo: objects linked in memory (`$w\$name-node`).
function Build-Obj([string]$name, [string]$mode, [string]$cflags, [string]$winabi) {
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
    Front-Env $name $mode $cflags $winabi
    & cargo build --release --offline --locked --manifest-path "$on\deps\cbundle\Cargo.toml" 2>"$w\$name.log" | Out-Null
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

# Plain cargo and link.exe: a DLL (`$w\$name\release\probe_cbundle.dll`). `$cc`: none (cargo's
# own choice, MSVC), `zig` (goofi-cc in zig mode; the linker takes MinGW's stack probe as MSVC's,
# the same contract, as the runtime's lend does), or a program. `$lld`: rust-lld links in place
# of link.exe (run 48257361236: link.exe 14.29 calls the codeview of zig's soxr.o corrupt, LNK1143).
function Build-Lib([string]$name, [string]$cc, [bool]$lld = $false) {
    $t = Get-Date
    $env:CARGO_HOME = "$w\home"
    $env:CARGO_TARGET_DIR = "$w\$name"
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    if ($lld) { $env:RUSTFLAGS += ' -C linker=rust-lld' }
    if ($cc -eq 'zig') {
        Front-Env $name 'zig' '' ''
        $env:RUSTFLAGS += ' -C link-arg=/alternatename:___chkstk_ms=__chkstk'
    } elseif ($cc) {
        $env:CC = $cc
    }
    & cargo build --release --offline --locked --manifest-path "$on\deps\cbundle\Cargo.toml" 2>"$w\$name.log" | Out-Null
    $code = $LASTEXITCODE
    Clear-Build
    Report-Build $name $code $t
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

# One compile of the C front and of clang-cl as cargo's `cc` crate ran it (its `running:` line),
# again with `-###`: the cc1 line of each, for zstd's double-fast strategy (level 3).
function Cc1([string]$name, [string]$file) {
    $out = Get-ChildItem "$w\$name\release\build" -Recurse -Filter output -File -ErrorAction SilentlyContinue | Where-Object { $_.FullName -match 'zstd-sys' } | Select-Object -First 1
    $line = if ($out) { Get-Content $out.FullName | Where-Object { $_ -match '^running: ' -and $_ -match [regex]::Escape($file) } | Select-Object -First 1 }
    if ($line) {
        $parts = @([regex]::Matches($line, '"((?:[^"\\]|\\.)*)"') | ForEach-Object { $_.Groups[1].Value -replace '\\\\', '\' -replace '\\"', '"' })
    } else {
        # No `running:` line: the flags that the cc crate gives a GNU-like compiler and clang-cl.
        $lib = (Get-ChildItem "$w\home\registry\src" -Directory -Recurse -Filter 'zstd-sys-*' | Select-Object -First 1).FullName + '\zstd\lib'
        $src = "$lib\compress\$file"
        $parts = if ($name -like 'obj-*') { @("$bin\goofi-cc.exe", '-O3', '-ffunction-sections', '-fdata-sections', '-m64', '--target=x86_64-pc-windows-msvc', "-I$lib", "-I$lib\common", '-DZSTD_MULTITHREAD=0', '-o', "$w\cc1.o", '-c', $src) } else { @('C:\Program Files\LLVM\bin\clang-cl.exe', '-nologo', '-MT', '-O2', '-Z7', '-Brepro', '-m64', '--target=x86_64-pc-windows-msvc', "-I$lib", "-I$lib\common", "-Fo$w\cc1.o", '-c', '--', $src) }
        Say "[cc1 $name] no running: line; the flags are the probe's own"
    }
    Say "[cc1 $name] cc crate: $($parts -join ' ')"
    $program = $parts[0]
    $rest = @('-###') + @($parts[1..($parts.Count - 1)])
    Front-Env "$name-cc1" $(if ($name -like 'obj-zig*') { 'zig' } else { '' }) '' ''
    $saved = Get-Location
    if ($out) { Set-Location ($out.Directory.FullName) }
    $text = & $program @rest 2>&1 | ForEach-Object { "$_" }
    Set-Location $saved
    Clear-Build
    $cc1 = $text | Where-Object { $_ -match '-cc1' } | Select-Object -First 1
    Say "[cc1 $name] $cc1"
}

Prep
$clang = 'C:\Program Files\LLVM\bin\clang.exe'
$clangres = if (Test-Path $clang) { "$((& $clang -print-resource-dir).Trim())\include" } else { '' }
Say "clang: $clang resource include $clangres"
Build-Lib 'lib' ''
Copy-Item "$w\lib\release\probe_cbundle.dll" "$w\lib2.dll" -Force
# Run 48288257888: zstd_double_fast.c alone holds the cost (that file by clang 20 for the MSVC
# triple, the rest by zig: 0.970-0.983 and 1.029-1.042 against zig's 1.063-1.096). Here: which
# source path of that file does. Each form changes zstd_double_fast.c alone; the rest is zig.
#   obj-mix-df        the file by clang 20, MSVC triple (zstd's `_MSC_VER` paths)
#   obj-mix-df-gnuc   the same with `__GNUC__` defined (zstd's GNU paths, MSVC headers)
#   obj-mixz-ctl      zig, -DZSTD_NO_INTRINSICS -DDYNAMIC_BMI2=0 (the control of the next one)
#   obj-mixz-noasm    zig, -U__x86_64__ -DZSTD_NO_INTRINSICS (no `ZSTD_selectAddr` asm, no BMI2 dispatch)
#   obj-mixz-nohint   zig, `__builtin_expect` a no-op (zstd's LIKELY/UNLIKELY, off under `_MSC_VER`)
#   obj-mixz-both     zig, the two above together
$forms = @('obj-zig')
Build-Obj 'obj-zig' 'zig' '' ''
$mixes = [ordered]@{
    'obj-mix-df'      = @('clang', '')
    'obj-mix-df-gnuc' = @('clang', '-D__GNUC__=4 -D__GNUC_MINOR__=2 -D__GNUC_PATCHLEVEL__=1')
    'obj-mixz-ctl'    = @('zig', '-DZSTD_NO_INTRINSICS -DDYNAMIC_BMI2=0')
    'obj-mixz-noasm'  = @('zig', '-U__x86_64__ -DZSTD_NO_INTRINSICS')
    'obj-mixz-nohint' = @('zig', '-D__builtin_expect(x,y)=(x)')
    'obj-mixz-both'   = @('zig', '-U__x86_64__ -DZSTD_NO_INTRINSICS -D__builtin_expect(x,y)=(x)')
}
foreach ($f in $mixes.Keys) {
    if ($mixes[$f][0] -eq 'clang' -and -not (Test-Path $clang)) { continue }
    $env:OBJHOST_CC_MIX = 'zstd_double_fast.c'
    $env:OBJHOST_CC_MIXWITH = $mixes[$f][0]
    $env:OBJHOST_CC_MIXFLAGS = $mixes[$f][1]
    Build-Obj $f 'mix' '' ''
    $forms += $f
}
Cc1 'obj-zig' 'zstd_double_fast.c'
if ($Part -ne 'arm' -and (Test-Path $clang)) { Cc1 'dll-clangcl' 'zstd_double_fast.c' }
foreach ($f in $forms) {
    Get-Content "$w\$f.cc.log" -ErrorAction SilentlyContinue | Sort-Object -Unique | ForEach-Object { Say "[cc $f] $_" }
    if (Test-Path "$w\$f-node") {
        $o = @(Get-ChildItem "$w\$f-node" -File)
        Say "[node $f] $($o.Count) files, $(($o | Measure-Object Length -Sum).Sum) bytes"
    }
}
Xbench 'zstd 4,20 (control 4,21)' '4,20' '4,21' $forms
Xbench 'zstd one context 8,20 (control 8,21)' '8,20' '8,21' $forms
Xbench 'rust part 7,20 (control 7,21)' '7,20' '7,21' $forms
Xbench 'soxr 5,20 (control 5,21)' '5,20' '5,21' $forms
