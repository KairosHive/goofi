# The update prototype under the enforced policy. A fragment for sac.ps1: dot-source it after the
# helpers (`. "$here\update\windows\update-probe.ps1"`), call `Update-Prepare` at the end of
# stage `prepare` (after `$cert`, `sign.ps1` and the Inno compiler exist, before any policy), and
# `Update-Enforce` inside the `try` of stage `enforce`. To see the one step that the policy
# decides, call `Update-Enforce` in stage `baseline` too.
#
# It uses from sac.ps1: Say, Try-Run, Five, Step, Iscc, $out, $here, $cert, and $out\sign.ps1.
# It needs: the prototype workspace at $here\update (Cargo.toml, crates\, keys\ is written
# here), and goofi.iss beside this file.
#
# Every PE file the flow puts on disk:
#   goofi-<v>-setup.exe            signed by Inno through SignTool (and its copy in %TEMP%)
#   <app>\unins000.exe             signed by Inno through SignTool
#   <app>\goofi.exe                the launcher, signed before ISCC runs
#   <app>\goofi-open.exe           the icon entry (the Start menu shortcut), signed before ISCC runs
#   <app>\versions\<v>\goofi-app.exe   the program of a version, signed before it is packed;
#                                  an update writes it to <app>\staging\goofi-<v>.<pid>.tmp\
#                                  first, then renames that folder to <app>\versions\<v>
# Nothing else is a PE file: current, previous, next.json, ready, install.json, update-error.json,
# update.lock, tree.json, asset.txt, log\update.log, run\<pid>.json, run\<pid>.alive, and in
# <app>\staging the downloaded archives (*.part, *.archive). No update writes to %TEMP%.

$u = Join-Path $out 'upd'
$updHere = $PSScriptRoot
# False after an installer did not end by itself while goofi ran: that step is not tried again.
$script:updRunning = $true
$updDir = "$out\inst-goofi"
$updKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\goofi_is1'
$updPort = 28731

function Upd-Tree([string]$name, [string]$version, [string]$app, [string]$behaviour) {
    $t = "$u\tree-$name"
    New-Item -ItemType Directory -Force $t | Out-Null
    Copy-Item $app "$t\goofi-app.exe" -Force
    Set-Content "$t\asset.txt" "asset of $version"
    if ($behaviour) { Set-Content "$t\behaviour.json" $behaviour }
    $t
}

# One release as a server holds it: manifest.json, manifest.json.minisig, the archive.
function Upd-Release([string]$name, [string]$version, [string]$tree, [string]$key) {
    $d = "$u\rel\$name"
    New-Item -ItemType Directory -Force $d | Out-Null
    Try-Run "update: release $name ($version)" { & "$u\target\release\mkrelease.exe" release --key $key --dist $d --version $version --tree $tree }
}

function Update-Prepare {
    $src = "$here\update"
    New-Item -ItemType Directory -Force $u, "$u\dist", "$u\rel" | Out-Null
    $env:CARGO_TARGET_DIR = "$u\target"
    # The release key is compiled into the launcher and the program: the pair is made first.
    Try-Run 'update: build mkrelease' { & cargo build --release --manifest-path "$src\Cargo.toml" -p mkrelease }
    $mk = "$u\target\release\mkrelease.exe"
    Try-Run 'update: the release key of this run' { & $mk keygen "$src\keys" release }
    Try-Run 'update: a key that is not the release key' { & $mk keygen "$src\keys" other }
    Try-Run 'update: build the launcher and the program' { & cargo build --release --manifest-path "$src\Cargo.toml" -p goofi-launcher -p goofi-app }
    Remove-Item Env:\CARGO_TARGET_DIR
    $platform = (& $mk platform | Out-String).Trim()

    Copy-Item "$u\target\release\goofi.exe" "$u\goofi.exe" -Force
    Copy-Item "$u\target\release\goofi-open.exe" "$u\goofi-open.exe" -Force
    Copy-Item "$u\target\release\goofi-app.exe" "$u\app-signed.exe" -Force
    Copy-Item "$u\target\release\goofi-app.exe" "$u\app-unsigned.exe" -Force
    foreach ($f in "$u\goofi.exe", "$u\goofi-open.exe", "$u\app-signed.exe") { Set-AuthenticodeSignature -FilePath $f -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    Say "update: launcher $((Get-AuthenticodeSignature "$u\goofi.exe").Status), icon entry $((Get-AuthenticodeSignature "$u\goofi-open.exe").Status), program $((Get-AuthenticodeSignature "$u\app-signed.exe").Status), program for the unsigned release $((Get-AuthenticodeSignature "$u\app-unsigned.exe").Status)"

    $key = "$src\keys\release.key"
    Upd-Release 'v1' '1.0.0' (Upd-Tree 'v1' '1.0.0' "$u\app-signed.exe" '') $key
    Upd-Release 'v2' '2.0.0' (Upd-Tree 'v2' '2.0.0' "$u\app-signed.exe" '') $key
    Upd-Release 'v3' '3.0.0' (Upd-Tree 'v3' '3.0.0' "$u\app-signed.exe" '') $key
    # The manifest is right and signed with the release key; the program has no Authenticode signature.
    Upd-Release 'unsigned' '2.0.1' (Upd-Tree 'unsigned' '2.0.1' "$u\app-unsigned.exe" '') $key
    # Signed in both ways, and it ends at its start.
    Upd-Release 'bad-start' '2.0.2' (Upd-Tree 'bad-start' '2.0.2' "$u\app-signed.exe" '{"exit_at_start":3}') $key
    # Signed with a key that is not the release key.
    Upd-Release 'other-signer' '2.0.0' "$u\tree-v2" "$src\keys\other.key"
    # The manifest of 2.0.0, changed after it was signed.
    Copy-Item "$u\rel\v2" "$u\rel\edited" -Recurse -Force
    Add-Content "$u\rel\edited\manifest.json" ' '
    # The manifest of 2.0.0 as signed; under the archive's name, another archive.
    Copy-Item "$u\rel\v2" "$u\rel\bad-archive" -Recurse -Force
    Copy-Item "$u\rel\unsigned\goofi-2.0.1-$platform.tar.gz" "$u\rel\bad-archive\goofi-2.0.0-$platform.tar.gz" -Force

    # What the installer of 1.0.0 installs: the launcher, the receipt, the tree of the release.
    $stage = "$u\stage"
    New-Item -ItemType Directory -Force "$stage\versions\1.0.0" | Out-Null
    Copy-Item "$u\goofi.exe" "$stage\goofi.exe" -Force
    Copy-Item "$u\goofi-open.exe" "$stage\goofi-open.exe" -Force
    Try-Run 'update: unpack the tree of 1.0.0' { & tar.exe -xzf "$u\rel\v1\goofi-1.0.0-$platform.tar.gz" -C "$stage\versions\1.0.0" }
    $url = 'file:///' + ("$u\dist\manifest.json" -replace '\\', '/')
    Set-Content "$stage\install.json" "{`"manager`": `"self`", `"channel`": `"stable`", `"manifest_url`": `"$url`", `"arp_key`": `"goofi_is1`"}"
    $iscc = Iscc
    if ($iscc) {
        $hook = '/Stsign=powershell.exe -NoProfile -ExecutionPolicy Bypass -File $q' + "$out\sign.ps1" + '$q $f'
        Try-Run 'update: iscc, signed through SignTool' { & $iscc /Q '/DVersion=1.0.0' "/DStage=$stage" "/DOut=$u" /DSigned $hook "$updHere\goofi.iss" }
    }
    if (Test-Path "$u\goofi-1.0.0-setup.exe") { Say "goofi-1.0.0-setup.exe: $((Get-AuthenticodeSignature "$u\goofi-1.0.0-setup.exe").Status)" }
}

function Upd-Publish([string]$name) { Copy-Item "$u\rel\$name\*" "$u\dist\" -Force }

function Upd-Api([string]$method, [string]$path) {
    $text = (& curl.exe -s -m 90 -X $method "http://127.0.0.1:$updPort$path" 2>$null | Out-String).Trim()
    try { $text | ConvertFrom-Json } catch { $null }
}

# The version the page reports, when the launcher has also committed it; else what was seen.
function Upd-Wait([string]$version, [int]$seconds = 60) {
    $seen = ''
    foreach ($i in 1..($seconds * 4)) {
        $v = Upd-Api 'GET' '/api/version'
        if ($v) { $seen = [string]$v.version }
        $current = (Get-Content "$updDir\current" -ErrorAction SilentlyContinue | Out-String).Trim()
        if ($seen -eq $version -and $current -eq $version -and -not (Test-Path "$updDir\next.json")) { return $version }
        Start-Sleep -Milliseconds 250
    }
    "$seen (current=$((Get-Content "$updDir\current" -ErrorAction SilentlyContinue | Out-String).Trim()))"
}

function Upd-Shown { [string](Get-ItemProperty $updKey -ErrorAction SilentlyContinue).DisplayVersion }

# What an update call answered, in a few words.
function Upd-Answer($r) {
    if (-not $r) { return 'no answer' }
    if ($r.ok) { return "ok $($r.version)" }
    "refused=$($r.refused)"
}

# One apply through the HTTP path the button uses.
function Upd-Apply { Upd-Answer (Upd-Api 'POST' '/api/update/apply') }

# The files of the install: each with its size, and each PE file with its signature status.
function Upd-Listing([string]$label) {
    Say "---- files after: $label ----"
    Get-ChildItem $updDir -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
        $rel = $_.FullName.Substring($updDir.Length + 1)
        $pe = ''
        if ($_.Extension -in '.exe', '.dll') { $pe = "  PE, signature $((Get-AuthenticodeSignature $_.FullName).Status)" }
        Say "    $rel  $($_.Length)$pe"
    }
    Say "    DisplayVersion in the uninstall key: $(Upd-Shown)"
}

# One whole life of an install. `$show` lists the files after each step. Answers its course.
function Upd-Cycle([bool]$show) {
    $silent = @('/SP-', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', "/DIR=$updDir", "/LOG=$u\setup.log")
    $course = 'install ' + (Step "$u\goofi-1.0.0-setup.exe" $silent)
    $course += ", current=$((Get-Content "$updDir\current" -ErrorAction SilentlyContinue | Out-String).Trim()), shown=$(Upd-Shown)"
    if ($show) { Upd-Listing 'install of 1.0.0' }

    Upd-Publish 'v1'
    $launcher = $null
    try { $launcher = Start-Process -FilePath "$updDir\goofi.exe" -ArgumentList '--port', "$updPort" -PassThru -RedirectStandardOutput "$u\launcher.out" -RedirectStandardError "$u\launcher.err" } catch { $course += "; start REFUSED ($($_.Exception.Message))" }
    $course += "; serves $(Upd-Wait '1.0.0' 30)"

    # The updater's own checks: the policy has no part in these three.
    Upd-Publish 'edited'
    $course += "; edited manifest: $(Upd-Apply)"
    Upd-Publish 'other-signer'
    $course += "; other signer: $(Upd-Apply)"
    Upd-Publish 'bad-archive'
    $course += "; other archive: $(Upd-Apply)"
    $course += ", still serves $(Upd-Wait '1.0.0' 5)"

    # Manifest and hashes right, program not signed for the OS: the probe meets the policy.
    Upd-Publish 'unsigned'
    $r = Upd-Api 'POST' '/api/update/apply'
    $course += "; unsigned program: $(Upd-Answer $r)"
    if ($show -and $r -and -not $r.ok) { Say "    the refusal: $($r.message)" }
    if ($r -and $r.ok) {
        # No policy, or a policy that lets it run: it is an update like any other.
        $course += ", serves $(Upd-Wait '2.0.1' 60)"
    } else {
        $course += ", still serves $(Upd-Wait '1.0.0' 5), tree of 2.0.1 present=$(Test-Path "$updDir\versions\2.0.1")"
    }
    if ($show) { Upd-Listing 'the refused updates' }

    # The update that must pass.
    Upd-Publish 'v2'
    if (-not ($r -and $r.ok)) {
        $course += "; signed 2.0.0: $(Upd-Apply), serves $(Upd-Wait '2.0.0' 60), shown=$(Upd-Shown)"
        if ($show) { Upd-Listing 'update to 2.0.0' }
    }
    $base = (Get-Content "$updDir\current" -ErrorAction SilentlyContinue | Out-String).Trim()

    # A version that ends at its start: the launcher goes back by itself.
    Upd-Publish 'bad-start'
    $before = Upd-Api 'GET' '/api/version'
    $course += "; ends at start: $(Upd-Apply)"
    $back = ''
    foreach ($i in 1..240) {
        $v = Upd-Api 'GET' '/api/version'
        $s = Upd-Api 'GET' '/api/update/status'
        if ($v -and $before -and $v.pid -ne $before.pid -and $s -and $s.last_failure) { $back = "back on $($v.version), failed=$($s.last_failure.version)"; break }
        Start-Sleep -Milliseconds 250
    }
    $course += ", $back, tree of 2.0.2 present=$(Test-Path "$updDir\versions\2.0.2"), shown=$(Upd-Shown)"
    if ($show) { Get-Content "$u\launcher.err" -ErrorAction SilentlyContinue | Select-String 'did not start' | Select-Object -Last 1 | ForEach-Object { Say "    the launcher said: $($_.Line)" } }

    # The user goes back to the version before.
    $to = (Get-Content "$updDir\previous" -ErrorAction SilentlyContinue | Out-String).Trim()
    $answer = Upd-Answer (Upd-Api 'POST' '/api/update/rollback')
    $course += "; rollback: $answer, serves $(Upd-Wait $to 60), shown=$(Upd-Shown)"
    if ($show) { Upd-Listing "rollback from $base" }

    # One more update, so that the uninstaller meets trees it did not install.
    Upd-Publish 'v3'
    $course += "; signed 3.0.0: $(Upd-Apply), serves $(Upd-Wait '3.0.0' 60), shown=$(Upd-Shown)"
    if ($show) { Upd-Listing 'update to 3.0.0' }

    # An installer and the uninstaller while goofi runs: both must leave it alone. `Step` waits
    # 180 s for a program that shows a box nobody answers; after one such wait the step is left out.
    if ($script:updRunning) {
        $a = Step "$u\goofi-1.0.0-setup.exe" $silent
        $b = Step "$updDir\unins000.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
        if ($a -notlike 'exit=*' -or $b -notlike 'exit=*') { $script:updRunning = $false }
        $course += "; setup while it runs: $a; uninstall while it runs: $b; still serves $(Upd-Wait '3.0.0' 5), launcher present=$(Test-Path "$updDir\goofi.exe")"
    }

    # Stop this run's goofi by its pids, then uninstall.
    $v = Upd-Api 'GET' '/api/version'
    foreach ($id in @($(if ($launcher) { $launcher.Id }), $(if ($v) { $v.pid }))) { if ($id) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue } }
    Start-Sleep -Seconds 2
    $course += "; uninstaller signature=$((Get-AuthenticodeSignature "$updDir\unins000.exe").Status), uninstall " + (Step "$updDir\unins000.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'))
    Start-Sleep -Seconds 3
    $left = @(Get-ChildItem $updDir -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($updDir.Length + 1) })
    $course += ", folder present=$(Test-Path $updDir), files left=$($left.Count)$(if ($left.Count) { ' (' + ($left -join ' ') + ')' }), uninstall key present=$(Test-Path $updKey)"
    $course
}

function Update-Enforce {
    Say '==== update: install, update, refuse, roll back, uninstall (5 cycles) ===='
    if (-not (Test-Path "$u\goofi-1.0.0-setup.exe")) { Say '[update] the installer was not built'; return }
    $courses = foreach ($i in 1..5) { Upd-Cycle ($i -eq 1) }
    $courses | Group-Object | ForEach-Object { Say "[update cycle] x$($_.Count) $($_.Name)" }
    Get-Content "$u\setup.log" -ErrorAction SilentlyContinue | Select-String -Pattern 'error|denied|blocked|4551|fail|running' | Select-Object -First 12 | ForEach-Object { Say "    log: $($_.Line)" }
    # The broken variant of the OS layer, outside the updater: the unsigned program started by hand.
    Five 'update: unsigned program of 2.0.1, started directly' { & "$u\tree-unsigned\goofi-app.exe" --probe }
    Five 'update: signed program of 2.0.0, started directly' { & "$u\tree-v2\goofi-app.exe" --probe }
}
