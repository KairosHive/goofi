# Real Smart App Control on the hosted runner (round 5, gap G3).
# Until now every SAC line of this probe ran under a stand-in App Control policy (no cloud) or
# under Microsoft's SAC policy in audit mode without the reputation service (stage msaudit).
# This part asks the machine for the REAL feature: its state, the documented switch, and, only
# if Windows takes the switch, the node path under real SAC with its cloud.
#
# Stage `realsac` of sac.ps1 loads this file and calls `RealSac-Run`, as the last step of the job.
# No PowerShell parsed this file before its first run, so the stage loads it alone.
# It uses `$here`, `$out`, `$bin`, `$objnode`, `$objnodeSrc`, `Say`, `Try-Run`, `Five`, `Part`,
# `Chain`, `ObjNode-Build` of sac.ps1 and this file. It adds no exclusion to Defender, turns off
# no protection, and edits no policy file except by the procedure of Microsoft's page "Test your
# app's signature with Smart App Control" (the audit policy in place of the evaluation policy, in
# evaluation mode only). Every change is put back in a `finally`.
#
# The order, each step printing at least one line even when it fails:
#   1  facts of the machine (edition, build, SAC registry state, Defender, CiTool list, files)
#   2a the switch to evaluation (VerifiedAndReputablePolicyState = 2, `citool -r`), before/after
#   3  only if SAC now reports evaluation (or on): the node path, the controls, the events
#   4  Defender: MpCmdRun scan of the host, the runtime DLLs, one directory of node objects; the
#      Defender events of this job
#   5  what the host, the runtime DLLs, rustc and the shipped pythons import of the C runtime
#   2b LAST: the switch to on (value 1, `citool -r`); if SAC then enforces, the node path and the
#      controls once more; then the original value and `citool -r` again
#
# How to read the output. The mode is decided from `citool -lp`: PolicyID 0283ac0f-... enforced
# = SAC on (VerifiedAndReputableDesktop); 1283ac0f-... enforced = evaluation
# (VerifiedAndReputableDesktopEvaluation); neither = off. The registry value alone is not the mode.
#   EXPECTED on windows-2025 (Server 2025): no SAC policy on the image. 2a and 2b print the write
#     (ok or REFUSED) and `mode off` after the refresh; step 3 says skipped. That is the result:
#     Server has no Smart App Control.
#   EXPECTED on windows-11-arm (Enterprise, run 4 read state 0): Microsoft documents the change
#     from Off as a one-way operation in Settings and the registry method as an offline edit in
#     the recovery environment, which also writes `CI\Protected\VerifiedAndReputablePolicyState-
#     MinValueSeen`. A hosted runner has no recovery environment. So the most likely line is
#     `mode off` after both attempts. If so, real SAC cannot be met on this runner, and the
#     line says why in facts (`MinValueSeen`, the policy files present or not).
#   IF evaluation takes effect: the step-3 lines run with exit=0 (evaluation blocks nothing) and
#     the default evaluation policy writes NO CodeIntegrity events (Microsoft's page says so):
#     0 events there is not a failure. The `evaluation + audit` lines that follow swap in
#     SmartAppControlAudit.bin (WITH the cloud): events 3076 name each file SAC would block, and
#     3090/3091 are the reputation answers. EXPECTED: 3076 for probe.exe (unsigned, built here),
#     for objhost.exe, probe_rt.dll and the test-signed rustc (the test signer is not in the
#     Trusted Root Program), and NO event that names a node object file.
#   IF on takes effect: `where.exe` x5 exit=0; the unsigned EXE x5 REFUSED "... An Application
#     Control policy has blocked this file"; objhost.exe x5 REFUSED too (it carries the test
#     signer, which stands for a public certificate only under the stand-in); events 3077 (and
#     3092 if the cloud was asked) name the files. Real SAC on a runner can block the runner's own
#     unsigned tools; the restore runs in this same PowerShell process, and lines already printed
#     stay in the log even if the runner loses its worker after them.
#   "REFUSED :: ..." on a registry write: the key is protected on this image; the text is the
#     answer of Windows and IS the result.

$rsKey = 'HKLM:\SYSTEM\CurrentControlSet\Control\CI\Policy'
$rsProtected = 'HKLM:\SYSTEM\CurrentControlSet\Control\CI\Protected'
$rsName = 'VerifiedAndReputablePolicyState'
$rsGuidOn = '{0283AC0F-FFF1-49AE-ADA1-8A933130CAD6}'
$rsGuidEval = '{1283AC0F-FFF1-49AE-ADA1-8A933130CAD6}'
$rsGuidAuditNoIsg = '{5283AC0F-FFF1-49AE-ADA1-8A933130CAD6}'
$rsActive = "$env:SystemRoot\System32\CodeIntegrity\CiPolicies\Active"
# 3076 audit block, 3077 block, 3089 signature information, 3090/3091/3092 reputation (allowed,
# would be blocked, blocked), 3099 policy activated, 8028/8029 script audit/block.
$rsCiEvents = 3076, 3077, 3089, 3090, 3091, 3092, 3099, 8028, 8029
$rsDefenderEvents = 1006, 1007, 1015, 1116, 1117, 1118, 1119, 1121, 1122, 5007

# One registry value as text: its value, `absent`, or why it cannot be read.
function RealSac-Value([string]$key, [string]$name) {
    try {
        return [string](Get-ItemProperty -Path $key -Name $name -ErrorAction Stop).$name
    } catch [System.Management.Automation.ItemNotFoundException] {
        return 'absent (no key)'
    } catch [System.Management.Automation.PSArgumentException] {
        return 'absent'
    } catch {
        return "unreadable ($($_.Exception.Message))"
    }
}

function RealSac-Policies {
    if (-not (Get-Command citool.exe -ErrorAction SilentlyContinue)) { return @() }
    try { return @(((& citool.exe -lp -json 2>&1 | Out-String) | ConvertFrom-Json).Policies) } catch { return @() }
}

# The mode as Windows enforces it: `on`, `evaluation` or `off`, from the enforced policies.
function RealSac-ModeName {
    $enforced = @(RealSac-Policies | Where-Object { "$($_.IsEnforced)" -eq 'True' })
    if (@($enforced | Where-Object { "$($_.PolicyID)" -match '0283ac0f' }).Count) { return 'on' }
    if (@($enforced | Where-Object { "$($_.PolicyID)" -match '1283ac0f' }).Count) { return 'evaluation' }
    return 'off'
}

# One line: the registry state, the protected minimum, and every SAC policy CiTool lists.
function RealSac-State {
    $sac = @(RealSac-Policies | Where-Object { "$($_.FriendlyName)" -like 'VerifiedAndReputable*' -or "$($_.PolicyID)" -match '[0-9]283ac0f' })
    $list = if ($sac.Count) { ($sac | ForEach-Object { "$($_.FriendlyName) $($_.PolicyID) enforced=$($_.IsEnforced) ondisk=$($_.IsOnDisk)" }) -join '; ' } else { 'no SAC policy listed' }
    "mode $(RealSac-ModeName) | $rsName=$(RealSac-Value $rsKey $rsName) | MinValueSeen=$(RealSac-Value $rsProtected 'VerifiedAndReputablePolicyStateMinValueSeen') | $list"
}

function RealSac-Refresh {
    if (-not (Get-Command citool.exe -ErrorAction SilentlyContinue)) { return 'citool.exe is not on this machine' }
    $text = (& citool.exe -r -json 2>&1 | Out-String).Trim() -replace '\s+', ' '
    "citool -r exit=$LASTEXITCODE :: $text"
}

function RealSac-Write([string]$value) {
    try {
        if ($value -like 'absent*') {
            Remove-ItemProperty -Path $rsKey -Name $rsName -ErrorAction Stop
        } else {
            Set-ItemProperty -Path $rsKey -Name $rsName -Value ([int]$value) -Type DWord -ErrorAction Stop
        }
        "registry write $rsName=${value}: ok, reads back $(RealSac-Value $rsKey $rsName)"
    } catch {
        "registry write $rsName=${value}: REFUSED :: $($_.Exception.Message)"
    }
}

# The documented test switch, done online: the value, then CiTool's refresh. Before and after.
function RealSac-Attempt([string]$value, [string]$label) {
    Say "[real SAC: $label] before: $(RealSac-State)"
    Say "[real SAC: $label] $(RealSac-Write $value)"
    Say "[real SAC: $label] $(RealSac-Refresh)"
    Start-Sleep -Seconds 5
    Say "[real SAC: $label] after: $(RealSac-State)"
}

# The CodeIntegrity events since `$since`, grouped: id, file, process, policy, signer or verdict.
function RealSac-Events([datetime]$since, [string]$label) {
    Start-Sleep -Seconds 3
    $found = @(Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = $rsCiEvents; StartTime = $since } -ErrorAction SilentlyContinue)
    Say "---- real SAC, CodeIntegrity events ($label): $($found.Count) ----"
    $rows = foreach ($e in $found) {
        $d = @{}
        foreach ($x in ([xml]$e.ToXml()).Event.EventData.Data) { $d[[string]$x.Name] = [string]$x.'#text' }
        $file = @($d['File Name'], $d['FileName']) | Where-Object { $_ } | Select-Object -First 1
        $by = if ($d['Process Name']) { Split-Path -Leaf $d['Process Name'] } else { '?' }
        $policy = @($d['PolicyName'], $d['PolicyNameBuffer'], $d['Policy Name']) | Where-Object { $_ } | Select-Object -First 1
        $more = ''
        if ($e.Id -eq 3089) { $more = "publisher $($d['PublisherName']) issuer $($d['IssuerName'])" }
        if ($e.Id -in 3090, 3091, 3092) { $more = "graph on=$($d['SmartlockerEnabled']) passes=$($d['PassesSmartlocker'])" }
        "{0} | {1} | by {2} | {3} | {4}" -f $e.Id, $file, $by, $policy, $more
    }
    $rows | Group-Object | Sort-Object Name | Select-Object -First 60 | ForEach-Object { Say "    x$($_.Count) $($_.Name)" }
}

# The node path and its controls under the mode Windows reports, five runs each.
function RealSac-NodePath([string]$tag) {
    $t = Get-Date
    $hostExe = "$objnode\bin\objhost.exe"
    $rt = "$objnode\bin\probe_rt.dll"
    Five "real SAC ${tag}: a Windows program (control: allowed)" { & "$env:SystemRoot\System32\where.exe" where.exe }
    Five "real SAC ${tag}: an unsigned EXE built on this machine (control: blocked when on)" { & "$bin\probe.exe" jit }
    Five "real SAC ${tag}: test-signed host, an unsigned DLL built here" { & "$bin\probe-signed.exe" dll "$bin\victim_dll.dll" }
    if (Test-Path $hostExe) {
        Say "real SAC ${tag}: objhost.exe $(Chain $hostExe); probe_rt.dll $(Chain $rt)"
        # The objects of the baseline stage: the host's answer apart from the compiler's.
        Five "real SAC ${tag}: signed host links the baseline objects in memory and calls the node" { & $hostExe obj $rt "$objnode\baseline-probe" }
        Five "real SAC ${tag}: one rustc call, no linker: the probe node to objects" { ObjNode-Build "$objnodeSrc\node\probe_wrap.rs" 'probe' "$objnode\sdk" @('probe_sdk') "$objnode\realsac-$tag-probe" }
        Five "real SAC ${tag}: signed host links those objects in memory and calls the node" { & $hostExe obj $rt "$objnode\realsac-$tag-probe" }
    } else {
        Say "real SAC ${tag}: no objhost.exe (see the prepare stage); the node lines are skipped"
    }
    RealSac-Events $t $tag
}

# Microsoft's documented test step for evaluation mode: SmartAppControlAudit.bin (the SAC policy
# WITH the cloud, audit events on) in place of the evaluation policy file, then the node path.
function RealSac-AuditSwap {
    $audit = Get-ChildItem "$out\sacaudit" -Recurse -Filter 'SmartAppControlAudit.bin' -ErrorAction SilentlyContinue | Select-Object -First 1
    $file = "$rsActive\$rsGuidEval.cip"
    if (-not $audit) { Say 'real SAC evaluation + audit: no SmartAppControlAudit.bin (the msaudit stage fetches the archive); skipped'; return }
    if (-not (Test-Path $file)) { Say "real SAC evaluation + audit: no $file on this machine; skipped"; return }
    $swapped = $false
    try {
        Try-Run 'real SAC evaluation + audit: takeown of the evaluation policy file' { & takeown.exe /f $file /a }
        Try-Run 'real SAC evaluation + audit: icacls' { & icacls.exe $file /grant '*S-1-5-32-544:F' }
        Rename-Item $file "$rsGuidEval.cip.old" -ErrorAction Stop
        Copy-Item $audit.FullName $file -ErrorAction Stop
        $swapped = $true
        Say "[real SAC evaluation + audit] $(RealSac-Refresh)"
        Start-Sleep -Seconds 5
        Say "[real SAC evaluation + audit] $(RealSac-State)"
        RealSac-NodePath 'evaluation-audit'
    } catch {
        Say "[real SAC evaluation + audit] FAILED :: $($_.Exception.Message)"
    } finally {
        if (Test-Path "$file.old") {
            if ($swapped) { Remove-Item $file -Force -ErrorAction SilentlyContinue }
            Rename-Item "$file.old" "$rsGuidEval.cip" -ErrorAction SilentlyContinue
            Say "[real SAC evaluation + audit] evaluation policy file put back: $(Test-Path $file); $(RealSac-Refresh)"
        }
    }
}

function RealSac-Facts {
    $cv = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' -ErrorAction SilentlyContinue
    $os = Get-CimInstance Win32_OperatingSystem -ErrorAction SilentlyContinue
    Say "[real SAC 1: windows] $($os.Caption) | edition $($cv.EditionID) | $($cv.InstallationType) | $($cv.DisplayVersion) | build $($cv.CurrentBuild).$($cv.UBR) | $($os.OSArchitecture)"
    Say "[real SAC 1: state] $(RealSac-State)"
    $policy = Get-ItemProperty $rsKey -ErrorAction SilentlyContinue
    $values = if ($policy) { ($policy.PSObject.Properties | Where-Object { $_.Name -notlike 'PS*' } | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join ', ' } else { 'key absent' }
    Say "[real SAC 1: CI\Policy] $values"
    Say "[real SAC 1: CI\Protected] $(try { ((Get-ItemProperty $rsProtected -ErrorAction Stop).PSObject.Properties | Where-Object { $_.Name -notlike 'PS*' } | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join ', ' } catch { "unreadable or absent ($($_.Exception.Message))" })"
    Say "[real SAC 1: CI\Protected ACL] $(try { ((Get-Acl $rsProtected -ErrorAction Stop).Access | ForEach-Object { "$($_.IdentityReference) $($_.RegistryRights) $($_.AccessControlType)" }) -join '; ' } catch { "unreadable ($($_.Exception.Message))" })"
    Say "[real SAC 1: Defender SacLearningModeSwitch] $(RealSac-Value 'HKLM:\SOFTWARE\Microsoft\Windows Defender' 'SacLearningModeSwitch')"
    $tel = @('HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection', 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\DataCollection') | ForEach-Object { "$(Split-Path -Leaf (Split-Path -Parent $_))\DataCollection AllowTelemetry=$(RealSac-Value $_ 'AllowTelemetry')" }
    Say "[real SAC 1: diagnostic data] $($tel -join '; ')"
    $mdm = @(Get-ChildItem 'HKLM:\SOFTWARE\Microsoft\Enrollments' -ErrorAction SilentlyContinue | Where-Object { (Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue).ProviderID })
    Say "[real SAC 1: management] MDM enrollments with a provider: $($mdm.Count) $(($mdm | ForEach-Object { (Get-ItemProperty $_.PSPath).ProviderID }) -join ', ')"
    if (Get-Command Get-MpComputerStatus -ErrorAction SilentlyContinue) {
        try {
            $s = Get-MpComputerStatus -ErrorAction Stop
            $want = 'AMRunningMode', 'AMProductVersion', 'AntivirusEnabled', 'RealTimeProtectionEnabled', 'BehaviorMonitorEnabled', 'IsTamperProtected', 'AntivirusSignatureAge', 'AntivirusSignatureLastUpdated', 'AntivirusSignatureVersion'
            $names = @($want) + @($s.PSObject.Properties.Name | Where-Object { $_ -match 'SmartApp|Sac' })
            Say "[real SAC 1: Defender status] $(($names | Where-Object { $s.PSObject.Properties[$_] } | ForEach-Object { "$_=$($s.$_)" }) -join ', ')"
            $p = Get-MpPreference -ErrorAction Stop
            $want = 'DisableRealtimeMonitoring', 'MAPSReporting', 'SubmitSamplesConsent', 'CloudBlockLevel', 'CloudExtendedTimeout', 'PUAProtection', 'EnableNetworkProtection'
            $names = @($want) + @($p.PSObject.Properties.Name | Where-Object { $_ -match 'SmartApp|Sac' })
            Say "[real SAC 1: Defender preferences] $(($names | Where-Object { $p.PSObject.Properties[$_] } | ForEach-Object { "$_=$($p.$_)" }) -join ', '); exclusions: $(@($p.ExclusionPath).Count) paths, $(@($p.ExclusionProcess).Count) processes"
        } catch {
            Say "[real SAC 1: Defender] not answered: $($_.Exception.Message)"
        }
    } else {
        Say '[real SAC 1: Defender] Get-MpComputerStatus is not on this machine'
    }
    try {
        $dg = Get-CimInstance -Namespace root\Microsoft\Windows\DeviceGuard -ClassName Win32_DeviceGuard -ErrorAction Stop
        Say "[real SAC 1: DeviceGuard] kernel CI enforcement=$($dg.CodeIntegrityPolicyEnforcementStatus), user-mode CI enforcement=$($dg.UsermodeCodeIntegrityPolicyEnforcementStatus) (0 off, 1 audit, 2 enforced)"
    } catch {
        Say "[real SAC 1: DeviceGuard] not answered: $($_.Exception.Message)"
    }
    $all = @(RealSac-Policies)
    Say "[real SAC 1: citool -lp] $($all.Count) policies: $(($all | ForEach-Object { "$($_.FriendlyName) enforced=$($_.IsEnforced) system=$($_.IsSystemPolicy)" }) -join '; ')"
    $files = foreach ($g in $rsGuidOn, $rsGuidEval, $rsGuidAuditNoIsg) { "$g.cip=$(Test-Path "$rsActive\$g.cip")" }
    Say "[real SAC 1: SAC policy files in CiPolicies\Active] $($files -join ', '); all .cip there: $((Get-ChildItem $rsActive -Filter *.cip -ErrorAction SilentlyContinue | ForEach-Object Name) -join ', ')"
    $named = @(Get-ChildItem "$env:SystemRoot\System32\CodeIntegrity" -Recurse -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -match '[0-9]283ac0f' })
    Say "[real SAC 1: files named for a SAC policy under System32\CodeIntegrity] $($named.Count) $(($named | ForEach-Object { $_.FullName.Substring($env:SystemRoot.Length + 1) }) -join ', ')"
    Say "[real SAC 1: SmartAppControl.xml example] $(Test-Path "$env:SystemRoot\schemas\CodeIntegrity\ExamplePolicies\SmartAppControl.xml")"
}

function RealSac-MpCmdRun {
    $platform = Get-ChildItem "$env:ProgramData\Microsoft\Windows Defender\Platform" -Directory -ErrorAction SilentlyContinue |
        Sort-Object { try { [version](($_.Name -split '-')[0]) } catch { [version]'0.0' } } | Select-Object -Last 1
    $candidates = @()
    if ($platform) { $candidates += "$($platform.FullName)\MpCmdRun.exe" }
    $candidates += "$env:ProgramFiles\Windows Defender\MpCmdRun.exe"
    $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}

# Defender as the image has it: a scan of each file (no remediation, so the file stays for the
# lines after), and the Defender events of this job. No exclusion is added.
function RealSac-Defender([datetime]$since) {
    $mp = RealSac-MpCmdRun
    if (-not $mp) { Say '[real SAC 4: Defender] MpCmdRun.exe is not on this machine; the scans are skipped' }
    else {
        Say "[real SAC 4: Defender] $mp"
        $targets = @("$objnode\bin\objhost.exe", "$objnode\bin\probe_rt.dll", "$objnode\bin\goofi_rt.dll", "$objnode\baseline-probe", "$objnode\mini\bin\rustc.exe") | Where-Object { Test-Path $_ }
        foreach ($f in $targets) {
            Five "real SAC 4: Defender scan of $(Split-Path -Leaf $f)" {
                (& $mp -Scan -ScanType 3 -File $f -DisableRemediation 2>&1 | Out-String) -split "`r?`n" | Where-Object { $_ -match 'found|Threat|Resources|error|0x8' } | ForEach-Object { $_.Trim() }
            }
        }
    }
    $found = @(Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-Windows Defender/Operational'; Id = $rsDefenderEvents; StartTime = $since } -ErrorAction SilentlyContinue)
    Say "[real SAC 4: Defender events since $($since.ToString('HH:mm:ss'))] $($found.Count)"
    $rows = foreach ($e in $found) {
        $d = @{}
        foreach ($x in ([xml]$e.ToXml()).Event.EventData.Data) { $d[[string]$x.Name] = [string]$x.'#text' }
        "{0} | threat {1} | path {2} | process {3}" -f $e.Id, $d['Threat Name'], $d['Path'], $d['Process Name']
    }
    $rows | Group-Object | Sort-Object Name | Select-Object -First 30 | ForEach-Object { Say "    x$($_.Count) $($_.Name)" }
    if (Get-Command Get-MpThreatDetection -ErrorAction SilentlyContinue) {
        $det = @(Get-MpThreatDetection -ErrorAction SilentlyContinue | Where-Object { $_.InitialDetectionTime -ge $since })
        Say "[real SAC 4: Defender detections since $($since.ToString('HH:mm:ss'))] $($det.Count) $(($det | ForEach-Object { "$($_.ThreatID) $($_.Resources -join ' ')" }) -join '; ')"
    }
}

# The DLL names a PE file imports (the import and the delay-import tables), read from the file.
function RealSac-Imports([string]$file) {
    $b = [IO.File]::ReadAllBytes($file)
    $pe = [BitConverter]::ToInt32($b, 0x3C)
    if ([BitConverter]::ToUInt32($b, $pe) -ne 0x4550) { throw "$file is not a PE file" }
    $coff = $pe + 4
    $nSec = [BitConverter]::ToUInt16($b, $coff + 2)
    $optSize = [BitConverter]::ToUInt16($b, $coff + 16)
    $opt = $coff + 20
    $dirs = if ([BitConverter]::ToUInt16($b, $opt) -eq 0x20b) { $opt + 112 } else { $opt + 96 }
    $secs = $opt + $optSize
    $toOff = {
        param([long]$rva)
        for ($i = 0; $i -lt $nSec; $i++) {
            $s = $secs + 40 * $i
            $va = [long][BitConverter]::ToUInt32($b, $s + 12)
            $size = [Math]::Max([long][BitConverter]::ToUInt32($b, $s + 8), [long][BitConverter]::ToUInt32($b, $s + 16))
            if ($rva -ge $va -and $rva -lt $va + $size) { return [int]($rva - $va + [long][BitConverter]::ToUInt32($b, $s + 20)) }
        }
        return -1
    }
    $names = New-Object System.Collections.Generic.List[string]
    # (directory index, descriptor size, offset of the name RVA): imports 1, delay imports 13.
    foreach ($spec in @(@(1, 20, 12), @(13, 32, 4))) {
        $rva = [long][BitConverter]::ToUInt32($b, $dirs + 8 * $spec[0])
        if ($rva -eq 0) { continue }
        $o = & $toOff $rva
        while ($o -ge 0 -and $o + $spec[1] -le $b.Length) {
            $nameRva = [long][BitConverter]::ToUInt32($b, $o + $spec[2])
            if ($nameRva -eq 0) { break }
            $n = & $toOff $nameRva
            if ($n -ge 0) {
                $end = $n
                while ($end -lt $b.Length -and $b[$end] -ne 0) { $end++ }
                $names.Add([Text.Encoding]::ASCII.GetString($b, $n, $end - $n))
            }
            $o += $spec[1]
        }
    }
    return , $names.ToArray()
}

# What each shipped PE file needs of the C runtime: a clean Windows has ucrtbase.dll and the
# api-ms-win-crt-* sets (the Universal CRT is part of Windows 10 and later), not vcruntime140*.dll
# nor msvcp140*.dll (the Visual C++ Redistributable), unless a program ships them beside itself.
function RealSac-CRuntime {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $dumpbin = if (Test-Path $vswhere) { & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\dumpbin.exe' | Select-Object -First 1 }
    Say "[real SAC 5: C runtime] method: $(if ($dumpbin) { "dumpbin $dumpbin" } else { 'the import tables, read in PowerShell' })"
    $files = @("$objnode\bin\objhost.exe", "$objnode\bin\probe_rt.dll", "$objnode\bin\goofi_rt.dll", "$objnode\mini\bin\rustc.exe")
    $files += @(Get-ChildItem "$objnode\mini\bin" -Filter 'rustc_driver-*.dll' -ErrorAction SilentlyContinue | Select-Object -First 1 | ForEach-Object FullName)
    $files += @(Get-ChildItem "$objnode\goofi-sdk" -Filter *.dll -ErrorAction SilentlyContinue | Select-Object -First 1 | ForEach-Object FullName)
    $pythons = @("$out\py-all\python.exe", (Get-Content "$out\ft.txt" -ErrorAction SilentlyContinue | Select-Object -First 1), (Get-Command python -ErrorAction SilentlyContinue).Source) | Where-Object { $_ -and (Test-Path $_) }
    foreach ($py in $pythons) {
        $files += $py
        $files += @(Get-ChildItem (Split-Path -Parent $py) -Filter 'python3*.dll' -ErrorAction SilentlyContinue | ForEach-Object FullName)
    }
    foreach ($f in ($files | Where-Object { $_ -and (Test-Path $_) })) {
        try {
            $needs = if ($dumpbin) {
                & $dumpbin /nologo /dependents $f | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() }
            } else {
                RealSac-Imports $f
            }
            $crt = @($needs | Where-Object { $_ -match '^(vcruntime140(_1)?|msvcp140.*|ucrtbase|api-ms-win-crt-.*)\.dll$' } | Sort-Object -Unique)
            $redist = @($crt | Where-Object { $_ -match '^(vcruntime|msvcp)' })
            $beside = @('vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll') | Where-Object { Test-Path (Join-Path (Split-Path -Parent $f) $_) }
            Say "[real SAC 5: C runtime] $f :: Visual C++ runtime imports: $(if ($redist.Count) { $redist -join ', ' } else { 'none' }) :: Universal CRT imports: $(@($crt | Where-Object { $_ -notmatch '^(vcruntime|msvcp)' }).Count) :: beside it: $(if ($beside) { $beside -join ', ' } else { 'none' }) :: all $(@($needs).Count) imports: $(@($needs) -join ', ')"
        } catch {
            Say "[real SAC 5: C runtime] $f :: FAILED :: $($_.Exception.Message)"
        }
    }
}

function RealSac-Run {
    $since = (Get-Date).AddMinutes(-120)
    Say '==== real Smart App Control: the state, the documented switch, the node path (r5/Q) ===='
    Part 'real SAC 1: facts' { RealSac-Facts }
    $original = RealSac-Value $rsKey $rsName
    Say "[real SAC] original $rsName=$original; the job puts it back at the end"

    Part 'real SAC 2a: evaluation' { RealSac-Attempt '2' '2a switch to evaluation' }
    $mode = RealSac-ModeName
    if ($mode -eq 'evaluation') {
        Part 'real SAC 3: evaluation' { RealSac-NodePath 'evaluation' }
        Part 'real SAC 3: evaluation + audit' { RealSac-AuditSwap }
    } elseif ($mode -eq 'on') {
        Part 'real SAC 3: on' { RealSac-NodePath 'on' }
    } else {
        Say "[real SAC 3] skipped: Windows reports mode $mode after the switch to evaluation, so real SAC cannot be met on this runner"
    }

    Part 'real SAC 4: Defender' { RealSac-Defender $since }
    Part 'real SAC 5: C runtime' { RealSac-CRuntime }

    # LAST: an enforced SAC can block the runner's own unsigned tools. Everything above is printed.
    Part 'real SAC 2b: on' {
        try {
            Say '[real SAC 2b] the switch to on follows; if the log ends after this line, enforcement stopped the runner'
            RealSac-Attempt '1' '2b switch to on'
            if ((RealSac-ModeName) -eq 'on') { RealSac-NodePath 'on' }
            else { Say "[real SAC 2b] skipped: Windows reports mode $(RealSac-ModeName) after the switch to on" }
        } finally {
            Say "[real SAC 2b: restore] $(RealSac-Write $original)"
            Say "[real SAC 2b: restore] $(RealSac-Refresh)"
            Start-Sleep -Seconds 5
            Say "[real SAC 2b: restore] after: $(RealSac-State)"
        }
    }
    Say '==== real Smart App Control: end ===='
}
