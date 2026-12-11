# The update trial as a real local standard account, many cycles, with the evidence of each cycle.
#
# One cycle: the per-user setup of 1.0.0, goofi serves 1.0.0, the button (check, apply), the
# harness stops goofi, starts it again and reads which version serves and which is current, then
# the uninstall. This is the cycle of windows.ps1 (DOORS_PART=user) in which run 48298295253 lost
# the update 2 of 5 times. Each cycle prints the processes at the stop, the pending record, the
# update log and what the launchers said.
#
#   pwsh -File trial.ps1
#     CARGO_TARGET_DIR  holds the built prototype (release)
#     UPDATE_SRC        the source of the prototype that was built (keys, windows\goofi.iss)
#     TRIAL_CYCLES      the number of cycles (40)
#     TRIAL_EXPECT      `kept`: the script ends with 1 when a cycle does not keep the update
#                       (it lost it, or the setup did not install)
#     TRIAL_STOP        `all` (the stop of windows.ps1), or `launcher`: the condition that the
#                       stop of windows.ps1 makes by chance, made in every cycle: the stop waits
#                       for the process of the new version and stops the launcher alone
#
# A cycle is exposed when the launcher was stopped before it made the new version current and the
# process of the new version lived on. The script cannot place the stop before the commit: it
# reads which cycles are exposed. At the branch head the launcher was mostly faster than this
# stop (runs 48315362183 and 48319210145: 4 of 20 cycles exposed, each of the 4 lost), so the
# control of the cause is not here: it is the matrix program (`update-matrix --old-protocol`).

$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
if (-not $env:RUNNER_TEMP) { Write-Host 'refused: RUNNER_TEMP is not set; this script runs on a CI runner only'; exit 2 }
$proto = (Resolve-Path $env:UPDATE_SRC).Path
$cycles = if ($env:TRIAL_CYCLES) { [int]$env:TRIAL_CYCLES } else { 40 }
$launcherOnly = $env:TRIAL_STOP -eq 'launcher'
$w = Join-Path $env:RUNNER_TEMP 'trial'
$target = $env:CARGO_TARGET_DIR
$port = 28800
$base = "http://127.0.0.1:$port"

function Say([string]$text) { Write-Host $text }
function Clean([string]$text) { ($text -replace '[^\x20-\x7E\r\n]', '' -split "`r?`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ }) -join ' / ' }
function Flat([string]$path) { $t = (Get-Content $path -Raw -ErrorAction SilentlyContinue); if ($t) { ($t -replace '\s+', ' ').Trim() } else { 'absent' } }

Remove-Item $w -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $w, "$w\www\dist", "$w\www\setup", "$w\rel", "$w\run" | Out-Null
# The processes of the other account write their output here.
& icacls.exe $w /grant '*S-1-1-0:(OI)(CI)F' /T /Q | Out-Null

$os = Get-CimInstance Win32_OperatingSystem
Say "system: $($os.Caption) $($os.Version) build $($os.BuildNumber), $env:PROCESSOR_ARCHITECTURE; cycles: $cycles; expect: $env:TRIAL_EXPECT; the stop after apply: $(if ($launcherOnly) { 'the launcher alone, after the new version runs' } else { 'all' })"
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1

$mk = "$target\release\mkrelease.exe"
$platform = (& $mk platform | Out-String).Trim()
foreach ($v in '1.0.0', '2.0.0') {
    $t = "$w\tree-$v"
    New-Item -ItemType Directory -Force $t | Out-Null
    Copy-Item "$target\release\goofi-app.exe" "$t\goofi-app.exe" -Force
    Set-Content "$t\asset.txt" "asset of $v"
    & $mk release --key "$proto\keys\release.key" --dist "$w\rel\v$v" --version $v --tree $t | Out-Null
}
function Publish([string]$name) { Remove-Item "$w\www\dist\*" -Force -ErrorAction SilentlyContinue; Copy-Item "$w\rel\$name\*" "$w\www\dist\" -Force }
$stage = "$w\stage-1.0.0"
New-Item -ItemType Directory -Force "$stage\versions\1.0.0" | Out-Null
Copy-Item "$target\release\goofi.exe" "$stage\goofi.exe" -Force
# The icon entry of round 14: goofi.iss installs it, so the stage holds it.
Copy-Item "$target\release\goofi-open.exe" "$stage\goofi-open.exe" -Force
& tar.exe -xzf "$w\rel\v1.0.0\goofi-1.0.0-$platform.tar.gz" -C "$stage\versions\1.0.0"
Set-Content "$stage\install.json" "{`"manager`": `"self`", `"channel`": `"stable`", `"manifest_url`": `"$base/dist/manifest.json`", `"arp_key`": `"goofi_is1`"}"
& $iscc /Q '/DVersion=1.0.0' "/DStage=$stage" "/DOut=$w\www\setup" "$proto\windows\goofi.iss"
Say "iscc 1.0.0: exit=$LASTEXITCODE"
if ($LASTEXITCODE -ne 0) { Say 'refused: the setup was not built; no cycle can run'; exit 1 }
Copy-Item "$w\www\setup\*.exe" "$w\run\" -Force

$http = Start-Process python -ArgumentList '-m', 'http.server', '--bind', '127.0.0.1', '--directory', "$w\www", "$port" -PassThru -WindowStyle Hidden -RedirectStandardError "$w\http.err" -RedirectStandardOutput "$w\http.out"
foreach ($i in 1..40) { try { Invoke-WebRequest "$base/dist/" -UseBasicParsing -TimeoutSec 2 | Out-Null; break } catch { Start-Sleep -Milliseconds 250 } }
function Api([string]$method, [string]$path, [int]$p) {
    $text = (& curl.exe -s -m 30 -X $method "http://127.0.0.1:$p$path" 2>$null | Out-String).Trim()
    try { $text | ConvertFrom-Json } catch { $null }
}

# ---- the standard account, started by a password logon (CreateProcessWithLogonW) ----
$user = 'goofistd'
# 14 characters: a longer one makes `net user` ask a question that no one answers here.
$pw = 'Gp' + [guid]::NewGuid().ToString('N').Substring(0, 9) + '!a7'
$o = (& net.exe user $user $pw /add 2>&1 | Out-String)
Say "net user $user /add: exit=$LASTEXITCODE $(Clean $o); in Administrators: $([bool](& net.exe localgroup Administrators | Select-String -SimpleMatch $user))"
$cred = New-Object System.Management.Automation.PSCredential("$env:COMPUTERNAME\$user", (ConvertTo-SecureString $pw -AsPlainText -Force))
$script:n = 0
$script:envset = ''
function As-Start([string]$line) {
    $script:n++
    $n = $script:n
    $cmd = "$w\run\$n.cmd"
    Set-Content -Encoding ascii $cmd "@echo off`r`n$($script:envset)$line > `"$w\run\$n.out`" 2>&1`r`necho %ERRORLEVEL% > `"$w\run\$n.code`""
    $said = ''
    try { Start-Process cmd.exe -ArgumentList '/c', "`"$cmd`"" -Credential $cred -LoadUserProfile -WorkingDirectory "$w\run" -WindowStyle Hidden -ErrorAction Stop | Out-Null } catch { $said = "$_" }
    @{ n = $n; said = $said; at = Get-Date }
}
function As([string]$line, [int]$seconds = 120) {
    $s = As-Start $line
    if ($s.said) { return @{ code = 'refused'; out = $s.said } }
    $deadline = (Get-Date).AddSeconds($seconds)
    while (-not (Test-Path "$w\run\$($s.n).code") -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
    if (-not (Test-Path "$w\run\$($s.n).code")) {
        Get-CimInstance Win32_Process | Where-Object { $_.CreationDate -ge $s.at -and ($_.CommandLine -and $_.CommandLine.Contains("$w\run")) } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        return @{ code = "no end in $seconds s"; out = (Get-Content "$w\run\$($s.n).out" -Raw -ErrorAction SilentlyContinue) }
    }
    Start-Sleep -Milliseconds 300
    @{ code = [int64]((Get-Content "$w\run\$($s.n).code" | Out-String).Trim()); out = (Get-Content "$w\run\$($s.n).out" -Raw) }
}
$who = As 'whoami' 60
$grp = As 'whoami /groups /fo csv /nh' 60
$il = ($grp.out -split "`r?`n" | Where-Object { $_ -match 'Mandatory Label' }) -join ''
Say "a process of the account: whoami exit=$($who.code) $(Clean $who.out); integrity: $il; Administrators: $(if ($grp.out -match 'S-1-5-32-544') { 'present' } else { 'absent' })"
if ($who.code -ne 0 -or $who.out -notmatch $user) {
    Say 'no process of the standard account could be started: nothing is measured'
    Stop-Process -Id $http.Id -Force -ErrorAction SilentlyContinue
    & net.exe user $user /delete | Out-Null
    exit 1
}
$sid = (New-Object Security.Principal.NTAccount($user)).Translate([Security.Principal.SecurityIdentifier]).Value
$prof = (Get-CimInstance Win32_UserProfile | Where-Object { $_.SID -eq $sid }).LocalPath
$dir = "$prof\AppData\Local\Programs\goofi"
# The harness only: CreateProcessWithLogonW passes the caller's environment block. A logon of the
# account sets these by itself.
$script:envset = "set `"USERPROFILE=$prof`"`r`nset `"LOCALAPPDATA=$prof\AppData\Local`"`r`nset `"APPDATA=$prof\AppData\Roaming`"`r`nset `"TEMP=$prof\AppData\Local\Temp`"`r`nset `"TMP=$prof\AppData\Local\Temp`"`r`n"
Say "the profile of $user is $prof; its install folder is $dir"

$gp = 28751
function Current { (Get-Content "$dir\current" -ErrorAction SilentlyContinue | Out-String).Trim() }
function Trees { (Get-ChildItem "$dir\versions" -Directory -ErrorAction SilentlyContinue | ForEach-Object Name) -join ',' }
function Procs { @(Get-CimInstance Win32_Process -Filter "Name='goofi.exe' OR Name='goofi-app.exe'") }
function Row($p) {
    $path = if ($p.ExecutablePath) { $p.ExecutablePath.Replace($dir, '') } else { '(no path)' }
    $born = if ($p.CreationDate) { $p.CreationDate.ToString('HH:mm:ss.fff') } else { '?' }
    "$($p.Name) pid=$($p.ProcessId) parent=$($p.ParentProcessId) born=$born $path"
}
function Rows($list) { if ($list) { (@($list | ForEach-Object { Row $_ })) -join ' | ' } else { 'none' } }
# The stop of windows.ps1, unchanged: one list of the processes, a kill of those that run from the
# install folder, two seconds. It answers what it saw, what it stopped and what was left.
# `$launcher`: it waits for the process of version 2.0.0 and stops the launcher alone.
function Stop-Std([bool]$launcher = $false) {
    if ($launcher) {
        $deadline = (Get-Date).AddSeconds(30)
        while ((Get-Date) -lt $deadline -and -not (@(Procs) | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$dir\versions\2.0.0") })) { Start-Sleep -Milliseconds 50 }
    }
    $at = Get-Date
    $seen = @(Procs)
    $mine = @($seen | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($dir) -and (-not $launcher -or $_.Name -eq 'goofi.exe') })
    $mine | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    $done = Get-Date
    Start-Sleep -Seconds 2
    $left = @(Procs)
    @{ at = $at; done = $done; seen = $seen; stopped = @($mine | ForEach-Object { $_.ProcessId }); left = $left }
}
function Serves([string]$version, [int]$seconds = 60) {
    $seen = ''
    $answered = $false
    # By the clock: a refused connection to the loopback takes seconds on these runners.
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) {
        $v = Api 'GET' '/api/version' $gp
        if ($v) { $seen = [string]$v.version }
        if ($seen -eq $version -and (Current) -eq $version -and -not (Test-Path "$dir\next.json")) { return $version }
        # The stop of this harness is a kill: it can end the first start of the version with no
        # record of its end. Then goofi starts the version before, and its page asks. The harness
        # answers as a user who wants the update: "Try again".
        if ($seen -and $seen -ne $version) {
            $st = Api 'GET' '/api/update/status' $gp
            if (-not $answered -and $st -and $st.unfinished -eq $version) {
                $answered = $true
                $script:askedNow++
                Say "    the page of $seen asks: $($st.question); the harness answers `"Try again`": $((Api 'POST' '/api/update/retry' $gp).ok)"
            }
        }
        # The trial was abandoned: the wait cannot end well. The caller reads the rest.
        if ($version -eq '2.0.0' -and (Test-Path "$dir\update-error.json") -and -not (Test-Path "$dir\next.json") -and (Current) -ne $version) { break }
        Start-Sleep -Milliseconds 250
    }
    "$seen(current=$(Current))"
}
function Log-From([int]$skip) { @(Get-Content "$dir\log\update.log" -ErrorAction SilentlyContinue | Select-Object -Skip $skip) }

$kept = 0
$lost = 0
$orphans = 0
$exposed = 0
$exposedLost = 0
$lostAt = @()
$asked = 0
$script:askedNow = 0
Say "==== $cycles cycles as the standard account ===="
foreach ($i in 1..$cycles) {
    Publish 'v1.0.0'
    $r = As "`"$w\run\goofi-1.0.0-setup.exe`" /SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART" 90
    if (-not (Test-Path "$dir\goofi.exe")) { Say "[cycle $i] setup exit=$($r.code): not installed; the cycle ends here"; $lostAt += "$i(setup)"; continue }
    As-Start "`"$dir\goofi.exe`" --port $gp" | Out-Null
    $l1 = $script:n
    $s1 = Serves '1.0.0' 30
    Publish 'v2.0.0'
    $chk = Api 'POST' '/api/update/check' $gp
    $ap = Api 'POST' '/api/update/apply' $gp
    $answered = Get-Date
    $c = "setup exit=$($r.code); serves $s1; button: check=$($chk.state) apply=$($ap.ok)"
    $st = Stop-Std $launcherOnly
    $orphan = $st.left.Count -gt 0
    if ($orphan) { $orphans++ }
    Say "    [cycle $i] the stop, $([int]($st.at - $answered).TotalMilliseconds) ms after apply answered, took $([int]($st.done - $st.at).TotalMilliseconds) ms; it saw: $(Rows $st.seen); it stopped: $($st.stopped -join ','); 2 s later: $(Rows $st.left)"
    $open = $orphan -and (Current) -ne '2.0.0' -and (Test-Path "$dir\next.json")
    if ($open) { $exposed++ }
    Say "    [cycle $i] before the second start: exposed=$open current=$(Current) next.json=$(Flat "$dir\next.json") ready=$(Flat "$dir\ready") run=$((Get-ChildItem "$dir\run" -ErrorAction SilentlyContinue | ForEach-Object Name) -join ',') trees=$(Trees)"
    Log-From 0 | ForEach-Object { Say "    [cycle $i] update.log (before): $_" }
    $logged = (Log-From 0).Count
    As-Start "`"$dir\goofi.exe`" --port $gp" | Out-Null
    $l2 = $script:n
    $script:askedNow = 0
    $s2 = Serves '2.0.0'
    if ($script:askedNow -gt 0) { $asked++ }
    if ($s2 -ne '2.0.0') {
        # Let the launcher end what it does (a tree that is in use leaves its name slowly).
        $deadline = (Get-Date).AddSeconds(40)
        while ((Get-Date) -lt $deadline -and -not (Test-Path "$w\run\$l2.code")) { Start-Sleep -Milliseconds 500 }
    }
    $v = Api 'GET' '/api/version' $gp
    $state = "serves $s2; now: api=$($v.version) current=$(Current) previous=$((Get-Content "$dir\previous" -ErrorAction SilentlyContinue | Out-String).Trim()) trees=$(Trees) next.json=$(Flat "$dir\next.json") ready=$(Flat "$dir\ready") update-error.json=$(Flat "$dir\update-error.json")"
    $ok = ($s2 -eq '2.0.0') -and (Test-Path "$dir\versions\2.0.0\goofi-app.exe") -and (Test-Path "$dir\versions\1.0.0\goofi-app.exe") -and ((Current) -eq '2.0.0')
    Log-From $logged | ForEach-Object { Say "    [cycle $i] update.log (after): $_" }
    Say "    [cycle $i] launcher 1 said: $(Clean ((Get-Content "$w\run\$l1.out" -ErrorAction SilentlyContinue | Out-String))) (exit $(Flat "$w\run\$l1.code"))"
    Say "    [cycle $i] launcher 2 said: $(Clean ((Get-Content "$w\run\$l2.out" -ErrorAction SilentlyContinue | Out-String))) (exit $(Flat "$w\run\$l2.code"))"
    Say "    [cycle $i] processes at the end: $(Rows (Procs)); staging: $((Get-ChildItem "$dir\staging" -ErrorAction SilentlyContinue | ForEach-Object Name) -join ',')"
    Stop-Std | Out-Null
    $u = As "`"$dir\unins000.exe`" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART" 90
    foreach ($k in 1..60) { if (-not (Test-Path $dir)) { break }; Start-Sleep -Milliseconds 500 }
    if ($ok) { $kept++ } else { $lost++; $lostAt += "$i"; if ($open) { $exposedLost++ } }
    Say "[cycle $i] $(if ($ok) { 'kept' } else { 'LOST' }) orphan=$orphan asked=$($script:askedNow); $c; $state; uninstall exit=$($u.code) folder=$(Test-Path $dir)"
}
Say "==== result ===="
Say "[cycles] $cycles cycles: kept $kept, LOST $lost (cycles: $($lostAt -join ',')); a process outlived the stop after apply in $orphans cycles; exposed (the launcher stopped before its commit, the new version alive): $exposed cycles, of which $exposedLost lost; the page asked about a first start that did not finish in $asked cycles, and the harness answered `"Try again`""
Stop-Std | Out-Null
& net.exe user $user /delete | Out-Null
Stop-Process -Id $http.Id -Force -ErrorAction SilentlyContinue
# A cycle that did not install kept no update: with `kept`, every cycle must keep it.
if ($env:TRIAL_EXPECT -eq 'kept' -and $kept -ne $cycles) { exit 1 }
exit 0
