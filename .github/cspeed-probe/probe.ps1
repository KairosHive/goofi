# r17/C: the C code of a node's dependencies from an INDEX of the system compiler's objects, on
# Windows. The Linux and macOS side is probe.sh. A study, not a gate.
#
# The probe copies .github/sac-probe/objnode, applies objnode.patch (the proposed change: the C
# front that answers a compile call from an index, the loader and runtime parts that the objects
# of gcc and cl.exe need, `objhost xbench`, five more C libraries in the C bundle) to the copy,
# builds the host and the runtime with c-glue, and builds the C bundle (deps/cbundle: zstd, soxr,
# libdeflate, lz4, bzip2, oniguruma, zlib) in several forms. `objhost xbench` times the forms in one
# process, one call of each per round, the order rotated each round, against the first form:
# today's DLL. A control form is the same DLL with 5 % more work (input n+1 of n = 20): a ratio is
# believed only when the control reads 1.04 to 1.06 in the same run. lib2 is a copy of the DLL
# file (A/A: 1.00).
#
# Forms:
#   lib          today's form: plain cargo, MSVC cl.exe and link.exe, +crt-static
#   lib2         a copy of the same DLL file
#   lib-link2    today's form, linked a second way by link.exe (rustc's `-C link-dead-code`: no
#                section is dropped): the same C objects at other places in the DLL. It shows
#                how much the place of the same code alone moves a row on this machine.
#   record       THE RELEASE: wrapped cargo, goofi-cc with OBJHOST_CC_RECORD: each compile call
#                goes to cl.exe, and its answer goes into the index
#   obj-index    THE USER'S PC: wrapped cargo in another directory, a copy of the registry at
#                another path, goofi-cc with the index alone; a miss is refused; the process
#                audit counts the compilers and linkers that start (0). Linked in memory.
#   obj-zig      the rule of round 11 for contrast: goofi-cc with no index, the bundled zig
#   obj-zig-cpu  obj-zig with `-mcpu=native`: a setting of zig, the processor of this machine
#   *-5, *-4, *-2  the same form with five of the seven libraries (no oniguruma, no zlib), with
#                four (no bzip2 also), or two (zstd and soxr): on Windows the node of seven asks
#                names with no class
#   obj-mixed    the index without its soxr-sys package, a miss goes to zig: soxr from zig (the
#                MinGW ABI) and the other libraries from cl.exe (the MSVC ABI) in one node
#   miss-*       what answers a call that the index does not hold (CFLAGS=-DGOOFI_PROBE=1 makes
#                every compile call one): refuse, system, zig (a second build)
# -Part names the job: a and b on two x64 machines, arm on Windows on Arm.
param([string]$Part = 'a')

$ErrorActionPreference = 'Continue'
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
if (-not $env:RUNNER_TEMP) { throw 'RUNNER_TEMP is not set: this script runs on a CI runner' }
$w = "$env:RUNNER_TEMP\cs"
$on = "$w\objnode"
$bin = "$w\bin"
$zig = "$w\zigtree\ziglang\zig.exe"
$grant = 'environment,time,stdio'

function Say([string]$text) { Write-Output ($text -replace [regex]::Escape($w), '<work>') }

function Prep {
    New-Item -ItemType Directory -Force $w, $bin, "$w\sdk", "$w\pm", "$w\dl" | Out-Null
    & auditpol.exe /set /subcategory:"Process Creation" /success:enable | Out-Null
    Say "process audit: auditpol exit=$LASTEXITCODE"
    $cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1)
    Say "machine: $($cpu.Name), $($cpu.NumberOfLogicalProcessors) logical processors; $((Get-CimInstance Win32_OperatingSystem).Caption) $([Environment]::OSVersion.Version)"
    Copy-Item "$root\.github\sac-probe\objnode" $on -Recurse -Force
    Push-Location $on
    & git apply --whitespace=nowarn "$PSScriptRoot\objnode.patch" 2>&1 | ForEach-Object { Say "    $_" }
    Say "patch: git apply objnode.patch exit=$LASTEXITCODE"
    Pop-Location

    $script:triple = ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
    $script:sysroot = (& rustc --print sysroot).Trim()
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
    foreach ($n in 'goofi-cc.exe', 'goofi-c++.exe', 'goofi-ar.exe') {
        New-Item -ItemType HardLink -Path "$bin\$n" -Target "$bin\objhost.exe" | Out-Null
    }
    $env:CARGO_HOME = "$w\home"
    & cargo fetch --locked --manifest-path "$on\deps\cbundle\Cargo.toml" 2>&1 | Select-Object -Last 1 | ForEach-Object { Say "fetch: $_" }
    Remove-Item Env:\CARGO_HOME
    Say "rustc: $(& rustc -V); host $triple"
}

$buildVars = 'CARGO_HOME', 'CARGO_TARGET_DIR', 'RUSTFLAGS', 'RUSTC', 'RUSTC_WRAPPER', 'OBJHOST_WRAP_RT', 'OBJHOST_WRAP_SDK', 'OBJHOST_WRAP_PM', 'OBJHOST_WRAP_NODE', 'OBJHOST_WRAP_LOG', 'CC', 'CXX', 'AR',
    'OBJHOST_CC_ZIG', 'OBJHOST_CC_LOG', 'OBJHOST_CC_INDEX', 'OBJHOST_CC_RECORD', 'OBJHOST_CC_MISS', 'OBJHOST_CC_RETRY', 'CFLAGS', 'ZIG_GLOBAL_CACHE_DIR', 'ZIG_LOCAL_CACHE_DIR',
    'OUT_DIR', 'CARGO_MANIFEST_DIR', 'CARGO_PKG_NAME', 'CARGO_PKG_VERSION', 'CL'

function Clear-Build {
    foreach ($v in $buildVars) { Remove-Item "Env:\$v" -ErrorAction SilentlyContinue }
}

function Report-Build([string]$name, [int]$code, [datetime]$t) {
    $calls = @(Get-Content "$w\$name.cc.log" -ErrorAction SilentlyContinue | ForEach-Object { ($_ -split ' ')[0] } | Group-Object | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', '
    Say "[build $name] cargo exit=$code in $([math]::Round(((Get-Date) - $t).TotalSeconds)) s; goofi-cc calls: $(if ($calls) { $calls } else { 'none' })"
}

# The programs started since `$since`, by the process audit events (4688) that Prep turned on:
# each name with its count, and the count of C compilers and linkers among them.
function Started([datetime]$since) {
    Start-Sleep -Seconds 2
    $found = @(Get-WinEvent -FilterHashtable @{ LogName = 'Security'; Id = 4688; StartTime = $since } -ErrorAction SilentlyContinue)
    if (-not $found.Count) { return 'programs started: no 4688 event' }
    $names = @()
    foreach ($e in $found) {
        $data = @{}
        foreach ($d in ([xml]$e.ToXml()).Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
        $names += Split-Path -Leaf ([string]$data['NewProcessName'])
    }
    $tools = @($names | Where-Object { $_ -match '^(cl|clang|clang-cl|zig|gcc|cc|link|lld-link|rust-lld|lib|llvm-lib|ar|llvm-ar)\.exe$' })
    $groups = $names | Group-Object | Sort-Object Count -Descending | ForEach-Object { "$($_.Name) $($_.Count)" }
    "programs started: $($groups -join ', '); C compilers, linkers and archivers among them: $($tools.Count)$(if ($tools) { ' (' + (($tools | Group-Object | ForEach-Object { "$($_.Name) $($_.Count)" }) -join ', ') + ')' })"
}

# Wrapped cargo with goofi-cc, goofi-c++ and goofi-ar: nothing links, the node's objects go to
# `$w\$name-node`. `$vars`: more variables of the build. `$path`: the PATH of the build.
# `$features`: `more` is the seven libraries, `more3` is five (no oniguruma, no zlib), `more2`
# is four (no bzip2 also), `-` is two.
function Wrapped([string]$name, [string]$cargoHome, [hashtable]$vars, [string]$path = '', [switch]$Keep, [string]$features = 'more') {
    $t = Get-Date
    # -Keep: a build after another in the same directory.
    if (-not $Keep) {
        Remove-Item "$w\$name", "$w\$name-node" -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item "$w\$name.cc.log*" -Force -ErrorAction SilentlyContinue
    }
    $env:CARGO_HOME = $cargoHome
    $env:CARGO_TARGET_DIR = "$w\$name"
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:RUSTC = "$sysroot\bin\rustc.exe"
    $env:RUSTC_WRAPPER = "$bin\objhost.exe"
    $env:OBJHOST_WRAP_RT = "$bin\probe_rt.dll"
    $env:OBJHOST_WRAP_SDK = (Get-ChildItem "$w\sdk" -Filter 'libprobe_sdk-*.rlib' | Select-Object -First 1).FullName
    $env:OBJHOST_WRAP_PM = "$w\pm"
    $env:OBJHOST_WRAP_NODE = "$w\$name-node"
    $env:OBJHOST_WRAP_LOG = "$w\$name.wrap.log"
    $env:CC = "$bin\goofi-cc.exe"
    $env:CXX = "$bin\goofi-c++.exe"
    $env:AR = "$bin\goofi-ar.exe"
    $env:OBJHOST_CC_LOG = "$w\$name.cc.log"
    foreach ($k in $vars.Keys) { Set-Item "Env:\$k" $vars[$k] }
    $old = $env:PATH
    if ($path) { $env:PATH = $path }
    $with = if ($features -eq '-') { @() } else { @('--features', $features) }
    & "$sysroot\bin\cargo.exe" build --release --offline --locked @with --keep-going --manifest-path "$on\deps\cbundle\Cargo.toml" 2>"$w\$name.log" | Out-Null
    $code = $LASTEXITCODE
    $env:PATH = $old
    Clear-Build
    Report-Build $name $code $t
    Say "[build $name] $(Started $t)"
}

# Plain cargo, cl.exe and link.exe: a DLL (`$w\$name\release\probe_cbundle.dll`).
function Build-Lib([string]$name, [string]$more = '') {
    $t = Get-Date
    $env:CARGO_HOME = "$w\home"
    $env:CARGO_TARGET_DIR = "$w\$name"
    $env:RUSTFLAGS = "-C target-feature=+crt-static $more".Trim()
    & cargo build --release --offline --locked --features more --manifest-path "$on\deps\cbundle\Cargo.toml" 2>"$w\$name.log" | Out-Null
    $code = $LASTEXITCODE
    Clear-Build
    Report-Build $name $code $t
}

# What the front said about the calls it refused: the first lines of its log, each once.
# (Windows PowerShell breaks a long line of cargo's error stream, so the log is the source.)
function Refusal([string]$name, [int]$count = 3) {
    Get-Content "$w\$name.cc.log" -ErrorAction SilentlyContinue | ForEach-Object { if ($_ -match '^miss \S+ (\S+) (.*?) :: (.*)$') { "$($Matches[1]) ($($Matches[2])): $($Matches[3])" } } |
        Select-Object -Unique | Select-Object -First $count | ForEach-Object { Say "    goofi cc: the index of this release does not hold this call of $_" }
}

# `$needs`: how many of the libraries the row's test needs (2: zstd and soxr; 4: with libdeflate
# and lz4; 5: with bzip2; 6: all). A node with fewer libraries has no answer for the row and is
# not in it.
function Xbench([string]$row, [string]$in, [string]$control, [int]$needs) {
    $list = @("lib=lib:$w\lib\release\probe_cbundle.dll", "control=lib:$w\lib\release\probe_cbundle.dll@$control", "lib2=lib:$w\lib2.dll")
    if (Test-Path "$w\lib-link2\release\probe_cbundle.dll") { $list += "lib-link2=lib:$w\lib-link2\release\probe_cbundle.dll" }
    $forms = @(@('obj-index', "$w\away\obj-index-node", 6), @('obj-zig', "$w\obj-zig-node", 6), @('obj-mixed', "$w\away\obj-mixed-node", 6),
        @('obj-index-4', "$w\away\obj-index-4-node", 4), @('obj-zig-4', "$w\obj-zig-4-node", 4), @('obj-zig-cpu-4', "$w\obj-zig-cpu-4-node", 4), @('obj-mixed-4', "$w\away\obj-mixed-4-node", 4))
    # The node of two libraries is a row only when the node of four does not load.
    if (-not $script:four) { $forms += , @('obj-index-2', "$w\away\obj-index-2-node", 2) }
    # The nodes of five libraries (with bzip2) are forms of the row of bzip2 only.
    if ($needs -eq 5) { $forms += @(@('obj-index-5', "$w\away\obj-index-5-node", 5), @('obj-zig-5', "$w\obj-zig-5-node", 5)) }
    foreach ($f in $forms) {
        if ($f[2] -ge $needs -and (Test-Path "$($f[1])\deps.list")) { $list += "$($f[0])=obj:$($f[1])" }
    }
    foreach ($i in 1..5) {
        $out = & "$bin\objhost.exe" xbench - $grant "$bin\probe_rt.dll" $in 21 @list 2>&1
        Say "[xbench $row run $i] exit=$LASTEXITCODE :: $out"
    }
}

# Every outside name of a node that is not pure, with the chain to it (a refusal shows three).
function Asks([string]$label, [string]$dir) {
    Say "[$label] the names that are not pure, each with its chain:"
    & $h asks $dir 2>&1 | ForEach-Object { Say "    $_" }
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
$h = "$bin\objhost.exe"
$rt = "$bin\probe_rt.dll"
# The PATH of the user's PC: Windows alone (the toolchain's cargo and rustc are named by path).
$nocpath = "$env:SystemRoot\System32;$env:SystemRoot"
Build-Lib 'lib'
Copy-Item "$w\lib\release\probe_cbundle.dll" "$w\lib2.dll" -Force
Build-Lib 'lib-link2' '-C link-dead-code'

Say '==== the release: record with the system compiler ===='
Wrapped 'record' "$w\home" @{ OBJHOST_CC_INDEX = "$w\index"; OBJHOST_CC_RECORD = '1' }
if (-not (Test-Path "$w\record-node\deps.list")) {
    Get-Content "$w\record.log" -Tail 30 | ForEach-Object { Say "    $_" }
    Refusal 'record' 10
}
$ix = "$w\index\$triple"
Say "[index] compiler: $((Get-Content "$ix\compiler" -ErrorAction SilentlyContinue) -join ' :: ')"
Say "[index] $(@(Get-ChildItem "$ix\calls" -File -ErrorAction SilentlyContinue).Count) calls, $(@(Get-ChildItem "$ix\answers" -File -ErrorAction SilentlyContinue).Count) answers, $((Get-ChildItem "$ix\packages" -File -ErrorAction SilentlyContinue | ForEach-Object Name) -join ' ')"
$files = @(Get-ChildItem "$w\index" -Recurse -File -ErrorAction SilentlyContinue)
& "$env:SystemRoot\System32\tar.exe" -czf "$w\index.tar.gz" -C $w index
Say "[index] $($files.Count) files, $(($files | Measure-Object Length -Sum).Sum) bytes; as tar.gz $((Get-Item "$w\index.tar.gz").Length) bytes"
# One line per package: its recorded calls and the bytes of the files they wrote.
Get-Content "$w\record.cc.log" -ErrorAction SilentlyContinue | Where-Object { $_ -match '^record \S+ (\S+) .* (\d+) bytes$' } | ForEach-Object { [pscustomobject]@{ Package = $Matches[1]; Bytes = [long]$Matches[2] } } |
    Group-Object Package | Sort-Object Name | ForEach-Object { Say "[index] $($_.Name): $($_.Count) calls recorded, $(($_.Group | Measure-Object Bytes -Sum).Sum) bytes of output" }
$unportable = @(Get-Content "$w\record.cc.log" -ErrorAction SilentlyContinue | Where-Object { $_ -match '^unportable ' })
Say "[index] calls with no portable answer: $($unportable.Count)"
$unportable | Select-Object -First 5 | ForEach-Object { Say "    $_" }

Say '==== the user: the index alone, in another place, with no compiler ===='
New-Item -ItemType Directory -Force "$w\away" | Out-Null
Copy-Item "$w\home" "$w\away\home" -Recurse -Force
Copy-Item "$w\index" "$w\away\index" -Recurse -Force
Get-ChildItem "$w\away\index" -Recurse -File | ForEach-Object { $_.IsReadOnly = $true }
Wrapped 'away\obj-index' "$w\away\home" @{ OBJHOST_CC_INDEX = "$w\away\index" } $nocpath
if (-not (Test-Path "$w\away\obj-index-node\deps.list")) {
    Get-Content "$w\away\obj-index.log" -Tail 30 | ForEach-Object { Say "    $_" }
    Refusal 'away\obj-index' 10
}
$hits = @(Get-Content "$w\away\obj-index.cc.log" -ErrorAction SilentlyContinue | Where-Object { $_ -match '^hit ' } | ForEach-Object { ($_ -split ' ')[2] } | Group-Object | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', '
Say "[obj-index] hits by package: $hits"
$node = "$w\away\obj-index-node"
foreach ($t in 0, 1, 3) {
    Five "obj-index: grant $grant, test $t" { & $h sys - $grant $rt $node $t }
}
Five 'obj-index: BROKEN grant time,stdio' { & $h sys - 'time,stdio' $rt $node 0 }
Asks 'obj-index' $node

# On Windows every global C function of an object is an entry of the node (COFF has no hidden
# visibility), so the file functions of zlib's gz API and the message functions of oniguruma
# stay in the node, and the names they ask have no class without the system grant (run 2). The
# same index, the same build, with four of the seven libraries, and with two:
Say '==== the user: the same index, a node with four of the seven libraries, and with two ===='
Wrapped 'away\obj-index-4' "$w\away\home" @{ OBJHOST_CC_INDEX = "$w\away\index" } $nocpath -features 'more2'
Say "[obj-index-4] hits by package: $(@(Get-Content "$w\away\obj-index-4.cc.log" -ErrorAction SilentlyContinue | Where-Object { $_ -match '^hit ' } | ForEach-Object { ($_ -split ' ')[2] } | Group-Object | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
foreach ($t in 0, 1, 3) {
    Five "obj-index-4: grant $grant, test $t" { & $h sys - $grant $rt "$w\away\obj-index-4-node" $t }
}
Asks 'obj-index-4' "$w\away\obj-index-4-node"
$script:four = "$(& $h sys - $grant $rt "$w\away\obj-index-4-node" 0 2>&1)" -match '^LOADED'
# The same with five of the libraries: bzip2 with the four.
Wrapped 'away\obj-index-5' "$w\away\home" @{ OBJHOST_CC_INDEX = "$w\away\index" } $nocpath -features 'more3'
foreach ($t in 0, 14) {
    Five "obj-index-5: grant $grant, test $t" { & $h sys - $grant $rt "$w\away\obj-index-5-node" $t }
}
Asks 'obj-index-5' "$w\away\obj-index-5-node"
Wrapped 'away\obj-index-2' "$w\away\home" @{ OBJHOST_CC_INDEX = "$w\away\index" } $nocpath -features '-'
Say "[obj-index-2] hits by package: $(@(Get-Content "$w\away\obj-index-2.cc.log" -ErrorAction SilentlyContinue | Where-Object { $_ -match '^hit ' } | ForEach-Object { ($_ -split ' ')[2] } | Group-Object | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
foreach ($t in 0, 1, 3) {
    Five "obj-index-2: grant $grant, test $t" { & $h sys - $grant $rt "$w\away\obj-index-2-node" $t }
}
# The node that loads is the node of the answers below.
$node = if ($script:four) { "$w\away\obj-index-4-node" } else { "$w\away\obj-index-2-node" }
Say "[answers] the node: $(Split-Path $node -Leaf)"

Say '==== the answers: the index objects against the DLL of MSVC ===='
$lib = "$w\lib\release\probe_cbundle.dll"
Five 'ccompare: test 6 (the whole soxr output), bound 0' { & $h ccompare - $grant $rt $node $lib 6 0 }
Five 'ccompare: test 0 (zstd: integers), bound 0' { & $h ccompare - $grant $rt $node $lib 0 0 }
# The code itself: the code sections of each member of each C archive of the DLL's build against
# those of the index build. The members differ outside the code: each object of cl.exe names its
# own path, and the front adds two flags.
foreach ($a in Get-ChildItem "$w\away\obj-index\release\build" -Recurse -Filter '*.lib' -ErrorAction SilentlyContinue | Sort-Object Name) {
    $b = Get-ChildItem "$w\lib\release\build" -Recurse -Filter $a.Name -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($b) { Say "[objects $($a.Name)] index build against lib: $(& python -I "$PSScriptRoot\members.py" --code $a.FullName $b.FullName 2>&1)" }
}

Say '==== the key: one compile call, asked again with one thing changed ===='
# One package as cargo gives it to a build script: its directory and OUT_DIR. `Ask <place>
# <define>` is one compile call of the front in that place.
$key = "$w\key"
New-Item -ItemType Directory -Force "$key\release\crate\src", "$key\release\crate\include", "$key\release\out" | Out-Null
[IO.File]::WriteAllText("$key\release\crate\src\k.c", "#include `"k.h`"`n#include <stdint.h>`nint32_t k(int32_t x) { return x * K_MUL + MODE; }`n")
[IO.File]::WriteAllText("$key\release\crate\include\k.h", "#define K_MUL 3`n")
function Ask([string]$place, [string]$define, [hashtable]$vars = @{}) {
    $env:OUT_DIR = "$key\$place\out"
    $env:CARGO_MANIFEST_DIR = "$key\$place\crate"
    $env:CARGO_PKG_NAME = 'ckey'
    $env:CARGO_PKG_VERSION = '0.1.0'
    $env:OBJHOST_CC_INDEX = "$w\keyindex"
    $env:OBJHOST_CC_LOG = "$w\key.cc.log"
    foreach ($k in $vars.Keys) { Set-Item "Env:\$k" $vars[$k] }
    Push-Location "$key\$place\crate"
    & "$bin\goofi-cc.exe" -nologo -O2 $define -I include -c "-Fo$key\$place\out\k.obj" 'src\k.c' 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    Pop-Location
    Clear-Build
    if ($code -eq 0) { "k.obj sha256 $((Get-FileHash "$key\$place\out\k.obj").Hash.ToLower())" }
    $global:LASTEXITCODE = $code
}
$out = (Ask 'release' '-DMODE=1' @{ OBJHOST_CC_RECORD = '1' } | Out-String).Trim() -replace '\s*\r?\n\s*', ' '
Say "[key] record: $out exit=$LASTEXITCODE"
# A response file: the arguments it holds are a part of the question.
[IO.File]::WriteAllText("$key\release\crate\k.rsp", "-DMODE=1`n")
$out = (Ask 'release' '@k.rsp' @{ OBJHOST_CC_RECORD = '1' } | Out-String).Trim() -replace '\s*\r?\n\s*', ' '
Say "[key] record with a response file: $out exit=$LASTEXITCODE"
foreach ($v in 'same', 'define', 'header', 'source', 'shadow', 'rsp') {
    New-Item -ItemType Directory -Force "$key\$v\out" | Out-Null
    Copy-Item "$key\release\crate" "$key\$v\crate" -Recurse -Force
}
[IO.File]::WriteAllText("$key\header\crate\include\k.h", "#define K_MUL 4`n")
[IO.File]::AppendAllText("$key\source\crate\src\k.c", "`n")
# A quoted include looks beside the file that includes first: this file is before include\k.h.
[IO.File]::WriteAllText("$key\shadow\crate\src\k.h", "#define K_MUL 5`n")
[IO.File]::WriteAllText("$key\rsp\crate\k.rsp", "-DMODE=2`n")
Five 'key: the same call in another directory (a hit)' { Ask 'same' '-DMODE=1' }
Five 'key: BROKEN one define changed' { Ask 'define' '-DMODE=2' }
Five 'key: BROKEN one byte of a header changed' { Ask 'header' '-DMODE=1' }
Five 'key: BROKEN one byte of the source changed' { Ask 'source' '-DMODE=1' }
Five 'key: BROKEN a new header before one that the call read' { Ask 'shadow' '-DMODE=1' }
Five 'key: BROKEN a variable through which the compiler takes flags' { Ask 'same' '-DMODE=1' @{ CL = '/DGOOFI_PROBE=1' } }
Five 'key: the same call with a response file (a hit)' { Ask 'same' '@k.rsp' }
Five 'key: BROKEN one byte of a response file changed' { Ask 'rsp' '@k.rsp' }
Say "[key] log: $(@(Get-Content "$w\key.cc.log" -ErrorAction SilentlyContinue | ForEach-Object { ($_ -split ' ')[0] } | Group-Object | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"

Say '==== a call that the index does not hold ===='
$frontzig = @{ OBJHOST_CC_ZIG = $zig; ZIG_GLOBAL_CACHE_DIR = "$w\zc"; ZIG_LOCAL_CACHE_DIR = "$w\zc" }
Wrapped 'away\miss-refuse' "$w\away\home" @{ OBJHOST_CC_INDEX = "$w\away\index"; CFLAGS = '-DGOOFI_PROBE=1' } $nocpath
Say '[miss-refuse] what the person reads:'
Refusal 'away\miss-refuse' 3
Wrapped 'away\miss-system' "$w\away\home" @{ OBJHOST_CC_INDEX = "$w\away\index"; OBJHOST_CC_MISS = 'system'; CFLAGS = '-DGOOFI_PROBE=1' } $nocpath
Five 'miss-system: test 0' { & $h sys - $grant $rt "$w\away\miss-system-node" 0 }
# zig takes a package from its first call only: the first build names the packages with a miss,
# the build after it compiles them with zig.
$misszig = @{ OBJHOST_CC_INDEX = "$w\away\index"; OBJHOST_CC_MISS = 'zig'; OBJHOST_CC_RETRY = "$w\away\retry"; CFLAGS = '-DGOOFI_PROBE=1' } + $frontzig
Wrapped 'away\miss-zig' "$w\away\home" $misszig $nocpath
Say '[miss-zig] the first build, what the person reads:'
Refusal 'away\miss-zig' 1
Say "[miss-zig] packages named for the bundled compiler: $((Get-ChildItem "$w\away\retry" -File -ErrorAction SilentlyContinue | ForEach-Object Name) -join ' ')"
Wrapped 'away\miss-zig' "$w\away\home" $misszig $nocpath -Keep
foreach ($t in 0, 1) {
    Five "miss-zig: the build after it, test $t" { & $h sys - $grant $rt "$w\away\miss-zig-node" $t }
}
# A package that the index does not know: every call of it goes to zig, the family probes too.
Copy-Item "$w\index" "$w\away\index-nosoxr" -Recurse -Force
Remove-Item "$w\away\index-nosoxr\*\packages\soxr-sys-*" -Force
Wrapped 'away\obj-mixed' "$w\away\home" (@{ OBJHOST_CC_INDEX = "$w\away\index-nosoxr"; OBJHOST_CC_MISS = 'zig' } + $frontzig) $nocpath
$mixed = @(Get-Content "$w\away\obj-mixed.cc.log" -ErrorAction SilentlyContinue)
Say "[obj-mixed] zig calls: $(@($mixed | Where-Object { $_ -match '^zig ' }).Count); hits by package: $(@($mixed | Where-Object { $_ -match '^hit ' } | ForEach-Object { ($_ -split ' ')[2] } | Group-Object | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
foreach ($t in 0, 1, 3) {
    Five "obj-mixed: two C runtimes' objects in one node, test $t" { & $h sys - $grant $rt "$w\away\obj-mixed-node" $t }
}
Wrapped 'away\obj-mixed-4' "$w\away\home" (@{ OBJHOST_CC_INDEX = "$w\away\index-nosoxr"; OBJHOST_CC_MISS = 'zig' } + $frontzig) $nocpath -features 'more2'
$mixed = @(Get-Content "$w\away\obj-mixed-4.cc.log" -ErrorAction SilentlyContinue)
Say "[obj-mixed-4] zig calls: $(@($mixed | Where-Object { $_ -match '^zig ' }).Count); hits by package: $(@($mixed | Where-Object { $_ -match '^hit ' } | ForEach-Object { ($_ -split ' ')[2] } | Group-Object | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
foreach ($t in 0, 1, 3) {
    Five "obj-mixed-4: two C runtimes' objects in one node, test $t" { & $h sys - $grant $rt "$w\away\obj-mixed-4-node" $t }
}
Asks 'obj-mixed-4' "$w\away\obj-mixed-4-node"

Say '==== the rule of round 11 for contrast: the bundled zig alone ===='
Wrapped 'obj-zig' "$w\home" (@{ OBJHOST_CC_MISS = 'zig' } + $frontzig) $nocpath
foreach ($t in 0, 1) {
    Five "obj-zig: test $t" { & $h sys - $grant $rt "$w\obj-zig-node" $t }
}
Asks 'obj-zig' "$w\obj-zig-node"
Wrapped 'obj-zig-4' "$w\home" (@{ OBJHOST_CC_MISS = 'zig' } + $frontzig) $nocpath -features 'more2'
foreach ($t in 0, 1) {
    Five "obj-zig-4: test $t" { & $h sys - $grant $rt "$w\obj-zig-4-node" $t }
}
Wrapped 'obj-zig-5' "$w\home" (@{ OBJHOST_CC_MISS = 'zig' } + $frontzig) $nocpath -features 'more3'
Five 'obj-zig-5: test 14' { & $h sys - $grant $rt "$w\obj-zig-5-node" 14 }
# A setting of zig, for the question "can zig be configured to be faster": the processor of
# this machine in place of the baseline of the target. The objects are for this machine only.
Wrapped 'obj-zig-cpu-4' "$w\home" (@{ OBJHOST_CC_MISS = 'zig'; CFLAGS = '-mcpu=native' } + $frontzig) $nocpath -features 'more2'
foreach ($t in 0, 1) {
    Five "obj-zig-cpu-4: test $t" { & $h sys - $grant $rt "$w\obj-zig-cpu-4-node" $t }
}

Say '==== the rows ===='
# Three rows are short with n = 20 on Windows (zstd 59 ms, soxr 24 ms, the checksums 40 ms), and
# the hosted runners then give a spread of 10 to 110 % and a control outside 1.04 to 1.06 (runs
# 2 to 4): three, eight and three times the work here, and 21 rounds for each row in place of
# 11. The control stays 5 % more work.
Xbench 'zstd 4,60 (control 4,63)' '4,60' '4,63' 2
Xbench 'soxr 5,160 (control 5,168)' '5,160' '5,168' 2
Xbench 'libdeflate checksums 9,60 (control 9,63)' '9,60' '9,63' 4
Xbench 'libdeflate 10,20 (control 10,21)' '10,20' '10,21' 4
Xbench 'lz4 small blocks 11,20 (control 11,21)' '11,20' '11,21' 4
Xbench 'oniguruma 12,20 (control 12,21)' '12,20' '12,21' 6
Xbench 'zlib 13,20 (control 13,21)' '13,20' '13,21' 6
Xbench 'bzip2 14,20 (control 14,21)' '14,20' '14,21' 5
Say 'probe: done'
