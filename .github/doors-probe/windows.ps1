# The Windows door, measured: the per-user Inno Setup installer of the update prototype, a local
# winget manifest, winget install, start, the update through the button's HTTP call, what winget
# then lists and offers, winget uninstall; five cycles; broken variants; machine-wide places
# before and after; the installer run by a process with no administrator right.
#
#   pwsh -File windows.ps1      (CARGO_TARGET_DIR holds the built prototype; RUNNER_TEMP is set)

$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
$here = $PSScriptRoot
$proto = (Resolve-Path "$here\..\sac-probe\update").Path
if (-not $env:RUNNER_TEMP) { Write-Host 'refused: RUNNER_TEMP is not set; this script runs on a CI runner only'; exit 2 }
$w = Join-Path $env:RUNNER_TEMP 'doors'
$target = $env:CARGO_TARGET_DIR
$port = 28800
$gport = 28731
$base = "http://127.0.0.1:$port"
$id = 'Goofi.Goofi'
$arpKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\goofi_is1'
$appDir = Join-Path $env:LOCALAPPDATA 'Programs\goofi'
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }

function Say([string]$text) { Write-Host $text }
function Step([string]$text) { Write-Host "$((Get-Date).ToString('HH:mm:ss')) $text" }
function Clean([string]$text) { ($text -replace '[^\x20-\x7E\r\n]', '' -split "`r?`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ -and $_ -notmatch '^[-\\|/ ]+$' -and $_ -notmatch '^[0-9.]+ [KM]B / ' }) -join ' / ' }
function Hex($code) { if ($code -is [string]) { return $code }; '0x{0:X8}' -f ([int64]$code -band 0xFFFFFFFFL) }

Remove-Item $w -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $w, "$w\www\dist", "$w\www\setup", "$w\rel", "$w\m", "$w\basic", "$w\log" | Out-Null
# The basic-user processes below write their output here.
& icacls.exe $w /grant '*S-1-1-0:(OI)(CI)F' /T /Q | Out-Null

Say '==== inventory ===='
$os = Get-CimInstance Win32_OperatingSystem
Say "system: $($os.Caption) $($os.Version) build $($os.BuildNumber), $arch"
$me = [Security.Principal.WindowsIdentity]::GetCurrent()
Say "this process: $($me.Name), administrator=$(([Security.Principal.WindowsPrincipal]$me).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))"
$uac = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' -ErrorAction SilentlyContinue
Say "UAC: EnableLUA=$($uac.EnableLUA) ConsentPromptBehaviorAdmin=$($uac.ConsentPromptBehaviorAdmin)"
$wg = Get-Command winget -ErrorAction SilentlyContinue
$pkg = Get-AppxPackage Microsoft.DesktopAppInstaller -ErrorAction SilentlyContinue
Say "winget on PATH: $(if ($wg) { $wg.Source } else { 'no' }); App Installer package: $(if ($pkg) { $pkg.Version } else { 'absent' })"
if (-not $wg) {
    Say 'winget is absent: install it with the Microsoft.WinGet.Client module (Repair-WinGetPackageManager)'
    $t0 = Get-Date
    Install-Module -Name Microsoft.WinGet.Client -Force -Scope CurrentUser -Repository PSGallery -AllowClobber 2>&1 | Out-Null
    Import-Module Microsoft.WinGet.Client
    Repair-WinGetPackageManager -Latest -Force 2>&1 | ForEach-Object { Say "    $_" }
    $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
    $wg = Get-Command winget -ErrorAction SilentlyContinue
    Say "after the repair ($([int]((Get-Date) - $t0).TotalSeconds) s): winget $(if ($wg) { $wg.Source } else { 'still absent' }), App Installer $((Get-AppxPackage Microsoft.DesktopAppInstaller).Version)"
}
if (-not $wg) { Say '[winget] not available; the winget part is not run' }
$winget = if ($wg) { $wg.Source } else { $null }
if ($winget) { Say "winget --version: $(& $winget --version)" }
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
Say "Inno Setup compiler: $iscc"

# ---- what can change outside the user's profile ----
function Machine {
    $o = [ordered]@{}
    $o['HKLM uninstall keys'] = @(Get-ChildItem 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue | ForEach-Object { $_.PSChildName })
    $o['folders in Program Files, Program Files (x86), ProgramData'] = @(Get-ChildItem $env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramData -Directory -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
    $o['HKLM\SOFTWARE keys'] = @(Get-ChildItem HKLM:\SOFTWARE -ErrorAction SilentlyContinue | ForEach-Object { $_.PSChildName })
    $o['services'] = @(Get-Service -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
    $o['machine PATH'] = @([Environment]::GetEnvironmentVariable('Path', 'Machine') -split ';' | Where-Object { $_ })
    $o['firewall rules'] = @(Get-NetFirewallRule -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
    $o['scheduled tasks'] = @(Get-ScheduledTask -ErrorAction SilentlyContinue | ForEach-Object { $_.TaskPath + $_.TaskName })
    $o
}
function User-State {
    $o = [ordered]@{}
    $o['HKCU uninstall keys'] = @(Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue | ForEach-Object { $_.PSChildName })
    $o['user PATH'] = @([Environment]::GetEnvironmentVariable('Path', 'User') -split ';' | Where-Object { $_ })
    $o['HKCU\Software keys'] = @(Get-ChildItem HKCU:\Software -ErrorAction SilentlyContinue | ForEach-Object { $_.PSChildName })
    $o['Start menu entries'] = @(Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
    $o['folders in LOCALAPPDATA\Programs'] = @(Get-ChildItem "$env:LOCALAPPDATA\Programs" -Directory -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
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

# ---- a process with no administrator right ----
# `runas /trustlevel:0x20000` starts a program with the Basic User level of Windows' Software
# Restriction (SAFER) API: the same account, its Administrators group set to deny-only, its
# administrator privileges removed, medium integrity. A standard user of a PC has such a token.
$script:bn = 0
function Basic-Start([string]$line) {
    $script:bn++
    $n = $script:bn
    $cmd = "$w\basic\$n.cmd"
    Set-Content -Encoding ascii $cmd "@echo off`r`n$line > `"$w\basic\$n.out`" 2>&1`r`necho %ERRORLEVEL% > `"$w\basic\$n.code`""
    $said = (& runas.exe /trustlevel:0x20000 $cmd 2>&1 | Out-String).Trim()
    @{ n = $n; said = $said }
}
function Basic([string]$line, [int]$seconds = 300) {
    $at = Get-Date
    $s = Basic-Start $line
    $deadline = (Get-Date).AddSeconds($seconds)
    while (-not (Test-Path "$w\basic\$($s.n).code") -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
    if (-not (Test-Path "$w\basic\$($s.n).code")) {
        Show-Since $at
        Kill-Since $at
        return @{ code = "no end in $seconds s"; out = (Get-Content "$w\basic\$($s.n).out" -Raw -ErrorAction SilentlyContinue) }
    }
    Start-Sleep -Milliseconds 300
    @{ code = [int64]((Get-Content "$w\basic\$($s.n).code" | Out-String).Trim()); out = (Get-Content "$w\basic\$($s.n).out" -Raw) }
}

# The same account with its filtered token: a scheduled task with RunLevel Limited (S4U logon).
# UAC is on (EnableLUA=1), so this token has medium integrity and Administrators deny-only, as a
# program that an administrator of a PC starts without "Run as administrator".
$script:tasks = @()
function Limited-Start([string]$line) {
    $script:bn++
    $n = $script:bn
    $cmd = "$w\basic\$n.cmd"
    Set-Content -Encoding ascii $cmd "@echo off`r`n$line > `"$w\basic\$n.out`" 2>&1`r`necho %ERRORLEVEL% > `"$w\basic\$n.code`""
    $name = "doors-probe-$n"
    $act = New-ScheduledTaskAction -Execute 'cmd.exe' -Argument "/c `"$cmd`""
    $pr = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType S4U -RunLevel Limited
    Register-ScheduledTask -TaskName $name -Action $act -Principal $pr -Settings (New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Minutes 30)) -Force | Out-Null
    Start-ScheduledTask -TaskName $name
    $script:tasks += $name
    @{ n = $n; name = $name; at = Get-Date }
}
function Drop-Task([string]$name) { Unregister-ScheduledTask -TaskName $name -Confirm:$false -ErrorAction SilentlyContinue }
# What a step that did not end left: its winget, its installer, its cmd. By pid.
function Since([datetime]$at) {
    Get-CimInstance Win32_Process | Where-Object { $_.CreationDate -ge $at -and ($_.Name -in 'winget.exe', 'WindowsPackageManagerServer.exe' -or ($_.CommandLine -and $_.CommandLine.Contains($w)) -or ($_.ExecutablePath -and $_.ExecutablePath.StartsWith($env:TEMP))) }
}
function Kill-Since([datetime]$at) { Since $at | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue } }
# What still runs when a step did not end, and the zone of each file winget downloaded.
function Show-Since([datetime]$at) {
    Since $at | ForEach-Object { Say "    still running: $($_.Name) pid $($_.ProcessId): $($_.CommandLine)" }
    Get-ChildItem "$env:TEMP\WinGet" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
        $z = (Get-Content -Path $_.FullName -Stream Zone.Identifier -ErrorAction SilentlyContinue) -join ' '
        Say "    downloaded: $($_.FullName.Substring($env:TEMP.Length)) zone: $(if ($z) { $z } else { 'none' })"
    }
}
function Limited([string]$line, [int]$seconds = 300) {
    $s = Limited-Start $line
    $deadline = (Get-Date).AddSeconds($seconds)
    while (-not (Test-Path "$w\basic\$($s.n).code") -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
    if (-not (Test-Path "$w\basic\$($s.n).code")) {
        Stop-ScheduledTask -TaskName $s.name -ErrorAction SilentlyContinue
        Kill-Since $s.at
        Drop-Task $s.name
        return @{ code = "no end in $seconds s"; out = (Get-Content "$w\basic\$($s.n).out" -Raw -ErrorAction SilentlyContinue) }
    }
    Start-Sleep -Milliseconds 300
    Drop-Task $s.name
    @{ code = [int64]((Get-Content "$w\basic\$($s.n).code" | Out-String).Trim()); out = (Get-Content "$w\basic\$($s.n).out" -Raw) }
}

Say '==== a process with no administrator right ===='
$lg = Limited 'whoami /groups /fo csv /nh' 60
$ladm = ($lg.out -split "`r?`n" | Where-Object { $_ -match 'S-1-5-32-544' }) -join ''
$lil = ($lg.out -split "`r?`n" | Where-Object { $_ -match 'Mandatory Label' }) -join ''
$lp = Limited 'whoami /priv /fo csv /nh' 60
$lpriv = @($lp.out -split "`r?`n" | Where-Object { $_ -match '^"Se' } | ForEach-Object { ($_ -split '","')[0].Trim('"') }) -join ' '
Say "limited token (scheduled task, RunLevel Limited): exit=$($lg.code); Administrators: $ladm; integrity: $lil; privileges: $lpriv"
$lf = Limited "mkdir `"$env:ProgramFiles\goofi-probe-admin-test`"" 60
Say "limited token makes a folder in Program Files: exit=$($lf.code) $((Clean $lf.out))"
$lr = Limited "reg add HKLM\Software\goofi-probe-admin-test /f" 60
Say "limited token writes HKLM\Software: exit=$($lr.code) $((Clean $lr.out))"
Remove-Item "$env:ProgramFiles\goofi-probe-admin-test" -Force -ErrorAction SilentlyContinue
& reg.exe delete HKLM\Software\goofi-probe-admin-test /f 2>$null | Out-Null
$script:limited = ($lg.code -eq 0) -and ($ladm -match 'deny only') -and ($lil -match 'Medium')
if ($script:limited -and $winget) {
    $lv = Limited "`"$winget`" --version" 120
    Say "winget --version with the limited token: exit=$($lv.code) $((Clean $lv.out))"
    $script:limited = $lv.code -eq 0
}
Say "winget runs with the limited token: $script:limited"

$r = Basic 'whoami /groups /fo csv /nh' 60
$adm = ($r.out -split "`r?`n" | Where-Object { $_ -match 'S-1-5-32-544' }) -join ''
$il = ($r.out -split "`r?`n" | Where-Object { $_ -match 'Mandatory Label' }) -join ''
$rp = Basic 'whoami /priv /fo csv /nh' 60
$priv = @($rp.out -split "`r?`n" | Where-Object { $_ -match '^"Se' } | ForEach-Object { ($_ -split '","')[0].Trim('"') }) -join ' '
Say "basic user: exit=$($r.code); Administrators: $adm; integrity: $il; privileges: $priv"
$ra = (& whoami.exe /groups /fo csv /nh | Where-Object { $_ -match 'S-1-5-32-544|Mandatory Label' }) -join ' '
$rq = @(& whoami.exe /priv /fo csv /nh).Count
Say "this process, for comparison: $ra; privileges: $rq"
$script:basic = ($r.code -eq 0) -and ($adm -match 'deny only')
$r2 = Basic "mkdir `"$env:ProgramFiles\goofi-probe-admin-test`"" 60
Say "basic user makes a folder in Program Files: exit=$($r2.code) $((Clean $r2.out))"
$r3 = Basic "reg add HKLM\Software\goofi-probe-admin-test /f" 60
Say "basic user writes HKLM\Software: exit=$($r3.code) $((Clean $r3.out))"
Remove-Item "$env:ProgramFiles\goofi-probe-admin-test" -Force -ErrorAction SilentlyContinue
& reg.exe delete HKLM\Software\goofi-probe-admin-test /f 2>$null | Out-Null
Say "winget and the plain installer run as the basic user: $script:basic"

function WG([string[]]$a, [int]$seconds = 300) {
    if ($script:basic) {
        $quoted = ($a | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }) -join ' '
        return Basic "`"$winget`" $quoted --disable-interactivity" $seconds
    }
    $script:bn++
    $n = $script:bn
    $p = Start-Process -FilePath $winget -ArgumentList (@($a | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }) + '--disable-interactivity') -PassThru -WindowStyle Hidden -RedirectStandardOutput "$w\basic\$n.out" -RedirectStandardError "$w\basic\$n.err"
    $null = $p.Handle
    $at = Get-Date
    if (-not $p.WaitForExit($seconds * 1000)) { Show-Since $at; Kill-Since $at; return @{ code = "no end in $seconds s"; out = (Get-Content "$w\basic\$n.out" -Raw) } }
    @{ code = $p.ExitCode; out = (Get-Content "$w\basic\$n.out" -Raw) }
}

Say '==== releases, installers, manifests ===='
$mk = "$target\release\mkrelease.exe"
function Tree([string]$name, [string]$version, [string]$behaviour) {
    $t = "$w\tree-$name"
    New-Item -ItemType Directory -Force $t | Out-Null
    Copy-Item "$target\release\goofi-app.exe" "$t\goofi-app.exe" -Force
    Set-Content "$t\asset.txt" "asset of $version"
    $t
}
function Release([string]$name, [string]$version, [string]$tree, [string]$key) {
    & $mk release --key $key --dist "$w\rel\$name" --version $version --tree $tree | Out-Null
    Say "release $name ($version): exit=$LASTEXITCODE"
}
$platform = (& $mk platform | Out-String).Trim()
foreach ($v in '1.0.0', '2.0.0', '3.0.0') { Release "v$v" $v (Tree "v$v" $v '') "$proto\keys\release.key" }
Copy-Item "$w\rel\v2.0.0" "$w\rel\edited" -Recurse -Force
Add-Content "$w\rel\edited\manifest.json" ' '
function Publish([string]$name) { Remove-Item "$w\www\dist\*" -Force -ErrorAction SilentlyContinue; Copy-Item "$w\rel\$name\*" "$w\www\dist\" -Force }

$receipt = "{`"manager`": `"self`", `"channel`": `"stable`", `"manifest_url`": `"$base/dist/manifest.json`", `"arp_key`": `"goofi_is1`"}"
function Setup([string]$version, [string]$iss) {
    $stage = "$w\stage-$version"
    New-Item -ItemType Directory -Force "$stage\versions\$version" | Out-Null
    Copy-Item "$target\release\goofi.exe" "$stage\goofi.exe" -Force
    & tar.exe -xzf "$w\rel\v$version\goofi-$version-$platform.tar.gz" -C "$stage\versions\$version"
    Set-Content "$stage\install.json" $receipt
    & $iscc /Q "/DVersion=$version" "/DStage=$stage" "/DOut=$w\www\setup" $iss
    Say "iscc $version $(Split-Path $iss -Leaf): exit=$LASTEXITCODE"
}
foreach ($v in '1.0.0', '2.0.0', '3.0.0') { Setup $v "$proto\windows\goofi.iss" }
# BROKEN for the no-administrator claim: the same installer, for all users, into Program Files.
$admIss = "$w\goofi-admin.iss"
(Get-Content "$proto\windows\goofi.iss" -Raw) -replace 'PrivilegesRequired=lowest', 'PrivilegesRequired=admin' -replace '\{localappdata\}\\Programs\\goofi', '{autopf}\goofi-admin' -replace 'AppId=goofi', 'AppId=goofi-admin' -replace 'OutputBaseFilename=goofi-', 'OutputBaseFilename=goofi-admin-' | Set-Content $admIss
Setup '1.0.0' $admIss

function Manifest([string]$dir, [string]$version, [string]$sha, [string]$installerType = 'inno', [string]$schema = '1.10.0') {
    New-Item -ItemType Directory -Force $dir | Out-Null
    $mv = "ManifestVersion: $schema"
    $h = { param($t) "# yaml-language-server: `$schema=https://aka.ms/winget-manifest.$t.$schema.schema.json`n" }
    Set-Content "$dir\$id.yaml" "$(& $h 'version')PackageIdentifier: $id`nPackageVersion: $version`nDefaultLocale: en-US`nManifestType: version`n$mv"
    Set-Content "$dir\$id.locale.en-US.yaml" "$(& $h 'defaultLocale')PackageIdentifier: $id`nPackageVersion: $version`nPackageLocale: en-US`nPublisher: goofi`nPackageName: goofi`nLicense: AGPL-3.0-only`nShortDescription: Real-time node-based platform for biosignals, audio and graphics.`nManifestType: defaultLocale`n$mv"
    Set-Content "$dir\$id.installer.yaml" @"
$(& $h 'installer')PackageIdentifier: $id
PackageVersion: $version
InstallerType: $installerType
Scope: user
InstallModes:
  - silent
  - silentWithProgress
UpgradeBehavior: install
RequireExplicitUpgrade: true
ProductCode: goofi_is1
Installers:
  - Architecture: $arch
    InstallerUrl: $base/setup/goofi-$version-setup.exe
    InstallerSha256: $sha
ManifestType: installer
$mv
"@
}
foreach ($v in '1.0.0', '2.0.0', '3.0.0') { Manifest "$w\m\$v" $v (Get-FileHash "$w\www\setup\goofi-$v-setup.exe" -Algorithm SHA256).Hash }
# BROKEN: the hash of another file; an installer type that does not exist.
Manifest "$w\m\badhash" '1.0.0' (Get-FileHash "$w\www\setup\goofi-2.0.0-setup.exe" -Algorithm SHA256).Hash
Manifest "$w\m\badtype" '1.0.0' (Get-FileHash "$w\www\setup\goofi-1.0.0-setup.exe" -Algorithm SHA256).Hash 'innosetup'
Manifest "$w\m\schema-1.28.0" '1.0.0' (Get-FileHash "$w\www\setup\goofi-1.0.0-setup.exe" -Algorithm SHA256).Hash 'inno' '1.28.0'

$http = Start-Process python -ArgumentList '-m', 'http.server', '--bind', '127.0.0.1', '--directory', "$w\www", "$port" -PassThru -WindowStyle Hidden -RedirectStandardError "$w\log\http.err" -RedirectStandardOutput "$w\log\http.out"
foreach ($i in 1..40) { try { Invoke-WebRequest "$base/dist/" -UseBasicParsing -TimeoutSec 2 | Out-Null; break } catch { Start-Sleep -Milliseconds 250 } }

if (-not $winget) { Stop-Process -Id $http.Id -Force; exit 0 }

Say '==== winget validate ===='
foreach ($v in '1.0.0', 'schema-1.28.0', 'badtype') { $o = (& $winget validate --manifest "$w\m\$v" --disable-interactivity 2>&1 | Out-String); Say "validate $v : exit=$(Hex $LASTEXITCODE) $((Clean $o))" }

Say '==== the test-only setting ===='
$o = (& $winget install --manifest "$w\m\1.0.0" --disable-interactivity --accept-package-agreements 2>&1 | Out-String)
Say "BEFORE the setting, install --manifest: exit=$(Hex $LASTEXITCODE) $((Clean $o))"
if (Test-Path "$appDir\unins000.exe") {
    Say 'it installed: the setting was on already; uninstalled again'
    Start-Process "$appDir\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait | Out-Null
    foreach ($i in 1..60) { if (-not (Test-Path $appDir)) { break }; Start-Sleep -Milliseconds 500 }
}
$o = (& $winget settings --enable LocalManifestFiles 2>&1 | Out-String)
Say "winget settings --enable LocalManifestFiles (administrator): exit=$(Hex $LASTEXITCODE) $((Clean $o))"
if ($script:basic) {
    $r = Basic "`"$winget`" settings --enable LocalManifestFiles" 60
    Say "the same as the basic user: exit=$($r.code) $((Clean $r.out))"
}
# winget asks once for the agreements of its sources: taken here, before the snapshot.
& $winget list --accept-source-agreements --disable-interactivity --count 1 2>&1 | Out-Null

Say '==== cause: the mark of the web on an unsigned installer started through ShellExecute ===='
function Zone-Run([string]$zone) {
    $f = "$w\zone\goofi-1.0.0-setup-$zone.exe"
    New-Item -ItemType Directory -Force "$w\zone" | Out-Null
    Copy-Item "$w\www\setup\goofi-1.0.0-setup.exe" $f -Force
    if ($zone -ne 'none') { Set-Content -Path $f -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=$zone`r`nHostUrl=$base/setup/goofi-1.0.0-setup.exe" }
    $at = Get-Date
    # Start-Process (ShellExecuteEx, as winget does) in a child shell, so that a call that does not
    # return is bounded: the run of zone 3 in run 48265937187 did not return in 29 minutes.
    $cmd = "`$p = Start-Process -FilePath '$f' -ArgumentList '/SP-','/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART' -PassThru; `$p.WaitForExit(); exit `$p.ExitCode"
    $sh = Start-Process -FilePath pwsh -ArgumentList '-NoProfile', '-Command', $cmd -PassThru -WindowStyle Hidden
    $null = $sh.Handle
    $ended = $sh.WaitForExit(40000)
    $setup = @(Since $at | Where-Object { $_.Name -like 'goofi-1.0.0-setup*' -or $_.Name -like '*.tmp' }).Count
    $c = "ZoneId=$zone`: $(if ($ended) { "exit=$($sh.ExitCode)" } else { "ShellExecute did not return in 40 s, setup processes=$setup" }) folder=$(Test-Path "$appDir\goofi.exe")"
    if (-not $ended) { Kill-Since $at; Stop-Process -Id $sh.Id -Force -ErrorAction SilentlyContinue }
    if (Test-Path "$appDir\unins000.exe") { Start-Process "$appDir\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait | Out-Null; foreach ($k in 1..40) { if (-not (Test-Path $appDir)) { break }; Start-Sleep -Milliseconds 500 } }
    $c
}
foreach ($z in 'none', '2', '3') { @(foreach ($i in 1..5) { Zone-Run $z }) | Group-Object | ForEach-Object { Say "[ShellExecute, mark of the web] x$($_.Count) $($_.Name)" } }

# TEST ONLY: the loopback server in the user's Trusted Sites zone. winget marks a download from a
# source it trusts (the community source) with the Trusted zone itself (DownloadFlow.cpp); a
# local manifest has no source, and IAttachmentExecute takes the zone from the URL instead.
$zm = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings\ZoneMap\Ranges\DoorsProbe'
New-Item -Path $zm -Force | Out-Null
New-ItemProperty -Path $zm -Name ':Range' -Value '127.0.0.1' -Force | Out-Null
New-ItemProperty -Path $zm -Name 'http' -Value 2 -PropertyType DWord -Force | Out-Null
Say "test-only setting: 127.0.0.1 (http) in the Trusted Sites zone of this user"
# The zone that urlmon maps the server URL to (MapUrlToZone, through .NET Framework), for this
# process and for the basic user, and the zone of the file winget downloads.
$zq = "powershell.exe -NoProfile -Command `"[System.Security.Policy.Zone]::CreateFromUrl('$base/setup/goofi-1.0.0-setup.exe').SecurityZone`""
Say "zone of the server URL, this process: $((& cmd.exe /c $zq 2>&1 | Out-String).Trim())"
if ($script:basic) { $zr = Basic $zq 60; Say "zone of the server URL, the basic user: $(([string]$zr.out).Trim()) (exit=$($zr.code))" }

$m0 = Machine
$u0 = User-State

function Api([string]$method, [string]$path) {
    $text = (& curl.exe -s -m 20 -X $method "http://127.0.0.1:$gport$path" 2>$null | Out-String).Trim()
    try { $text | ConvertFrom-Json } catch { $null }
}
function Shown { [string](Get-ItemProperty $arpKey -ErrorAction SilentlyContinue).DisplayVersion }
function Current { (Get-Content "$appDir\current" -ErrorAction SilentlyContinue | Out-String).Trim() }
function Serves([string]$version, [int]$seconds = 60) {
    $seen = ''
    foreach ($i in 1..($seconds * 4)) {
        $v = Api 'GET' '/api/version'
        if ($v) { $seen = [string]$v.version }
        if ($seen -eq $version -and (Current) -eq $version -and -not (Test-Path "$appDir\next.json")) { return $version }
        Start-Sleep -Milliseconds 250
    }
    "$seen(current=$(Current))"
}
function Start-Goofi {
    if ($script:basic) { Basic-Start "`"$appDir\goofi.exe`" --port $gport" | Out-Null }
    else { Start-Process -FilePath "$appDir\goofi.exe" -ArgumentList '--port', "$gport" -WindowStyle Hidden | Out-Null }
}
# Ends this cycle's goofi: the launcher and the program, found by their path in the install.
function Stop-Goofi {
    Get-CimInstance Win32_Process -Filter "Name='goofi.exe' OR Name='goofi-app.exe'" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($appDir) } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 2
    if ($script:goofiTask) { Drop-Task $script:goofiTask; $script:goofiTask = $null }
}
# The row winget lists for goofi, or `none`.
function Row {
    $r = WG @('list', '--name', 'goofi', '--accept-source-agreements') 120
    $line = ($r.out -split "`r?`n" | Where-Object { $_ -match 'goofi' -and $_ -notmatch '^Name' } | Select-Object -First 1)
    if ($line) { ($line -replace '\s+', ' ').Trim() } else { "none(exit=$(Hex $r.code))" }
}
function Last([string]$text) { $t = Clean $text; if ($t.Length -gt 160) { '...' + $t.Substring($t.Length - 160) } else { $t } }

function Cycle([int]$i) {
    $show = $i -eq 1
    Step "cycle $i`: winget install"
    Publish 'v1.0.0'
    $r = WG @('install', '--manifest', "$w\m\1.0.0", '--scope', 'user', '--silent', '--accept-package-agreements', '--accept-source-agreements', '--log', "$w\log\winget-install.log", '--verbose-logs') 150
    $c = "install exit=$(Hex $r.code)"
    if ($show) { Say "    winget install said: $(Last $r.out)" }
    if ($show -and $r.code -ne 0) { Get-Content "$w\log\winget-install.log" -ErrorAction SilentlyContinue | Select-Object -Last 25 | ForEach-Object { Say "    log: $_" } }
    $c += " current=$(Current) shown=$(Shown) folder=$(Test-Path "$appDir\goofi.exe") HKLM-key=$(Test-Path 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\goofi_is1')"
    Step "cycle $i`: list"
    $c += "; list: $(Row)"
    Step "cycle $i`: start, update"
    Start-Goofi
    $c += "; serves $(Serves '1.0.0' 30)"
    Publish 'v2.0.0'
    $chk = Api 'POST' '/api/update/check'
    $ap = Api 'POST' '/api/update/apply'
    $c += "; button: check=$($chk.state) apply=$($ap.ok), serves $(Serves '2.0.0'), shown=$(Shown)"
    Stop-Goofi
    Step "cycle $i`: list, upgrade"
    $c += "; list: $(Row)"
    $r = WG @('upgrade', '--accept-source-agreements') 240
    $c += "; upgrade lists goofi=$([bool]($r.out -match 'goofi'))"
    if ($show) { Say "    winget upgrade said: $(Last $r.out)" }
    $r = WG @('upgrade', '--manifest', "$w\m\1.0.0", '--silent', '--accept-package-agreements') 200
    $c += "; upgrade to OLDER 1.0.0: exit=$(Hex $r.code) current=$(Current) shown=$(Shown)"
    if ($show) { Say "    winget upgrade --manifest 1.0.0 said: $(Last $r.out)" }
    $r = WG @('upgrade', '--manifest', "$w\m\2.0.0", '--silent', '--accept-package-agreements') 200
    $c += "; upgrade to SAME 2.0.0: exit=$(Hex $r.code) current=$(Current)"
    if ($show) { Say "    winget upgrade --manifest 2.0.0 said: $(Last $r.out)" }
    # BROKEN: an updater that does not write DisplayVersion. winget then sees 1.0.0 and offers
    # the 2.0.0 that is already current.
    Step "cycle $i`: BROKEN DisplayVersion"
    & reg.exe add 'HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\goofi_is1' /v DisplayVersion /t REG_SZ /d 1.0.0 /f | Out-Null
    $c += "; BROKEN shown=1.0.0: list: $(Row)"
    $r = WG @('upgrade', '--manifest', "$w\m\2.0.0", '--silent', '--accept-package-agreements') 200
    $c += ", upgrade to 2.0.0: exit=$(Hex $r.code) current=$(Current) shown=$(Shown)"
    if ($show) { Say "    BROKEN: winget upgrade --manifest 2.0.0 said: $(Last $r.out)" }
    # The user asks winget for a newer version: the installer of 3.0.0 runs, the launcher tries
    # 3.0.0 at the next start.
    Step "cycle $i`: upgrade to 3.0.0"
    $r = WG @('upgrade', '--manifest', "$w\m\3.0.0", '--silent', '--accept-package-agreements') 200
    $c += "; upgrade to NEWER 3.0.0: exit=$(Hex $r.code)"
    Start-Goofi
    $c += ", serves $(Serves '3.0.0'), shown=$(Shown)"
    Stop-Goofi
    Step "cycle $i`: uninstall"
    $r = WG @('uninstall', '--manifest', "$w\m\3.0.0", '--silent', '--accept-source-agreements') 200
    $c += "; uninstall exit=$(Hex $r.code)"
    if ($show) { Say "    winget uninstall said: $(Last $r.out)" }
    foreach ($k in 1..60) { if (-not (Test-Path $appDir)) { break }; Start-Sleep -Milliseconds 500 }
    $left = @(Get-ChildItem $appDir -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($appDir.Length + 1) })
    $c += " folder=$(Test-Path $appDir) files-left=$($left.Count)$(if ($left.Count) { ' (' + ($left -join ' ') + ')' }) key=$(Test-Path $arpKey) list: $(Row)"
    if (Test-Path "$appDir\unins000.exe") { Start-Process "$appDir\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait | Out-Null }
    $c
}

Say '==== the door: winget install, start, update, upgrade, uninstall (5 cycles) ===='
$r = WG @('install', '--manifest', "$w\m\1.0.0", '--scope', 'user', '--silent', '--accept-package-agreements', '--accept-source-agreements') 120
Say "probe install: exit=$(Hex $r.code) $(Last $r.out)"
Get-ChildItem "$env:TEMP\WinGet" -Recurse -File -Filter '*setup*.exe' -ErrorAction SilentlyContinue | ForEach-Object { Say "    probe download: $($_.Name) zone: $(((Get-Content -Path $_.FullName -Stream Zone.Identifier -ErrorAction SilentlyContinue) -join ' ') -replace '^$', 'none')" }
if (Test-Path "$appDir\unins000.exe") { Start-Process "$appDir\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait | Out-Null; foreach ($k in 1..40) { if (-not (Test-Path $appDir)) { break }; Start-Sleep -Milliseconds 500 } }
$courses = foreach ($i in 1..5) { $one = Cycle $i; Say "    [cycle $i] $one"; $one }
$courses | Group-Object | ForEach-Object { Say "[winget cycle] x$($_.Count) $($_.Name)" }

function Bad-Hash {
    $r = WG @('install', '--manifest', "$w\m\badhash", '--scope', 'user', '--silent', '--accept-package-agreements') 200
    "BROKEN hash: exit=$(Hex $r.code) folder=$(Test-Path $appDir) says: $(Last $r.out)"
}
@(foreach ($i in 1..5) { Bad-Hash }) | Group-Object | ForEach-Object { Say "[winget wrong hash] x$($_.Count) $($_.Name)" }

# The installer itself as the basic user, and the BROKEN installer that asks for administrator.
function Plain-Setup([string]$file, [string]$dir) {
    $r = Basic "`"$w\www\setup\$file`" /SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART" 180
    $c = "$file as the basic user: exit=$($r.code) folder=$(Test-Path $dir)"
    if (Test-Path "$dir\unins000.exe") {
        $u = Basic "`"$dir\unins000.exe`" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART" 180
        foreach ($i in 1..60) { if (-not (Test-Path $dir)) { break }; Start-Sleep -Milliseconds 500 }
        $c += ", uninstall exit=$($u.code) folder=$(Test-Path $dir)"
    }
    $c
}
if ($script:basic) {
    @(foreach ($i in 1..5) { Plain-Setup 'goofi-1.0.0-setup.exe' $appDir }) | Group-Object | ForEach-Object { Say "[setup, basic user] x$($_.Count) $($_.Name)" }
    @(foreach ($i in 1..5) { Plain-Setup 'goofi-admin-1.0.0-setup.exe' "$env:ProgramFiles\goofi-admin" }) | Group-Object | ForEach-Object { Say "[BROKEN admin setup, basic user] x$($_.Count) $($_.Name)" }
}

$m1 = Machine
$u1 = User-State
Say '==== machine-wide places: before the first cycle, after the last ===='
Changes $m0 $m1
Say '==== the user profile: before the first cycle, after the last ===='
Changes $u0 $u1

# The control of the snapshot: the admin installer run by the administrator changes it.
$r = Start-Process "$w\www\setup\goofi-admin-1.0.0-setup.exe" -ArgumentList '/SP-', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
Say "==== control: the admin installer run as administrator: exit=$($r.ExitCode); machine-wide changes ===="
Stop-Goofi
Get-CimInstance Win32_Process -Filter "Name='goofi.exe' OR Name='goofi-app.exe'" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$env:ProgramFiles\goofi-admin") } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
Changes $m1 (Machine)
if (Test-Path "$env:ProgramFiles\goofi-admin\unins000.exe") { Start-Process "$env:ProgramFiles\goofi-admin\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait | Out-Null }

Say '==== winget install log of the last cycle (lines with Installer, Elevat, scope, arg) ===='
Get-Content "$w\log\winget-install.log" -ErrorAction SilentlyContinue | Select-String -Pattern 'arg|Elevat|scope|Installer type|Success|hash|Integrity|admin' | Select-Object -First 25 | ForEach-Object { Say "    $($_.Line)" }

Stop-Process -Id $http.Id -Force -ErrorAction SilentlyContinue
foreach ($t in $script:tasks) { Drop-Task $t }
Remove-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings\ZoneMap\Ranges\DoorsProbe' -Recurse -ErrorAction SilentlyContinue
