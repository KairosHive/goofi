# r9/Q: why C code of a dependency is slower on Windows x64 as zig objects linked in memory than
# as today's DLL that cargo and MSVC build, and what closes the gap. A study, not a gate.
#
# The probe copies .github/sac-probe/objnode, applies objnode.patch to the copy, builds the host
# and the runtime with c-glue, and builds the C bundle (deps/cbundle: zstd-sys and soxr-sys) in
# several forms. `objhost xbench` times the forms in one process, one call of each per round,
# the order rotated each round, against the first form: today's DLL. Every line is a ratio of
# medians to that DLL. A control form is the same DLL with 5 % more work (input n+1 of n = 20):
# a ratio is believed only when the control reads 1.04 to 1.06 in the same run.
#
# Forms:
#   lib        today's form: plain cargo, MSVC cl.exe and link.exe, +crt-static
#   lib2       a copy of the same DLL file (A/A: the ratio must be 1.00)
#   obj-msvc   wrapped cargo, goofi-cc with the machine's cl.exe (OBJHOST_CC_MODE=msvc), in memory
#   obj-auto   wrapped cargo, goofi-cc in its default mode (it takes cl.exe where MSVC is installed)
#   obj-zig    today's object form: wrapped cargo, goofi-cc with zig, linked in memory
#   obj-clangcl  wrapped cargo, goofi-cc with clang-cl (the runner's LLVM; x64 only)
# Earlier runs (48258434283, 48259840362) measured the zig variants, dll-zig and lib-lld.
# -Part names the job: a and b on two x64 machines, arm on Windows on Arm.
param([string]$Part = 'a')

$ErrorActionPreference = 'Continue'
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
    & git apply --whitespace=nowarn "$PSScriptRoot\objnode.patch" 2>&1 | ForEach-Object { Say "    $_" }
    Say "patch: git apply exit=$LASTEXITCODE"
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
    Remove-Item Env:\CARGO_HOME, Env:\CARGO_TARGET_DIR, Env:\RUSTFLAGS, Env:\RUSTC, Env:\RUSTC_WRAPPER, Env:\OBJHOST_WRAP_RT, Env:\OBJHOST_WRAP_SDK, Env:\OBJHOST_WRAP_PM, Env:\OBJHOST_WRAP_NODE, Env:\OBJHOST_WRAP_LOG, Env:\CC, Env:\CXX, Env:\AR, Env:\OBJHOST_CC_ZIG, Env:\OBJHOST_CC_LOG, Env:\OBJHOST_CC_MODE, Env:\CFLAGS, Env:\OBJHOST_CC_WINABI, Env:\OBJHOST_CC_CLANGCL, Env:\ZIG_GLOBAL_CACHE_DIR, Env:\ZIG_LOCAL_CACHE_DIR -ErrorAction SilentlyContinue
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
    $env:OBJHOST_CC_CLANGCL = 'C:\Program Files\LLVM\bin\clang-cl.exe'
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

Prep
Build-Lib 'lib' ''
Copy-Item "$w\lib\release\probe_cbundle.dll" "$w\lib2.dll" -Force
# obj-auto: the front's default (no OBJHOST_CC_MODE), which takes cl.exe where MSVC is installed.
$forms = @('obj-msvc', 'obj-auto', 'obj-zig')
if ($Part -ne 'arm') { $forms += 'obj-clangcl' }
foreach ($f in $forms) {
    switch ($f) {
        'obj-msvc' { Build-Obj $f 'msvc' '' '' }
        'obj-auto' { Build-Obj $f '' '' '' }
        'obj-zig' { Build-Obj $f 'zig' '' '' }
        'obj-clangcl' { Build-Obj $f 'clang-cl' '' '' }
    }
}
# Where the C names of the objects bind (the runtime's lend or a DLL of Windows).
& "$bin\objhost.exe" names "$bin\probe_rt.dll" list 2>&1 | Select-String -Pattern '^(memcpy|memmove|memset|malloc|calloc|free|realloc|__chkstk|___chkstk_ms|__security_cookie|__security_check_cookie|__GSHandlerCheck|__report_rangecheckfailure|__isa_available|fprintf) ' | ForEach-Object { Say "binds: $_" }
Say "names: $(& "$bin\objhost.exe" names "$bin\probe_rt.dll" 2>&1)"
foreach ($f in $forms) {
    if (Test-Path "$w\$f-node") {
        $o = @(Get-ChildItem "$w\$f-node" -File)
        Say "[node $f] $($o.Count) files, $(($o | Measure-Object Length -Sum).Sum) bytes"
    }
}
# The relocations that name zstd's table of block compressors in cl.exe's objects (dumpbin reads).
$dumpbin = (Get-ChildItem 'C:\Program Files\Microsoft Visual Studio' -Recurse -Filter dumpbin.exe -ErrorAction SilentlyContinue | Where-Object { $_.FullName -match 'Hostx64\\x64|Hostarm64\\arm64' } | Select-Object -Last 1)
if ($dumpbin -and (Test-Path "$w\obj-msvc-node")) {
    foreach ($o in Get-ChildItem "$w\obj-msvc-node" -File) {
        $hits = @(& $dumpbin.FullName /nologo /relocations $o.FullName 2>&1 | Select-String -Pattern 'rowBasedBlockCompressors|blockCompressor@' | Select-Object -First 6)
        foreach ($h in $hits) { Say "[reloc $($o.Name)] $(($h.Line -replace '\s+', ' ').Trim())" }
    }
}
Xbench 'zstd 4,20 (control 4,21)' '4,20' '4,21' $forms
Xbench 'zstd one context 8,20 (control 8,21)' '8,20' '8,21' $forms
Xbench 'rust part 7,20 (control 7,21)' '7,20' '7,21' $forms
Xbench 'soxr 5,20 (control 5,21)' '5,20' '5,21' $forms
