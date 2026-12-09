# The Windows door, round 10.
#
#   DOORS_PART=user    the per-user Inno Setup installer, the button update and the uninstall, as a
#                      real local standard account (not in Administrators), five cycles; the
#                      installer for all users as the BROKEN control.
#   DOORS_PART=winget  the cause of the winget result on Windows on Arm: the windows that wait
#                      while ShellExecute does not return, and the zone of winget's download with
#                      two winget versions on one system.
#   DOORS_PART=icon    round 14: the Start menu entry as the account of the runner, five cycles
#                      (the page, a second start, the update and one version back, Quit, the
#                      commands in a terminal, the uninstall); a shortcut to goofi.exe open is
#                      the BROKEN control.
#
#   pwsh -File windows.ps1      (CARGO_TARGET_DIR holds the built prototype; RUNNER_TEMP is set;
#                               UPDATE_SRC names the source that was built, else ..\sac-probe\update)
#
# Round 12: the cycle also goes back one version by the op. DOORS_EXPECT=whole: the script ends
# with 1 unless each of the five cycles is the whole course.

$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
$here = $PSScriptRoot
$proto = (Resolve-Path $(if ($env:UPDATE_SRC) { $env:UPDATE_SRC } else { "$here\..\sac-probe\update" })).Path
if (-not $env:RUNNER_TEMP) { Write-Host 'refused: RUNNER_TEMP is not set; this script runs on a CI runner only'; exit 2 }
$part = $env:DOORS_PART
if ($part -notin 'user', 'winget', 'icon') { Write-Host 'DOORS_PART is user, winget or icon'; exit 2 }
$w = Join-Path $env:RUNNER_TEMP 'doors'
$target = $env:CARGO_TARGET_DIR
$port = 28800
$base = "http://127.0.0.1:$port"
$id = 'Goofi.Goofi'
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }

function Say([string]$text) { Write-Host $text }
function Step([string]$text) { Write-Host "$((Get-Date).ToString('HH:mm:ss')) $text" }
function Clean([string]$text) { ($text -replace '[^\x20-\x7E\r\n]', '' -split "`r?`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ -and $_ -notmatch '^[-\\|/ ]+$' -and $_ -notmatch '^[0-9.]+ [KM]B / ' }) -join ' / ' }
function Last([string]$text, [int]$n = 160) { $t = Clean $text; if ($t.Length -gt $n) { '...' + $t.Substring($t.Length - $n) } else { $t } }
function Hex($code) { if ($code -is [string]) { return $code }; '0x{0:X8}' -f ([int64]$code -band 0xFFFFFFFFL) }
function Five([string]$label, [scriptblock]$one) {
    $all = foreach ($i in 1..5) { $r = & $one $i; Say "    [$label $i] $r"; $r }
    $all | Group-Object | ForEach-Object { Say "[$label] x$($_.Count) $($_.Name)" }
    $script:last = @($all)
}
$script:bad = 0
# Each of the five courses of the last block matches the pattern.
function Must([string]$pattern) {
    $good = @($script:last | Where-Object { $_ -match $pattern }).Count
    if ($good -ne 5) { Say "    NOT AS IT MUST BE: $good of 5 courses with: $pattern"; $script:bad = 1 }
}

Remove-Item $w -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $w, "$w\www\dist", "$w\www\setup", "$w\rel", "$w\m", "$w\run", "$w\log" | Out-Null
# The processes of other accounts below write their output here.
& icacls.exe $w /grant '*S-1-1-0:(OI)(CI)F' /T /Q | Out-Null

Say "==== inventory ($part) ===="
$os = Get-CimInstance Win32_OperatingSystem
Say "system: $($os.Caption) $($os.Version) build $($os.BuildNumber), $arch"
$me = [Security.Principal.WindowsIdentity]::GetCurrent()
Say "this process: $($me.Name), administrator=$(([Security.Principal.WindowsPrincipal]$me).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)), session $((Get-Process -Id $PID).SessionId)"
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
$receipt = "{`"manager`": `"self`", `"channel`": `"stable`", `"manifest_url`": `"$base/dist/manifest.json`", `"arp_key`": `"goofi_is1`"}"
function Setup([string]$version, [string]$iss) {
    $stage = "$w\stage-$version"
    New-Item -ItemType Directory -Force "$stage\versions\$version" | Out-Null
    Copy-Item "$target\release\goofi.exe" "$stage\goofi.exe" -Force
    Copy-Item "$target\release\goofi-open.exe" "$stage\goofi-open.exe" -Force
    & tar.exe -xzf "$w\rel\v$version\goofi-$version-$platform.tar.gz" -C "$stage\versions\$version"
    Set-Content "$stage\install.json" $receipt
    & $iscc /Q "/DVersion=$version" "/DStage=$stage" "/DOut=$w\www\setup" $iss
    Say "iscc $version $(Split-Path $iss -Leaf): exit=$LASTEXITCODE"
}
Setup '1.0.0' "$proto\windows\goofi.iss"
# BROKEN for the no-administrator claim: the same installer, for all users, into Program Files.
$admIss = "$w\goofi-admin.iss"
(Get-Content "$proto\windows\goofi.iss" -Raw) -replace 'PrivilegesRequired=lowest', 'PrivilegesRequired=admin' -replace '\{localappdata\}\\Programs\\goofi', '{autopf}\goofi-admin' -replace 'AppId=goofi', 'AppId=goofi-admin' -replace 'OutputBaseFilename=goofi-', 'OutputBaseFilename=goofi-admin-' | Set-Content $admIss
Setup '1.0.0' $admIss
Copy-Item "$w\www\setup\*.exe" "$w\run\" -Force

$http = Start-Process python -ArgumentList '-m', 'http.server', '--bind', '127.0.0.1', '--directory', "$w\www", "$port" -PassThru -WindowStyle Hidden -RedirectStandardError "$w\log\http.err" -RedirectStandardOutput "$w\log\http.out"
foreach ($i in 1..40) { try { Invoke-WebRequest "$base/dist/" -UseBasicParsing -TimeoutSec 2 | Out-Null; break } catch { Start-Sleep -Milliseconds 250 } }
function Api([string]$method, [string]$path, [int]$p) {
    $text = (& curl.exe -s -m 30 -X $method "http://127.0.0.1:$p$path" 2>$null | Out-String).Trim()
    try { $text | ConvertFrom-Json } catch { $null }
}

# The windows of this desktop session.
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class Wins {
    delegate bool Proc(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] static extern bool EnumWindows(Proc f, IntPtr p);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr h, Proc f, IntPtr p);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    static string Text(IntPtr h) { var s = new StringBuilder(512); GetWindowText(h, s, 512); return s.ToString(); }
    static string Cls(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
    // The top-level windows of the given processes, with the texts of their child windows.
    public static List<string> Of(uint[] pids) {
        var all = new List<string>();
        var want = new HashSet<uint>(pids);
        EnumWindows((h, p) => {
            uint pid; GetWindowThreadProcessId(h, out pid);
            if (want.Contains(pid)) {
                var kids = new List<string>();
                EnumChildWindows(h, (c, q) => { var t = Text(c); if (t.Length > 0) kids.Add(Cls(c) + ":" + t); return true; }, IntPtr.Zero);
                all.Add(pid + " visible=" + IsWindowVisible(h) + " class=" + Cls(h) + " title=\"" + Text(h) + "\" children=[" + string.Join(" | ", kids) + "]");
            }
            return true;
        }, IntPtr.Zero);
        return all;
    }
    // Every visible top-level window with a title: what a user of this session would see.
    public static List<string> Visible() {
        var all = new List<string>();
        EnumWindows((h, p) => {
            if (IsWindowVisible(h)) { var t = Text(h); if (t.Length > 0) { uint pid; GetWindowThreadProcessId(h, out pid); all.Add(pid + " class=" + Cls(h) + " title=\"" + t + "\""); } }
            return true;
        }, IntPtr.Zero);
        return all;
    }
    // Every visible top-level window, titled or not: its handle, process, class and title.
    public static List<string> All() {
        var all = new List<string>();
        EnumWindows((h, p) => {
            if (IsWindowVisible(h)) { uint pid; GetWindowThreadProcessId(h, out pid); all.Add(h.ToInt64() + "|" + pid + "|" + Cls(h) + "|" + Text(h)); }
            return true;
        }, IntPtr.Zero);
        return all;
    }
}
'@

if ($part -eq 'user') {
    # ---- what can change outside the user's profile ----
    function Machine {
        $o = [ordered]@{}
        $o['HKLM uninstall keys'] = @(Get-ChildItem 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue | ForEach-Object { $_.PSChildName })
        $o['folders in Program Files, Program Files (x86), ProgramData'] = @(Get-ChildItem $env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramData -Directory -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
        $o['HKLM\SOFTWARE keys'] = @(Get-ChildItem HKLM:\SOFTWARE -ErrorAction SilentlyContinue | ForEach-Object { $_.PSChildName })
        $o['services'] = @(Get-Service -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
        $o['machine PATH'] = @([Environment]::GetEnvironmentVariable('Path', 'Machine') -split ';' | Where-Object { $_ })
        $o['firewall rules'] = @(Get-NetFirewallRule -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
        $o
    }
    function Changes($before, $after) {
        $n = 0
        foreach ($k in $before.Keys) {
            $d = Compare-Object @($before[$k] | Where-Object { $_ }) @($after[$k] | Where-Object { $_ })
            foreach ($x in $d) { $n++; Say "    $k $(if ($x.SideIndicator -eq '=>') { 'added' } else { 'removed' }): $($x.InputObject)" }
        }
        if ($n -eq 0) { Say '    no change' }
    }

    Say '==== a local standard account ===='
    $user = 'goofistd'
    # 14 characters: a longer one makes `net user` ask a question that no one answers here.
    $pw = 'Gp' + [guid]::NewGuid().ToString('N').Substring(0, 9) + '!a7'
    $o = (& net.exe user $user $pw /add 2>&1 | Out-String)
    Say "net user $user /add: exit=$LASTEXITCODE $(Clean $o)"
    $groups = (& net.exe user $user 2>&1 | Select-String 'Local Group Memberships' | Out-String).Trim() -replace '\s+', ' '
    Say "$user $groups; in Administrators: $([bool](& net.exe localgroup Administrators | Select-String -SimpleMatch $user))"
    $cred = New-Object System.Management.Automation.PSCredential("$env:COMPUTERNAME\$user", (ConvertTo-SecureString $pw -AsPlainText -Force))

    # One way to start a process as that account, chosen by a probe: a scheduled task with a
    # password logon, else Start-Process -Credential (CreateProcessWithLogonW).
    $script:n = 0
    $script:tasks = @()
    $script:envset = ''
    function As-Start([string]$line, [string]$way) {
        $script:n++
        $n = $script:n
        $cmd = "$w\run\$n.cmd"
        Set-Content -Encoding ascii $cmd "@echo off`r`n$($script:envset)$line > `"$w\run\$n.out`" 2>&1`r`necho %ERRORLEVEL% > `"$w\run\$n.code`""
        $said = ''
        if ($way -eq 'task') {
            $name = "doors-std-$n"
            $act = New-ScheduledTaskAction -Execute 'cmd.exe' -Argument "/c `"$cmd`""
            try {
                Register-ScheduledTask -TaskName $name -Action $act -User "$env:COMPUTERNAME\$user" -Password $pw -RunLevel Limited -Settings (New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Minutes 30) -AllowStartIfOnBatteries) -Force -ErrorAction Stop | Out-Null
                Start-ScheduledTask -TaskName $name -ErrorAction Stop
                $script:tasks += $name
            } catch { $said = "$_" }
        } else {
            try { Start-Process cmd.exe -ArgumentList '/c', "`"$cmd`"" -Credential $cred -LoadUserProfile -WorkingDirectory "$w\run" -WindowStyle Hidden -ErrorAction Stop | Out-Null } catch { $said = "$_" }
        }
        @{ n = $n; said = $said; at = Get-Date }
    }
    function As([string]$line, [int]$seconds = 120, [string]$way = $script:way) {
        $s = As-Start $line $way
        if ($s.said) { return @{ code = 'refused'; out = $s.said } }
        $deadline = (Get-Date).AddSeconds($seconds)
        while (-not (Test-Path "$w\run\$($s.n).code") -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
        if (-not (Test-Path "$w\run\$($s.n).code")) {
            # What the step left: by the command file it ran and by the account, by pid.
            Get-CimInstance Win32_Process | Where-Object { $_.CreationDate -ge $s.at -and ($_.CommandLine -and $_.CommandLine.Contains("$w\run")) } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
            return @{ code = "no end in $seconds s"; out = (Get-Content "$w\run\$($s.n).out" -Raw -ErrorAction SilentlyContinue) }
        }
        Start-Sleep -Milliseconds 300
        @{ code = [int64]((Get-Content "$w\run\$($s.n).code" | Out-String).Trim()); out = (Get-Content "$w\run\$($s.n).out" -Raw) }
    }
    $script:way = ''
    foreach ($try in 'task', 'credential') {
        $r = As 'whoami /groups /fo csv /nh' 45 $try
        $who = As 'whoami' 45 $try
        if ($try -eq 'task' -and $script:tasks) { $ti = Get-ScheduledTaskInfo -TaskName $script:tasks[-1] -ErrorAction SilentlyContinue; Say "    the task: state $((Get-ScheduledTask -TaskName $script:tasks[-1] -ErrorAction SilentlyContinue).State), last result $(Hex ([int64]$ti.LastTaskResult)), last run $($ti.LastRunTime)" }
        Say "way '$try': whoami exit=$($who.code) $(Clean $who.out)"
        if ($r.code -eq 0 -and $who.out -match $user) {
            $il = ($r.out -split "`r?`n" | Where-Object { $_ -match 'Mandatory Label' }) -join ''
            $adm = ($r.out -split "`r?`n" | Where-Object { $_ -match 'S-1-5-32-544' }) -join ''
            $usr = ($r.out -split "`r?`n" | Where-Object { $_ -match 'S-1-5-32-545' }) -join ''
            $p = As 'whoami /priv /fo csv /nh' 60 $try
            $priv = @($p.out -split "`r?`n" | Where-Object { $_ -match '^"Se' } | ForEach-Object { ($_ -split '","')[0].Trim('"') }) -join ' '
            Say "    groups: Users: $usr; Administrators: $(if ($adm) { $adm } else { 'absent' }); integrity: $il"
            Say "    privileges: $priv"
            if ($il -match 'Medium') { $script:way = $try; break }
        } else {
            Say "    refused: $(Last $r.out 300)"
        }
    }
    if (-not $script:way) {
        Say '[standard account] no process of the standard account could be started: the part is not run'
        Stop-Process -Id $http.Id -Force -ErrorAction SilentlyContinue
        & net.exe user $user /delete | Out-Null
        exit 0
    }
    Say "processes of $user are started by: $script:way"
    # The environment block is the caller's (LOCALAPPDATA names the admin's folder); the profile
    # of the account is loaded, and its folder is read from the profile list.
    $sid = (New-Object Security.Principal.NTAccount($user)).Translate([Security.Principal.SecurityIdentifier]).Value
    $prof = (Get-CimInstance Win32_UserProfile | Where-Object { $_.SID -eq $sid }).LocalPath
    $dir = "$prof\AppData\Local\Programs\goofi"
    # The harness only: CreateProcessWithLogonW passes the caller's environment block, so TEMP
    # names the admin's folder, which this account cannot write. This run tests whether that is why
    # setup ends with 1. A logon of the account sets these by itself.
    $script:envset = "set `"USERPROFILE=$prof`"`r`nset `"LOCALAPPDATA=$prof\AppData\Local`"`r`nset `"APPDATA=$prof\AppData\Roaming`"`r`nset `"TEMP=$prof\AppData\Local\Temp`"`r`nset `"TMP=$prof\AppData\Local\Temp`"`r`n"
    $t1 = As 'echo %TEMP%' 30
    $t2 = As 'echo probe > "%TEMP%\goofi-probe.txt" && del "%TEMP%\goofi-probe.txt"' 30
    Say "the account's TEMP: $(Clean $t1.out); it writes there: exit=$($t2.code)"
    Say "the profile of $user ($sid): $prof; its install folder: $dir"
    $mf = As "mkdir `"$env:ProgramFiles\goofi-probe-admin-test`"" 60
    Say "$user makes a folder in Program Files: exit=$($mf.code) $(Clean $mf.out)"
    $mr = As 'reg add HKLM\Software\goofi-probe-admin-test /f' 60
    Say "$user writes HKLM\Software: exit=$($mr.code) $(Clean $mr.out)"
    Remove-Item "$env:ProgramFiles\goofi-probe-admin-test" -Force -ErrorAction SilentlyContinue

    $gp = 28751
    function Current { (Get-Content "$dir\current" -ErrorAction SilentlyContinue | Out-String).Trim() }
    function Serves([string]$version, [int]$seconds = 60) {
        $seen = ''
        $answered = $false
        # By the clock: a refused connection to the loopback takes seconds on these runners.
        $deadline = (Get-Date).AddSeconds($seconds)
        while ((Get-Date) -lt $deadline) {
            $v = Api 'GET' '/api/version' $gp
            if ($v) { $seen = [string]$v.version }
            if ($seen -eq $version -and (Current) -eq $version -and -not (Test-Path "$dir\next.json")) { return $version }
            # The stop of this harness is a kill: it can end the first start of a version with no
            # record of its end. Then goofi starts the version before, and its page asks. The
            # harness answers as a user who wants the update: "Try again".
            if ($seen -and $seen -ne $version) {
                $st = Api 'GET' '/api/update/status' $gp
                if (-not $answered -and $st -and $st.unfinished -eq $version) {
                    $answered = $true
                    $script:asked++
                    Say "      the page of $seen asks: $($st.question); the harness answers `"Try again`": $((Api 'POST' '/api/update/retry' $gp).ok)"
                }
            }
            Start-Sleep -Milliseconds 250
        }
        "$seen(current=$(Current))"
    }
    $script:asked = 0
    function Waits { try { (Get-Content "$dir\next.json" -Raw -ErrorAction Stop | ConvertFrom-Json).version } catch { 'none' } }
    function Stop-Std {
        Get-CimInstance Win32_Process -Filter "Name='goofi.exe' OR Name='goofi-app.exe'" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($dir) } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 2
    }
    function Shown { $q = As 'reg query HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\goofi_is1 /v DisplayVersion' 60; if ($q.code -eq 0) { ((Clean $q.out) -split ' ')[-1] } else { 'no-key' } }
    $m0 = Machine

    Say '==== the per-user installer as the standard account (5 cycles) ===='
    Five 'standard account' {
        param($i)
        Stop-Std
        Publish 'v1.0.0'
        $r = As "`"$w\run\goofi-1.0.0-setup.exe`" /SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG=`"$w\run\setup-$i.log`"" 90
        if ($i -eq 1 -and $r.code -ne 0) { Get-Content "$w\run\setup-$i.log" -ErrorAction SilentlyContinue | Select-Object -Last 8 | ForEach-Object { Say "      setup log: $_" } }
        $c = "setup exit=$($r.code) folder=$(Test-Path "$dir\goofi.exe") HKLM-key=$(Test-Path 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\goofi_is1') shown=$(Shown)"
        if (-not (Test-Path "$dir\goofi.exe")) { return "$c; not installed: the cycle ends here" }
        As-Start "`"$dir\goofi.exe`" --port $gp" $script:way | Out-Null
        $c += "; serves $(Serves '1.0.0' 30)"
        Publish 'v2.0.0'
        $chk = Api 'POST' '/api/update/check' $gp
        $ap = Api 'POST' '/api/update/apply' $gp
        $c += "; button: check=$($chk.state) apply=$($ap.ok)"
        Stop-Std
        As-Start "`"$dir\goofi.exe`" --port $gp" $script:way | Out-Null
        $ln = $script:n
        $c += ", serves $(Serves '2.0.0'), previous=$((Get-Content "$dir\previous" -ErrorAction SilentlyContinue | Out-String).Trim()) trees=$((Get-ChildItem "$dir\versions" -Directory -ErrorAction SilentlyContinue | ForEach-Object Name) -join ',') shown=$(Shown)"
        if (-not (Test-Path "$dir\versions\2.0.0")) {
            Say "      cycle $i, 2.0.0 not kept: update-error.json: $((Get-Content "$dir\update-error.json" -ErrorAction SilentlyContinue | Out-String) -replace '\s+', ' ')"
            Get-Content "$dir\log\update.log" -ErrorAction SilentlyContinue | Select-Object -Last 8 | ForEach-Object { Say "      update.log: $_" }
            Say "      the launcher said: $(Clean ((Get-Content "$w\run\$ln.out" -ErrorAction SilentlyContinue | Out-String)))"
        }
        $owner = (Get-Process -Name goofi-app -IncludeUserName -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($dir) } | Select-Object -First 1).UserName
        $c += " runs as $owner"
        # One version back by the op: the stop and the start of the harness, as after the update.
        $rb = Api 'POST' '/api/update/rollback' $gp
        Stop-Std
        As-Start "`"$dir\goofi.exe`" --port $gp" $script:way | Out-Null
        $c += "; rollback=$($rb.ok), serves $(Serves '1.0.0'), previous=$((Get-Content "$dir\previous" -ErrorAction SilentlyContinue | Out-String).Trim()) trees=$((Get-ChildItem "$dir\versions" -Directory -ErrorAction SilentlyContinue | ForEach-Object Name) -join ',') shown=$(Shown)"
        if ((Current) -ne '1.0.0') {
            Say "      cycle $i, not back on 1.0.0: next.json: $((Get-Content "$dir\next.json" -ErrorAction SilentlyContinue | Out-String) -replace '\s+', ' ') update-error.json: $((Get-Content "$dir\update-error.json" -ErrorAction SilentlyContinue | Out-String) -replace '\s+', ' ')"
            Get-Content "$dir\log\update.log" -ErrorAction SilentlyContinue | Select-Object -Last 8 | ForEach-Object { Say "      update.log: $_" }
            Say "      the launcher said: $(Clean ((Get-Content "$w\run\$($script:n).out" -ErrorAction SilentlyContinue | Out-String)))"
        }
        Stop-Std
        $u = As "`"$dir\unins000.exe`" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART" 90
        foreach ($k in 1..60) { if (-not (Test-Path $dir)) { break }; Start-Sleep -Milliseconds 500 }
        $left = @(Get-ChildItem $dir -Recurse -File -ErrorAction SilentlyContinue)
        $c += "; uninstall exit=$($u.code) folder=$(Test-Path $dir) files-left=$($left.Count) shown=$(Shown)"
        $c
    }
    Must '^setup exit=0 folder=True HKLM-key=False shown=1\.0\.0; serves 1\.0\.0; button: check=available apply=True, serves 2\.0\.0, previous=1\.0\.0 trees=1\.0\.0,2\.0\.0 shown=2\.0\.0 runs as \S+\\goofistd; rollback=True, serves 1\.0\.0, previous=2\.0\.0 trees=1\.0\.0,2\.0\.0 shown=1\.0\.0; uninstall exit=0 folder=False files-left=0 shown=no-key$'
    Five 'BROKEN admin setup, standard account' {
        param($i)
        $r = As "`"$w\run\goofi-admin-1.0.0-setup.exe`" /SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART" 90
        $c = "goofi-admin-1.0.0-setup.exe: exit=$($r.code) folder=$(Test-Path "${env:ProgramFiles(x86)}\goofi-admin") said: $(Last $r.out 100)"
        if (Test-Path "${env:ProgramFiles(x86)}\goofi-admin\unins000.exe") { Start-Process "${env:ProgramFiles(x86)}\goofi-admin\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait | Out-Null }
        $c
    }
    Say "the page asked about a first start that did not finish $($script:asked) times in the cycles above; each time the harness answered `"Try again`""
    # A version waits: the command line staged it while goofi serves the version before. A second
    # start on the port is refused and judges nothing, the setup of the installed version changes
    # nothing, and the cancel of the user removes the version that waits.
    Five 'a version waits: a second start, the setup again, the cancel' {
        param($i)
        Stop-Std
        Publish 'v1.0.0'
        $r = As "`"$w\run\goofi-1.0.0-setup.exe`" /SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART" 90
        if (-not (Test-Path "$dir\goofi.exe")) { return "setup exit=$($r.code): not installed; the cycle ends here" }
        As-Start "`"$dir\goofi.exe`" --port $gp" $script:way | Out-Null
        $c = "setup exit=$($r.code); serves $(Serves '1.0.0' 30)"
        Publish 'v2.0.0'
        $a = As "`"$dir\goofi.exe`" update apply" 120
        $c += "; apply exit=$($a.code) waits=$(Waits)"
        $s = As "`"$dir\goofi.exe`" --port $gp" 60
        $c += "; a second start on the port: exit=$($s.code) says that goofi runs there=$([bool]($s.out -match 'already runs there')) waits=$(Waits)"
        Stop-Std
        Publish 'v1.0.0'
        $r2 = As "`"$w\run\goofi-1.0.0-setup.exe`" /SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART" 90
        $c += "; the setup again: exit=$($r2.code) waits=$(Waits) current=$(Current)"
        $x = As "`"$dir\goofi.exe`" update cancel" 60
        $reason = try { (Get-Content "$dir\update-error.json" -Raw -ErrorAction Stop | ConvertFrom-Json).kind } catch { 'none' }
        $c += "; cancel exit=$($x.code) waits=$(Waits) tree=$(Test-Path "$dir\versions\2.0.0") reason=$reason"
        if ($x.code -ne 0) { Say "      cycle $i, the cancel said: $(Clean $x.out)" }
        As-Start "`"$dir\goofi.exe`" --port $gp" $script:way | Out-Null
        $c += "; the next start serves $(Serves '1.0.0' 30)"
        Stop-Std
        $u = As "`"$dir\unins000.exe`" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART" 90
        foreach ($k in 1..60) { if (-not (Test-Path $dir)) { break }; Start-Sleep -Milliseconds 500 }
        $c += "; uninstall exit=$($u.code) folder=$(Test-Path $dir)"
        $c
    }
    Must '^setup exit=0; serves 1\.0\.0; apply exit=0 waits=2\.0\.0; a second start on the port: exit=69 says that goofi runs there=True waits=2\.0\.0; the setup again: exit=0 waits=2\.0\.0 current=1\.0\.0; cancel exit=0 waits=none tree=False reason=cancelled; the next start serves 1\.0\.0; uninstall exit=0 folder=False$'
    Say '==== machine-wide places: before the first cycle, after the last ===='
    Changes $m0 (Machine)
    foreach ($t in $script:tasks) { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
    Stop-Std
    & net.exe user $user /delete | Out-Null
}

if ($part -eq 'winget') {
    $appDir = Join-Path $env:LOCALAPPDATA 'Programs\goofi'
    function Tree-Pids([int]$root) {
        $procs = Get-CimInstance Win32_Process
        $set = @($root)
        do { $n = $set.Count; $set = @($set + @($procs | Where-Object { $set -contains $_.ParentProcessId } | ForEach-Object { [int]$_.ProcessId })) | Sort-Object -Unique } while ($set.Count -gt $n)
        $set
    }
    function Remove-Goofi { if (Test-Path "$appDir\unins000.exe") { Start-Process "$appDir\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait | Out-Null; foreach ($k in 1..40) { if (-not (Test-Path $appDir)) { break }; Start-Sleep -Milliseconds 500 } } }

    Say '==== a. the windows that wait while ShellExecute of the installer does not return ===='
    Say "visible windows with a title before: $((([Wins]::Visible()) | Select-Object -First 8) -join ' ; ')"
    $script:dialog = @{}
    function Zone-Run([string]$zone, [int]$i) {
        $f = "$w\zone\goofi-1.0.0-setup-$zone.exe"
        New-Item -ItemType Directory -Force "$w\zone" | Out-Null
        Copy-Item "$w\www\setup\goofi-1.0.0-setup.exe" $f -Force
        Set-Content -Path $f -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=$zone`r`nHostUrl=$base/setup/goofi-1.0.0-setup.exe"
        $cmd = "`$p = Start-Process -FilePath '$f' -ArgumentList '/SP-','/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART' -PassThru; `$p.WaitForExit(); exit `$p.ExitCode"
        $sh = Start-Process -FilePath pwsh -ArgumentList '-NoProfile', '-Command', $cmd -PassThru
        $null = $sh.Handle
        $ended = $sh.WaitForExit(20000)
        $c = "ZoneId=$zone`: "
        if ($ended) { $c += "exit=$($sh.ExitCode)" }
        else {
            $pids = @(Tree-Pids $sh.Id)
            $wins = @([Wins]::Of([uint32[]]$pids))
            $names = @($pids | ForEach-Object { (Get-Process -Id $_ -ErrorAction SilentlyContinue).ProcessName }) -join ','
            $c += "ShellExecute did not return in 20 s; processes: $names; top-level windows of them: $($wins.Count)"
            if ($i -eq 1) { $wins | ForEach-Object { Say "      window: $_" }; Say "      visible windows with a title: $((([Wins]::Visible()) | Select-Object -First 10) -join ' ; ')" }
            $c += "; titles: $((@($wins | ForEach-Object { if ($_ -match 'title="([^"]*)"') { $Matches[1] } }) | Sort-Object -Unique) -join ',')"
            foreach ($p in ($pids | Sort-Object -Descending)) { Stop-Process -Id $p -Force -ErrorAction SilentlyContinue }
        }
        Remove-Goofi
        "$c folder-after=$(Test-Path "$appDir\goofi.exe")"
    }
    Five 'ShellExecute, ZoneId=2' { param($i) Zone-Run '2' $i }
    Five 'ShellExecute, ZoneId=3' { param($i) Zone-Run '3' $i }

    Say '==== b. the zone of the file winget downloads, with two winget versions ===='
    Install-Module -Name Microsoft.WinGet.Client -Force -Scope CurrentUser -Repository PSGallery -AllowClobber 2>&1 | Out-Null
    Import-Module Microsoft.WinGet.Client
    function Winget-Path { $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User'); (Get-Command winget -ErrorAction SilentlyContinue).Source }
    function Use-Winget([string]$version) {
        $t0 = Get-Date
        $o = if ($version -eq 'latest') { Repair-WinGetPackageManager -Latest -Force 2>&1 } else { Repair-WinGetPackageManager -Version $version -Force 2>&1 }
        $wg = Winget-Path
        $v = if ($wg) { (& $wg --version 2>&1 | Out-String).Trim() } else { 'absent' }
        Say "Repair-WinGetPackageManager $version ($([int]((Get-Date) - $t0).TotalSeconds) s): $(Last ($o | Out-String) 200); winget --version: $v; App Installer $((Get-AppxPackage Microsoft.DesktopAppInstaller).Version)"
        if ($wg) {
            $s = (& $wg settings --enable LocalManifestFiles 2>&1 | Out-String)
            Say "    TEST ONLY: winget settings --enable LocalManifestFiles: exit=$(Hex $LASTEXITCODE) $(Last $s 80)"
            & $wg list --accept-source-agreements --disable-interactivity --count 1 2>&1 | Out-Null
        }
        @{ path = $wg; version = $v }
    }
    $sha = (Get-FileHash "$w\www\setup\goofi-1.0.0-setup.exe" -Algorithm SHA256).Hash
    New-Item -ItemType Directory -Force "$w\m\1.0.0" | Out-Null
    $mv = 'ManifestVersion: 1.10.0'
    Set-Content "$w\m\1.0.0\$id.yaml" "PackageIdentifier: $id`nPackageVersion: 1.0.0`nDefaultLocale: en-US`nManifestType: version`n$mv"
    Set-Content "$w\m\1.0.0\$id.locale.en-US.yaml" "PackageIdentifier: $id`nPackageVersion: 1.0.0`nPackageLocale: en-US`nPublisher: goofi`nPackageName: goofi`nLicense: AGPL-3.0-only`nShortDescription: Real-time node-based platform.`nManifestType: defaultLocale`n$mv"
    Set-Content "$w\m\1.0.0\$id.installer.yaml" "PackageIdentifier: $id`nPackageVersion: 1.0.0`nInstallerType: inno`nScope: user`nRequireExplicitUpgrade: true`nProductCode: goofi_is1`nInstallers:`n  - Architecture: $arch`n    InstallerUrl: $base/setup/goofi-1.0.0-setup.exe`n    InstallerSha256: $sha`nManifestType: installer`n$mv"
    # TEST ONLY, as in round 9: the loopback server in the user's Trusted Sites zone.
    $zm = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings\ZoneMap\Ranges\DoorsProbe'
    New-Item -Path $zm -Force | Out-Null
    New-ItemProperty -Path $zm -Name ':Range' -Value '127.0.0.1' -Force | Out-Null
    New-ItemProperty -Path $zm -Name 'http' -Value 2 -PropertyType DWord -Force | Out-Null
    $zq = (& powershell.exe -NoProfile -Command "[System.Security.Policy.Zone]::CreateFromUrl('$base/setup/goofi-1.0.0-setup.exe').SecurityZone" 2>&1 | Out-String).Trim()
    Say "TEST ONLY: 127.0.0.1 (http) in Trusted Sites; urlmon maps the installer URL to: $zq"

    function WG-Run([string]$wg, [int]$i) {
        Remove-Goofi
        Remove-Item "$env:TEMP\WinGet\$id.1.0.0" -Recurse -Force -ErrorAction SilentlyContinue
        $t0 = Get-Date
        $p = Start-Process -FilePath $wg -ArgumentList 'install', '--manifest', "$w\m\1.0.0", '--scope', 'user', '--silent', '--accept-package-agreements', '--accept-source-agreements', '--disable-interactivity' -PassThru -WindowStyle Hidden -RedirectStandardOutput "$w\log\wg-$i.out"
        $null = $p.Handle
        $deadline = (Get-Date).AddSeconds(40)
        $zone = 'never seen'
        $file = "$env:TEMP\WinGet\$id.1.0.0\goofi-1.0.0-setup.exe"
        while (-not $p.HasExited -and (Get-Date) -lt $deadline) {
            if (Test-Path $file) { $z = (Get-Content -Path $file -Stream Zone.Identifier -ErrorAction SilentlyContinue) -join ' '; $zone = if ($z) { ($z -replace '.*ZoneId=(\d).*', 'ZoneId=$1') } else { 'none' } }
            Start-Sleep -Milliseconds 100
        }
        $c = "winget install: "
        if ($p.HasExited) { $c += "exit=$(Hex $p.ExitCode)"; if ($i -eq 1 -and $p.ExitCode -ne 0) { Say "      winget said: $(Last (Get-Content "$w\log\wg-$i.out" -Raw) 300)" } }
        else {
            $pids = @(Tree-Pids $p.Id)
            $names = @($pids | ForEach-Object { (Get-Process -Id $_ -ErrorAction SilentlyContinue).ProcessName }) -join ','
            $wins = @([Wins]::Of([uint32[]]$pids))
            $c += "no end in 40 s; processes: $names; titles: $((@($wins | ForEach-Object { if ($_ -match 'title="([^"]*)"') { $Matches[1] } }) | Sort-Object -Unique) -join ',')"
            if ($i -eq 1) {
                $wins | ForEach-Object { Say "      window: $_" }
                Say "      winget said: $(Last (Get-Content "$w\log\wg-$i.out" -Raw) 300)"
                # Windows of any process that started with this install (a prompt can belong to another process).
                $new = @(Get-CimInstance Win32_Process | Where-Object { $_.CreationDate -ge $t0 } | ForEach-Object { [uint32]$_.ProcessId })
                [Wins]::Of([uint32[]]$new) | Where-Object { $_ -match 'visible=True' } | ForEach-Object { Say "      new window: $_ ($((Get-Process -Id ([int]($_ -split ' ')[0]) -ErrorAction SilentlyContinue).ProcessName))" }
                Say "      visible windows with a title: $((([Wins]::Visible()) | Select-Object -First 12) -join ' ; ')"
            }
            $vis = @([Wins]::Visible() | Where-Object { $_ -notmatch 'hosted-compute-agent|Program Manager|wsl.exe|System Properties|Microsoft account|pwsh.exe' })
            $c += "; other visible windows: $((@($vis | ForEach-Object { if ($_ -match 'title="([^"]*)"') { $Matches[1] } }) | Sort-Object -Unique) -join ',')"
            foreach ($q in ($pids | Sort-Object -Descending)) { Stop-Process -Id $q -Force -ErrorAction SilentlyContinue }
        }
        $c += "; zone of the download, last seen: $zone; installed=$(Test-Path "$appDir\goofi.exe")"
        Remove-Goofi
        $c
    }
    $first = Winget-Path
    $firstVersion = if ($first) { (& $first --version 2>&1 | Out-String).Trim() } else { 'absent' }
    Say "winget on this image: $firstVersion"
    if ($first) {
        $s = (& $first settings --enable LocalManifestFiles 2>&1 | Out-String)
        Say "    TEST ONLY: winget settings --enable LocalManifestFiles: exit=$(Hex $LASTEXITCODE) $(Last $s 80)"
        & $first list --accept-source-agreements --disable-interactivity --count 1 2>&1 | Out-Null
        Five "winget $firstVersion on $arch (the image's)" { param($i) WG-Run $first $i }
    }
    # The other version on the same system: the latest on windows-2025, 1.11.510 on Windows on Arm.
    $other = if ($arch -eq 'x64') { 'latest' } elseif ($first) { '1.11.510' } else { 'latest' }
    $b = Use-Winget $other
    if ($b.path -and $b.version -ne $firstVersion) { Five "winget $($b.version) on $arch" { param($i) WG-Run $b.path $i } }
    else { Say "[winget $other on $arch] not measured: the repair left $($b.version)" }
    if ($arch -ne 'x64' -and -not $first) {
        $c = Use-Winget '1.11.510'
        if ($c.path -and $c.version -ne $b.version) { Five "winget $($c.version) on $arch" { param($i) WG-Run $c.path $i } }
        else { Say "[winget 1.11.510 on $arch] not measured: the repair left $($c.version)" }
    }
    Remove-Item $zm -Recurse -ErrorAction SilentlyContinue
}

# Round 14: the Start menu entry, as the account of the runner in its desktop session. The chain
# from the click to the page: Explorer runs the shortcut through ShellExecuteEx; the shortcut
# names goofi-open.exe, a program of the GUI subsystem, so the system gives it no console; it
# starts the launcher goofi.exe (a console program) with CREATE_NO_WINDOW, so the launcher has a
# console with no window, and the version inherits it; the version opens the page through
# ShellExecuteW, and Edge reads it. Start-Process of the .lnk is the same ShellExecuteEx call.
if ($part -eq 'icon') {
    $appDir = Join-Path $env:LOCALAPPDATA 'Programs\goofi'
    $lnk = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\goofi.lnk'
    $ip = 8700
    $t0 = Get-Date
    $shell = New-Object -ComObject WScript.Shell
    # The Subsystem field of the optional header of a PE file: 2 is GUI, 3 is console.
    function Subsystem([string]$f) {
        if (-not (Test-Path $f)) { return 'absent' }
        $b = [IO.File]::ReadAllBytes($f)
        $s = [BitConverter]::ToUInt16($b, [BitConverter]::ToInt32($b, 0x3C) + 24 + 68)
        switch ($s) { 2 { 'GUI' } 3 { 'console' } default { "$s" } }
    }
    function Ours { @(Get-CimInstance Win32_Process -Filter "Name='goofi.exe' OR Name='goofi-app.exe' OR Name='goofi-open.exe'" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($appDir) }) }
    function Sweep { Ours | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue } }
    function Current { (Get-Content "$appDir\current" -ErrorAction SilentlyContinue | Out-String).Trim() }
    function Reads { $v = Api 'GET' '/api/seen' $ip; if ($v) { @($v.seen).Count } else { 0 } }
    # The visible windows that were not there before, of any process but the browser; polled
    # while a step runs, so a window that shows for an instant is counted too.
    $script:before = @{}
    $script:fresh = @{}
    function Mark { $script:before = @{}; foreach ($x in [Wins]::All()) { $script:before[($x -split '\|')[0]] = 1 }; $script:fresh = @{} }
    function Look {
        foreach ($x in [Wins]::All()) {
            $f = $x -split '\|', 4
            if ($script:before.ContainsKey($f[0]) -or $script:fresh.ContainsKey($f[0])) { continue }
            $name = (Get-Process -Id ([int]$f[1]) -ErrorAction SilentlyContinue).ProcessName
            if ($name -eq 'msedge') { continue }
            $script:fresh[$f[0]] = "$name/$($f[2])"
        }
    }
    # A console window names the process attached to it; a terminal hosts it in its own process.
    $script:mine = 'goofi', 'goofi-open', 'goofi-app', 'conhost', 'OpenConsole', 'WindowsTerminal'
    function Fresh { $all = @($script:fresh.Values | Where-Object { $script:mine -contains ($_ -split '/')[0] } | Sort-Object -Unique); if ($all.Count) { $all -join ',' } else { 'none' } }
    function Others { $all = @($script:fresh.Values | Where-Object { $script:mine -notcontains ($_ -split '/')[0] } | Sort-Object -Unique); if ($all.Count) { $all -join ',' } else { 'none' } }
    function Poll([scriptblock]$done, [int]$seconds = 60) {
        $deadline = (Get-Date).AddSeconds($seconds)
        while ((Get-Date) -lt $deadline) { Look; if (& $done) { Look; return $true }; Start-Sleep -Milliseconds 100 }
        $false
    }
    function Serves([string]$version) {
        $ok = Poll { $v = Api 'GET' '/api/version' $ip; $v -and $v.version -eq $version -and (Current) -eq $version -and -not (Test-Path "$appDir\next.json") }
        if ($ok) { $version } else { "$((Api 'GET' '/api/version' $ip).version)(current=$(Current))" }
    }
    function Read-Times([int]$n) { [void](Poll { (Reads) -ge $n } 30); Reads }
    function Gone { if (Poll { -not (Ours) -and -not (Api 'GET' '/api/version' $ip) } 60) { 'gone' } else { "left: $((Ours | ForEach-Object Name) -join ',')" } }
    function Terminal([string]$words) { $o = (& "$appDir\goofi.exe" $words.Split(' ') 2>&1 | Out-String); "exit=$LASTEXITCODE $(Clean $o)" }

    Say '==== the Start menu entry (5 cycles) ===='
    Five 'Start menu entry' {
        param($i)
        Sweep
        Publish 'v1.0.0'
        $p = Start-Process "$w\run\goofi-1.0.0-setup.exe" -ArgumentList '/SP-', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
        $sc = $shell.CreateShortcut($lnk)
        $c = "setup exit=$($p.ExitCode); goofi.exe=$(Subsystem "$appDir\goofi.exe") goofi-open.exe=$(Subsystem "$appDir\goofi-open.exe") unins000.exe=$(Subsystem "$appDir\unins000.exe"); the shortcut runs $(Split-Path $sc.TargetPath -Leaf) '$($sc.Arguments)'"
        Mark
        Start-Process $lnk
        $c += "; click: serves $(Serves '1.0.0') console=$((Api 'GET' '/api/version' $ip).console) page read $(Read-Times 1)"
        Start-Process $lnk
        $n = Read-Times 2
        [void](Poll { @(Ours | Where-Object Name -ne 'goofi-app.exe').Count -eq 1 } 20)
        $c += "; second click: page read $n, processes $((Ours | ForEach-Object Name | Sort-Object) -join ',')"
        Publish 'v2.0.0'
        $c += "; button: check=$((Api 'POST' '/api/update/check' $ip).state) apply=$((Api 'POST' '/api/update/apply' $ip).ok), serves $(Serves '2.0.0') console=$((Api 'GET' '/api/version' $ip).console)"
        $c += "; rollback=$((Api 'POST' '/api/update/rollback' $ip).ok), serves $(Serves '1.0.0') console=$((Api 'GET' '/api/version' $ip).console)"
        $c += "; Quit from the page: $((Api 'POST' '/api/quit' $ip).ok), $(Gone)"
        Start-Process $lnk
        $c += "; click: serves $(Serves '1.0.0') page read $(Read-Times 1)"
        $c += "; new windows of goofi or a console host: $(Fresh)"
        if ((Others) -ne 'none') { Say "      cycle $i, new windows of other processes (not goofi's): $(Others)" }
        $help = Terminal 'help'
        $c += "; goofi help: $(if ($help -match '^exit=0 .*goofi quit') { 'exit=0, names goofi quit' } else { $help })"
        $st = Terminal 'update status'
        $c += "; goofi update status: $(if ($st -match '^exit=0 .*"ok":true') { 'exit=0, ok' } else { $st })"
        $q = Terminal 'quit'
        $c += "; goofi quit: $(if ($q -match '^exit=0 .*"ok":true') { 'exit=0 ok' } else { $q }), $(Gone)"
        $u = Start-Process "$appDir\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
        [void](Poll { -not (Test-Path $appDir) } 30)
        $c += "; uninstall exit=$($u.ExitCode) folder=$(Test-Path $appDir) shortcut=$(Test-Path $lnk)"
        Sweep
        $c
    }
    Must "^setup exit=0; goofi\.exe=console goofi-open\.exe=GUI unins000\.exe=GUI; the shortcut runs goofi-open\.exe ''; click: serves 1\.0\.0 console=hidden page read 1; second click: page read 2, processes (goofi-app\.exe,goofi\.exe|goofi\.exe,goofi-app\.exe); button: check=available apply=True, serves 2\.0\.0 console=hidden; rollback=True, serves 1\.0\.0 console=hidden; Quit from the page: True, gone; click: serves 1\.0\.0 page read 1; new windows of goofi or a console host: none; goofi help: exit=0, names goofi quit; goofi update status: exit=0, ok; goofi quit: exit=0 ok, gone; uninstall exit=0 folder=False shortcut=False$"
    # BROKEN: a shortcut to the console program itself, `goofi.exe open`.
    Five 'BROKEN shortcut to goofi.exe open' {
        param($i)
        Sweep
        Publish 'v1.0.0'
        $p = Start-Process "$w\run\goofi-1.0.0-setup.exe" -ArgumentList '/SP-', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
        $bad = "$w\goofi-console.lnk"
        $sc = $shell.CreateShortcut($bad)
        $sc.TargetPath = "$appDir\goofi.exe"
        $sc.Arguments = 'open'
        $sc.WorkingDirectory = $appDir
        $sc.Save()
        Mark
        Start-Process $bad
        $c = "setup exit=$($p.ExitCode); click: serves $(Serves '1.0.0') console=$((Api 'GET' '/api/version' $ip).console) page read $(Read-Times 1)"
        $c += "; new windows of goofi or a console host: $(Fresh)"
        if ((Others) -ne 'none') { Say "      cycle $i, new windows of other processes (not goofi's): $(Others)" }
        $c += "; Quit: $((Api 'POST' '/api/quit' $ip).ok), $(Gone)"
        $u = Start-Process "$appDir\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
        $c += "; uninstall exit=$($u.ExitCode)"
        Sweep
        $c
    }
    Must '^setup exit=0; click: serves 1\.0\.0 console=\S+ page read 1; new windows of goofi or a console host: \S*(ConsoleWindowClass|CASCADIA_HOSTING_WINDOW_CLASS)'
    # The browser windows that the clicks opened, by pid.
    Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" | Where-Object { $_.CreationDate -ge $t0 } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

Stop-Process -Id $http.Id -Force -ErrorAction SilentlyContinue
if ($env:DOORS_EXPECT -eq 'whole') { exit $script:bad }
