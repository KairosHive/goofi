# ---- r6/B begin: a bundle with dependencies, built by the signed cargo with objhost as RUSTC_WRAPPER ----
# The user's flow: a bundle is a Cargo package with dependencies outside the runtime. goofi runs its
# bundled, signed cargo.exe with the signed rustc.exe, and itself (objhost.exe) as RUSTC_WRAPPER.
# No linker runs. A library crate becomes an rlib (rustc writes it). A build script becomes objects,
# and at the path cargo runs (build_script_build-<hash>.exe, which cargo links to
# build-script-build.exe) the wrapper puts objhost.exe itself: a hard link, else a byte copy. That
# program finds `goofi-script` in its own directory and runs the script's `main` in memory. A proc
# macro is the prebuilt DLL of goofi's lock (proc-macros.lock: name, version, features, file),
# signed. The bundle's node crate becomes objects and a list of its rlibs; `objhost obj` links them.
# Bundles: objnode\deps\buildbundle (smallvec: no build script; crossbeam-utils: a build script
# that prints cfg lines; serde_json: a build script that writes code to OUT_DIR; serde with derive:
# the proc macro and two build scripts that start `rustc --version`), objnode\deps\scriptbundle
# (crossbeam-utils only: the bed of the launcher forms).
#
# EXPECTED with no policy (baseline) and under the enforced policy (enforced), each line x5:
#   [objbuild: wrapped cargo, the bundle] exit=0 :: cargo exit=0; launchers: hard link 7; PE files
#       made: 15 (objhost by link or copy 14, prebuilt proc macro 1, other 0); signatures of them:
#       <the state of objhost.exe>=14, <the state of the signed proc macro>=1; programs started:
#       cargo.exe 1, rustc.exe 40, objhost.exe 28, build-script-build.exe 7, a linker 0
#     (Linux gives the same counts: 7 build scripts, 40 rustc and 28 wrapper starts. The number of
#     build scripts can differ on Windows if a crate's script is target dependent.)
#   [objbuild: the node of the bundle, linked in memory] exit=0 :: linked N object(s): ... :: version 7;
#       a[0.0, 0.5, 1.0, 2.0] -> [7.0, 0.0, 4.0, 39.0, 1.0];
#       a[1.0] -> Err("panic: a bad document: Error(\"key must be a string\", line: 1, column: 2)");
#       a[0.0, 0.5, 1.0, 2.0] -> [7.0, 0.0, 4.0, 39.0, 1.0]; a[2.0] -> [4.0, 0.0, 1.0, 27.0, 1.0];
#       a[3.0] -> [6.0, 0.0, 1.0, 27.0, 1.0]; a[3.0] -> [6.0, 0.0, 1.0, 27.0, 1.0];
#       b[0.0, 3.0] -> [6.0, 0.0, 2.0, 31.0, 1.0]; b[1.0] -> Err("panic: a bad document: ...") :: unloaded
#   [objbuild: BROKEN wrapped cargo, the proc macro unsigned]
#       baseline: exit=0 :: the line of the wrapped cargo
#       enforced: exit=1 :: cargo exit=101; ... first error: error[E0463]: can't find crate for `serde_derive`
#                 (or another rustc error that names serde_derive; event 3077 by rustc.exe for serde_derive-*.dll)
#   [objbuild: BROKEN plain cargo and link.exe, the bundle]
#       baseline: exit=0 :: cargo exit=0; ... PE files made: N (... other M: build-script-build.exe,
#                 build_script_build-*.exe, probe_buildbundle.dll, serde_derive-*.dll ...); programs started:
#                 ... a linker 9 (link.exe)
#       enforced: exit=1 :: cargo exit=101; ... first error: ... build-script-build ... (os error 4551)
#   [objbuild: BROKEN the node of plain cargo, as a DLL] baseline: exit=0 :: Windows loaded ...; probe_version() = 7
#       enforced: exit=1 :: FAILED: Windows did not load ...: os error 4551
#   [objbuild: launcher <form>, the bundle with one build script] exit=0 :: cargo exit=0; launchers: <form>;
#       the launchers: <the state of objhost.exe>=2, equal to objhost.exe: 2 of 2, with a Zone.Identifier
#       stream: 0; script output: cargo:rerun-if-changed=no_atomic.rs ...;
#       node: ... a[0.0, 0.5, 1.0, 2.0] -> [4.0]; ...
#     <form> `hard link` (link, same volume), `copy` (copy), and on another volume (link: the hard link
#     fails, os error 17, and the wrapper copies). A runner with one volume says so and skips that line.
#   Other answers name the step: "objhost wrap: refused: proc macro ... is not in goofi's prebuilt set"
#   (the lock does not match cargo's request), "FAILED: REFUSED: the node asks for ..." in a build
#   script's output (the gate refused the script's objects), "REFUSED :: ..." (Windows did not start
#   cargo.exe or rustc.exe).
$objbuildSrc = "$here\objnode\deps"
$objbuild = "$objnode\build"

# The PE files under `$dir`: how many, of which objhost.exe (by its bytes), prebuilt proc macros,
# and others by name; then their signature states.
function ObjBuild-Pe([string]$dir, [string]$hostExe) {
    $me = (Get-FileHash $hostExe).Hash
    $pm = @(Get-ChildItem "$objbuild\pm" -Filter *.dll -ErrorAction SilentlyContinue | ForEach-Object { (Get-FileHash $_.FullName).Hash })
    $pe = @(Get-ChildItem $dir -Recurse -File -Include *.exe, *.dll -ErrorAction SilentlyContinue)
    $mine = 0
    $pms = 0
    $other = @()
    foreach ($f in $pe) {
        $h = (Get-FileHash $f.FullName).Hash
        if ($h -eq $me) { $mine++ } elseif ($pm -contains $h) { $pms++ } else { $other += ($f.Name -replace '-[0-9a-f]{16}', '-*') }
    }
    $names = ($other | Group-Object | ForEach-Object { "$($_.Name) x$($_.Count)" }) -join ', '
    $states = if ($pe.Count) { States $pe } else { 'none' }
    "PE files made: $($pe.Count) (objhost by link or copy $mine, prebuilt proc macro $pms, other $($other.Count)$(if ($names) { ": $names" })); signatures of them: $states"
}

# The programs Windows started since `$since` (Security event 4688, on when the prepare stage could
# turn on the audit of process creation), counted for the names of a build.
function ObjBuild-Started([datetime]$since) {
    Start-Sleep -Seconds 2
    $found = @(Get-WinEvent -FilterHashtable @{ LogName = 'Security'; Id = 4688; StartTime = $since } -ErrorAction SilentlyContinue)
    if (-not $found.Count) { return 'programs started: no 4688 event (process audit off?)' }
    $names = foreach ($e in $found) {
        $data = @{}
        foreach ($d in ([xml]$e.ToXml()).Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
        Split-Path -Leaf ([string]$data['NewProcessName'])
    }
    $count = { param($pattern) @($names | Where-Object { $_ -match $pattern }).Count }
    "programs started: cargo.exe $(& $count '^cargo\.exe$'), rustc.exe $(& $count '^rustc\.exe$'), objhost.exe $(& $count '^objhost\.exe$'), build-script-build.exe $(& $count '^build-script-build\.exe$'), a linker $(& $count '^(link|lld-link|rust-lld|ld)\.exe$')"
}

# One cargo build of a bundle in `$target`. `$wrap` false: plain cargo with the full signed
# toolchain and the machine's PATH (the broken variant). The answer is one line; the exit code
# says whether cargo ended with 0.
function ObjBuild-Cargo([string]$bundle, [string]$target, [bool]$wrap, [string]$pm, [string]$launcher, [string]$hostExe, [string]$rt) {
    Remove-Item $target -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $target | Out-Null
    $log = "$target.log"
    $wlog = "$target.wrap.log"
    Remove-Item $log, $wlog -Force -ErrorAction SilentlyContinue
    $saved = $env:PATH
    $env:CARGO_HOME = "$objbuild\home"
    $env:CARGO_TARGET_DIR = $target
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    # The release machine (`OBJHOST_WRAP_RECORD`) compiles proc macros for real: the full toolchain.
    $full = (-not $wrap) -or $env:OBJHOST_WRAP_RECORD
    if ($full) {
        $env:RUSTC = "$tc\bin\rustc.exe"
        $cargo = "$tc\bin\cargo.exe"
    } else {
        $env:PATH = "$env:SystemRoot\System32"
        $env:RUSTC = "$objnode\mini\bin\rustc.exe"
        $cargo = "$objnode\mini\bin\cargo.exe"
    }
    if ($wrap) {
        $env:RUSTC_WRAPPER = $hostExe
        $env:OBJHOST_WRAP_RT = $rt
        $env:OBJHOST_WRAP_SDK = (Get-ChildItem "$objnode\sdk" -Filter 'libprobe_sdk-*.rlib' | Select-Object -First 1).FullName
        $env:OBJHOST_WRAP_PM = $pm
        $env:OBJHOST_WRAP_NODE = "$target-node"
        $env:OBJHOST_WRAP_LAUNCHER = $launcher
        $env:OBJHOST_WRAP_LOG = $wlog
    }
    $t = Get-Date
    try {
        & $cargo build --release --offline --locked --manifest-path "$objbuildSrc\$bundle\Cargo.toml" 2>$log | Out-Null
        $code = $LASTEXITCODE
    } finally {
        $env:PATH = $saved
        Remove-Item Env:\CARGO_HOME, Env:\CARGO_TARGET_DIR, Env:\RUSTFLAGS, Env:\RUSTC, Env:\RUSTC_WRAPPER, Env:\OBJHOST_WRAP_RT, Env:\OBJHOST_WRAP_SDK, Env:\OBJHOST_WRAP_PM, Env:\OBJHOST_WRAP_NODE, Env:\OBJHOST_WRAP_LAUNCHER, Env:\OBJHOST_WRAP_LOG -ErrorAction SilentlyContinue
    }
    $how = @(Get-Content $wlog -ErrorAction SilentlyContinue | ForEach-Object { if ($_ -match '\| launcher (.*)$') { $Matches[1] -replace '\(os error (\d+)\).*$', '(os error $1)' } } | Group-Object | ForEach-Object { "$($_.Name) $($_.Count)" }) -join ', '
    # Case matters: PowerShell writes "NativeCommandError" beside each line a program printed to stderr.
    $lines = @(Get-Content $log -ErrorAction SilentlyContinue)
    $err = $lines | Where-Object { $_ -cmatch 'refused|error(\[|:)' } | Select-Object -First 1
    $os = $lines | Where-Object { $_ -cmatch 'os error \d+' } | Select-Object -First 1
    $text = "cargo exit=$code; launchers: $(if ($how) { $how } else { 'none' }); $(ObjBuild-Pe $target $hostExe); $(ObjBuild-Started $t)"
    if ($err) { $text += "; first error: $(($err -replace '[0-9a-f]{16}', '*').Trim())" }
    if ($os) { $text += "; $(($os -replace '[0-9a-f]{16}', '*').Trim())" }
    # What cargo printed after the first error: the reason of a failed build.
    if (($code -ne 0) -and $err) {
        $at = [array]::IndexOf($lines, $err)
        if (($at -ge 0) -and (($at + 1) -lt $lines.Count)) {
            $last = [Math]::Min($at + 16, $lines.Count - 1)
            $more = @($lines[($at + 1)..$last] | Where-Object { $_ -and ($_ -notmatch 'NativeCommandError|CategoryInfo|FullyQualifiedErrorId|^\s*\+ ') } | ForEach-Object { ("$_" -replace '[0-9a-f]{16}', '*').Trim() }) -join ' | '
            if ($more.Length -gt 1400) { $more = $more.Substring(0, 1400) }
            $text += "; then: $more"
        }
    }
    $global:LASTEXITCODE = [int]($code -ne 0)
    $text
}

# A launcher form on the bundle with one build script: what cargo ran, its signature, the node.
function ObjBuild-Launch([string]$target, [string]$launcher, [string]$hostExe, [string]$rt) {
    $line = ObjBuild-Cargo 'scriptbundle' $target $true "$objbuild\pm" $launcher $hostExe $rt
    $code = $LASTEXITCODE
    $me = (Get-FileHash $hostExe).Hash
    $run = @(Get-ChildItem $target -Recurse -File -Include 'build-script-build.exe', 'build_script_build-*.exe' -ErrorAction SilentlyContinue)
    $same = @($run | Where-Object { (Get-FileHash $_.FullName).Hash -eq $me }).Count
    $states = if ($run.Count) { States $run } else { 'none' }
    $zone = @($run | Where-Object { Get-Item $_.FullName -Stream Zone.Identifier -ErrorAction SilentlyContinue }).Count
    $output = (Get-ChildItem $target -Recurse -File -Filter output -ErrorAction SilentlyContinue | Select-Object -First 1 | Get-Content) -join ' '
    $node = (& $hostExe obj $rt "$target-node" 2>&1 | Out-String).Trim() -replace '^linked (\d+) object.*pinned[^:]*::', 'linked $1 objects ::'
    $global:LASTEXITCODE = [int]($code -ne 0)
    "$line; the launchers: $states, equal to objhost.exe: $same of $($run.Count), with a Zone.Identifier stream: $zone; script output: $output; node: $node"
}

# The release machine's part, and cargo's registry download: no policy yet. The signed cargo.exe
# joins the minimal toolchain; the sources are fetched into goofi's CARGO_HOME; the proc macros of
# the bundles are compiled for real through the wrapper (`OBJHOST_WRAP_RECORD`), which writes the
# lock, and signed.
function ObjBuild-Prepare {
    $cert = Test-Signer
    New-Item -ItemType Directory -Force $objbuild | Out-Null
    Copy-Item "$tc\bin\cargo.exe" "$objnode\mini\bin" -Force
    Say "objbuild: cargo.exe in the minimal toolchain: $((Get-Item "$objnode\mini\bin\cargo.exe").Length) bytes, signature $((Get-AuthenticodeSignature "$objnode\mini\bin\cargo.exe").Status)"
    Try-Run 'objbuild: audit of process creation on (Security event 4688)' { & auditpol.exe /set /subcategory:"Process Creation" /success:enable }
    $env:CARGO_HOME = "$objbuild\home"
    foreach ($b in 'buildbundle', 'scriptbundle') {
        Try-Run "objbuild: cargo fetch --locked, $b (the registry download)" { & "$objnode\mini\bin\cargo.exe" fetch --locked --manifest-path "$objbuildSrc\$b\Cargo.toml" 2>&1 | Select-Object -Last 2 }
    }
    Remove-Item Env:\CARGO_HOME
    $env:OBJHOST_WRAP_RECORD = '1'
    Try-Run 'objbuild: the prebuilt proc macros, compiled for real through the wrapper' {
        $line = ObjBuild-Cargo 'buildbundle' "$objbuild\t-record" $true "$objbuild\pm-unsigned" 'link' "$objnode\bin\objhost.exe" "$objnode\bin\probe_rt.dll"
        $line
        Get-Content "$objbuild\pm-unsigned\proc-macros.lock" -ErrorAction SilentlyContinue
    }
    Remove-Item Env:\OBJHOST_WRAP_RECORD -ErrorAction SilentlyContinue
    Remove-Item "$objbuild\pm" -Recurse -Force -ErrorAction SilentlyContinue
    Copy-Item "$objbuild\pm-unsigned" "$objbuild\pm" -Recurse -Force
    Get-ChildItem "$objbuild\pm" -Filter *.dll | ForEach-Object { Set-AuthenticodeSignature -FilePath $_.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    Say "objbuild: prebuilt proc macros signed: $(States @(Get-ChildItem "$objbuild\pm" -Filter *.dll)); unsigned copy kept for the broken variant"
}

# The user's machine: the signed cargo, rustc and objhost; no linker, no network.
function ObjBuild-Run([string]$when, [string]$hostExe, [string]$rt) {
    if (-not (Test-Path "$objbuild\pm\proc-macros.lock")) {
        Say "objbuild: no prebuilt proc macros (see the prepare stage); this part is skipped"
        return
    }
    Say "==== ${when}: a bundle with dependencies, signed cargo with objhost as RUSTC_WRAPPER, offline ===="
    Say "objbuild: objhost.exe signature $((Get-AuthenticodeSignature $hostExe).Status); cargo.exe $((Get-AuthenticodeSignature "$objnode\mini\bin\cargo.exe").Status)"
    $t = Get-Date
    Five 'objbuild: wrapped cargo, the bundle' { ObjBuild-Cargo 'buildbundle' "$objbuild\$when-wrap" $true "$objbuild\pm" 'link' $hostExe $rt }
    Five 'objbuild: the node of the bundle, linked in memory' { & $hostExe obj $rt "$objbuild\$when-wrap-node" }
    Show-Events $t "objbuild ${when}: the wrapped cargo" | Out-Null
    $t = Get-Date
    Five 'objbuild: BROKEN wrapped cargo, the proc macro unsigned' { ObjBuild-Cargo 'buildbundle' "$objbuild\$when-pmu" $true "$objbuild\pm-unsigned" 'link' $hostExe $rt }
    Five 'objbuild: BROKEN plain cargo and link.exe, the bundle' { ObjBuild-Cargo 'buildbundle' "$objbuild\$when-plain" $false '' '' $hostExe $rt }
    $dll = Get-ChildItem "$objbuild\$when-plain" -Recurse -File -Filter 'probe_buildbundle.dll' -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($dll) {
        Five 'objbuild: BROKEN the node of plain cargo, as a DLL' { & $hostExe dll $dll.FullName probe_version }
    } else {
        Say '[objbuild: BROKEN the node of plain cargo, as a DLL] no probe_buildbundle.dll: plain cargo did not link it'
    }
    Show-Events $t "objbuild ${when}: the broken variants" | Out-Null
    Five 'objbuild: launcher hard link, the bundle with one build script' { ObjBuild-Launch "$objbuild\$when-link" 'link' $hostExe $rt }
    Five 'objbuild: launcher copy, the bundle with one build script' { ObjBuild-Launch "$objbuild\$when-copy" 'copy' $hostExe $rt }
    $other = if ((Split-Path -Qualifier $hostExe) -ne $env:SystemDrive) { "$env:SystemDrive\goofi-r6b" } else { '' }
    if ($other) {
        Say "objbuild: objhost.exe is on $(Split-Path -Qualifier $hostExe), the target of the next line on $env:SystemDrive"
        Five 'objbuild: launcher hard link to another volume, the bundle with one build script' { ObjBuild-Launch "$other\$when-xvol" 'link' $hostExe $rt }
        Remove-Item $other -Recurse -Force -ErrorAction SilentlyContinue
    } else {
        Say "[objbuild: launcher hard link to another volume] objhost.exe is on the system drive: this runner shows no second volume"
    }
}
# ---- r6/B end ----
