# The release form of goofi under the Smart App Control stand-in of .github/sac-probe/sac.ps1 (its
# method copied; that file is not changed): an App Control policy made from the image's
# SmartAppControl.xml, no cloud reputation, one test signer that stands for goofi's certificate.
#
#   policy.ps1 -Stage sign|prepare|audit|enforce -Root <install root>
#
# sign     the test signer; every PE file of the install root signed by it: a file with no
#          signature gets it, a file that a vendor signed gets it beside the vendor's (/as); an
#          unsigned copy of the program is kept as the control
# prepare  the stand-in policy, from SmartAppControl.xml of this image
# audit    the policy in audit mode: one run of the pass lines; what the policy WOULD block
# enforce  the policy enforced: the control, five runs of the pass lines, what it blocked; the
#          policy is removed at the end
param(
    [Parameter(Mandatory = $true)][string]$Stage,
    [Parameter(Mandatory = $true)][string]$Root
)

$ErrorActionPreference = 'Continue'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$out = Join-Path $env:RUNNER_TEMP 'rp-policy'
$xml = Join-Path $out 'sim.xml'
$policyName = 'goofi-release-sim'
New-Item -ItemType Directory -Force $out | Out-Null

function Say([string]$text) { Write-Host $text }

function Five([string]$label, [scriptblock]$body) {
    $answers = foreach ($i in 1..5) {
        $global:LASTEXITCODE = $null
        try {
            $text = (& $body 2>&1 | Out-String).Trim()
            "exit=$LASTEXITCODE :: $($text.Substring(0, [Math]::Min(300, $text.Length)))"
        } catch {
            "REFUSED :: $($_.Exception.Message)"
        }
    }
    $answers | Group-Object | ForEach-Object { Say "[$label] x$($_.Count) $($_.Name)" }
}

function Set-Opt([string]$path, [string]$name, [bool]$present) {
    [xml]$x = Get-Content $path
    $uri = $x.DocumentElement.NamespaceURI
    $ns = New-Object System.Xml.XmlNamespaceManager($x.NameTable)
    $ns.AddNamespace('s', $uri)
    $rules = $x.SelectSingleNode('/s:SiPolicy/s:Rules', $ns)
    $have = $rules.SelectSingleNode("s:Rule[s:Option='$name']", $ns)
    if ($present -and -not $have) {
        $rule = $x.CreateElement('Rule', $uri)
        $option = $x.CreateElement('Option', $uri)
        $option.InnerText = $name
        [void]$rule.AppendChild($option)
        [void]$rules.AppendChild($rule)
    } elseif (-not $present -and $have) {
        [void]$rules.RemoveChild($have)
    }
    $x.Save($path)
}

function Policy-Guid { ([xml](Get-Content $xml)).SiPolicy.PolicyID }

function Deploy([bool]$audit, [string]$version) {
    Set-Opt $xml 'Enabled:Audit Mode' $audit
    Set-CIPolicyVersion -FilePath $xml -Version $version
    $cip = Join-Path $out ((Policy-Guid) + '.cip')
    ConvertFrom-CIPolicy -XmlFilePath $xml -BinaryFilePath $cip | Out-Null
    Say "deploy audit=$audit version=${version}:"
    citool.exe --update-policy $cip -json | Out-String | Write-Host
    Start-Sleep -Seconds 3
    $listed = (citool.exe -lp -json | Out-String | ConvertFrom-Json).Policies | Where-Object { $_.FriendlyName -eq $policyName }
    $listed | Format-List FriendlyName, PolicyID, Version, IsEnforced, IsAuthorized | Out-String | Write-Host
}

function Chain([string]$file) {
    if (-not $file) { return 'no file name in the event' }
    if (-not (Test-Path -LiteralPath $file)) { return 'absent now' }
    $s = Get-AuthenticodeSignature $file
    if (-not $s.SignerCertificate) { return [string]$s.Status }
    $chain = New-Object Security.Cryptography.X509Certificates.X509Chain
    $chain.ChainPolicy.RevocationMode = 'NoCheck'
    [void]$chain.Build($s.SignerCertificate)
    $names = @($chain.ChainElements | ForEach-Object { ($_.Certificate.Subject -split ',')[0] })
    "$($s.Status): $($names -join ' <- ')"
}

# `\Device\HarddiskVolumeN\...` of an event as a drive path: each drive's device, asked of Windows.
Add-Type -Namespace RP -Name Dos -MemberDefinition '[DllImport("kernel32.dll", CharSet = CharSet.Unicode)] public static extern uint QueryDosDevice(string name, System.Text.StringBuilder target, int max);'
$devices = @{}
foreach ($d in [System.IO.DriveInfo]::GetDrives()) {
    $letter = $d.Name.Substring(0, 2)
    $sb = New-Object System.Text.StringBuilder 1024
    if ([RP.Dos]::QueryDosDevice($letter, $sb, 1024) -gt 0) { $devices[$sb.ToString()] = $letter }
}
function Drive-Path([string]$file) {
    foreach ($dev in $devices.Keys) {
        if ($file.StartsWith("$dev\", [StringComparison]::OrdinalIgnoreCase)) { return $devices[$dev] + $file.Substring($dev.Length) }
    }
    $file
}

# Every CodeIntegrity event of a file since `$since`: the event, how often, the file, its signer
# state now, the process that loaded it. First a summary by folder, a hash folder named <key>.
function Show-Events([datetime]$since, [string]$label) {
    Start-Sleep -Seconds 3
    $found = Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = 3076, 3077, 3033, 3034; StartTime = $since } -ErrorAction SilentlyContinue
    $rows = foreach ($e in $found) {
        $data = @{}
        foreach ($d in ([xml]$e.ToXml()).Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
        # 3076/3077 name the file `File Name`; 3033/3034 name it `FileNameBuffer`.
        $file = if ($data['File Name']) { $data['File Name'] } else { $data['FileNameBuffer'] }
        $proc = if ($data['Process Name']) { $data['Process Name'] } else { $data['ProcessNameBuffer'] }
        [pscustomobject]@{ Id = $e.Id; File = [string]$file; Process = [string]$proc; Policy = [string]$data['PolicyName'] }
    }
    $rows = @($rows | Where-Object { $_.Policy -eq $policyName -or -not $_.Policy })
    Say "---- CodeIntegrity events ($label): $($rows.Count) ----"
    foreach ($r in $rows) {
        $r | Add-Member -NotePropertyName Path -NotePropertyValue (Drive-Path $r.File)
        $r | Add-Member -NotePropertyName By -NotePropertyValue $(if ($r.Process) { Split-Path -Leaf $r.Process } else { '?' })
        $folder = if ($r.Path) { (Split-Path -Parent $r.Path) -replace '\\[0-9a-f]{16}$', '\<key>' } else { '(no file name)' }
        $r | Add-Member -NotePropertyName Folder -NotePropertyValue $folder
    }
    $rows | Group-Object Id, Folder, By | Sort-Object Count -Descending | ForEach-Object {
        $r = $_.Group[0]
        $files = @($_.Group | Select-Object -ExpandProperty Path -Unique)
        Say ("BLOCKED-FOLDER {0} x{1} | {2} | {3} files | by {4}" -f $r.Id, $_.Count, $r.Folder, $files.Count, $r.By)
    }
    $rows | Group-Object Id, Path, By | Sort-Object Name | ForEach-Object {
        $r = $_.Group[0]
        Say ("BLOCKED-FILE {0} x{1} | {2} | {3} | by {4}" -f $r.Id, $_.Count, $r.Path, (Chain $r.Path), $r.By)
    }
}

function Test-Signer { Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq 'CN=goofi-test-signer' } | Select-Object -First 1 }

function Signtool {
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
    $all = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue | Sort-Object FullName
    $mine = $all | Where-Object { $_.FullName -like "*\$arch\*" } | Select-Object -Last 1 -ExpandProperty FullName
    if ($mine) { return $mine }
    $all | Where-Object { $_.FullName -like '*\x64\*' } | Select-Object -Last 1 -ExpandProperty FullName
}

function Checks([string]$label, [int]$runs) {
    $env:RP_ROOT = $Root
    $env:RP_LABEL = $label
    $env:RP_RUNS = "$runs"
    $env:RP_BROWSER = 'msedge'
    & node "$here\check.mjs" 2>&1 | ForEach-Object { Write-Host $_ }
    $code = $LASTEXITCODE
    Say "check.mjs exit=$code"
    if ($code -ne 0) { $script:status = 1 }
}

$status = 0

$program = Get-ChildItem "$Root\versions" -Recurse -Filter goofi.exe -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName
if (-not $program) { Say "no goofi.exe under $Root\versions"; exit 1 }
$control = Join-Path (Split-Path -Parent $program) 'goofi-control.exe'

switch ($Stage) {
'sign' {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=goofi-test-signer' -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddDays(30)
    Export-Certificate -Cert $cert -FilePath "$out\test.cer" | Out-Null
    New-Item -ItemType Directory -Force "$out\control" | Out-Null
    Copy-Item $program "$out\control\goofi.exe" -Force
    $signtool = Signtool
    Say "signtool: $signtool"
    $files = @(Get-ChildItem $Root -Recurse -File -Include *.exe, *.dll, *.pyd)
    $t0 = Get-Date
    $states = $files | ForEach-Object { [pscustomobject]@{ Path = $_.FullName; Status = [string](Get-AuthenticodeSignature $_.FullName).Status } }
    Say "PE files under the install root: $($files.Count); as delivered: $(($states | Group-Object Status | ForEach-Object { "$($_.Name)=$($_.Count)" }) -join ', ')"
    $bare = @($states | Where-Object { $_.Status -ne 'Valid' } | ForEach-Object { $_.Path })
    $vendor = @($states | Where-Object { $_.Status -eq 'Valid' } | ForEach-Object { $_.Path })
    $failed = 0
    for ($i = 0; $i -lt $bare.Count; $i += 100) {
        $chunk = $bare[$i..([Math]::Min($i + 99, $bare.Count - 1))]
        $text = (& $signtool sign /q /fd SHA256 /sha1 $cert.Thumbprint @chunk 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0) { $failed++; Say "signtool (no signature) exit=$LASTEXITCODE :: $($text.Substring(0, [Math]::Min(400, $text.Length)))" }
    }
    for ($i = 0; $i -lt $vendor.Count; $i += 100) {
        $chunk = $vendor[$i..([Math]::Min($i + 99, $vendor.Count - 1))]
        $text = (& $signtool sign /q /as /fd SHA256 /sha1 $cert.Thumbprint @chunk 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0) { $failed++; Say "signtool (/as beside a vendor) exit=$LASTEXITCODE :: $($text.Substring(0, [Math]::Min(400, $text.Length)))" }
    }
    # A batch stops at its first refusal: each file that is still unsigned is signed alone, and a
    # file that signtool refuses is named with its answer.
    foreach ($f in $bare) {
        if ((Get-AuthenticodeSignature $f).Status -ne 'NotSigned') { continue }
        $text = (& $signtool sign /q /fd SHA256 /sha1 $cert.Thumbprint $f 2>&1 | Out-String).Trim()
        $code = $LASTEXITCODE
        $text = $text -replace '\s+', ' '
        if ($code -ne 0) { $failed++; Say "UNSIGNED $f :: exit=$code :: $($text.Substring(0, [Math]::Min(900, $text.Length)))" }
    }
    $after = $files | ForEach-Object { [string](Get-AuthenticodeSignature $_.FullName).Status } | Group-Object | ForEach-Object { "$($_.Name)=$($_.Count)" }
    Say "signed: $($bare.Count) with no signature before, $($vendor.Count) beside a vendor's; failed signtool calls: $failed; now: $($after -join ', '); time $([int]((Get-Date) - $t0).TotalSeconds) s"
    # Beside the program, so the control finds the interpreter DLL as the program does.
    Copy-Item "$out\control\goofi.exe" (Join-Path (Split-Path -Parent $program) 'goofi-control.exe') -Force
    Say "the program: $(Chain $program)"
    Say "the control (an unsigned copy of the program, beside it): $(Chain $control)"
}

'prepare' {
    $sac = "$env:windir\schemas\CodeIntegrity\ExamplePolicies\SmartAppControl.xml"
    Copy-Item $sac $xml -Force
    Set-Opt $xml 'Enabled:Conditional Windows Lockdown Policy' $false
    Set-Opt $xml 'Enabled:Intelligent Security Graph Authorization' $false
    Set-Opt $xml 'Enabled:Invalidate EAs on Reboot' $false
    Set-Opt $xml 'Enabled:Unsigned System Integrity Policy' $true
    Set-Opt $xml 'Enabled:Update Policy No Reboot' $true
    Set-Opt $xml 'Disabled:Script Enforcement' $true
    Set-CIPolicyIdInfo -FilePath $xml -PolicyName $policyName -ResetPolicyID | Out-String | Write-Host
    Add-SignerRule -FilePath $xml -CertificatePath "$out\test.cer" -User
    Select-String -Path $xml -Pattern '<Option>|<Signer ' | ForEach-Object { Say $_.Line.Trim() }
    & wevtutil.exe sl Microsoft-Windows-CodeIntegrity/Operational /ms:268435456
}

'audit' {
    Deploy $true '1.0.0.0'
    $t0 = Get-Date
    Five 'audit: the unsigned control' { & $control session list }
    Checks 'audit' 1
    Show-Events $t0 'audit: what the stand-in WOULD block'
}

'enforce' {
    try {
        Deploy $false '1.0.0.1'
        $t0 = Get-Date
        Five 'enforced: the unsigned control' { & $control session list }
        Five 'enforced: the signed program' { & $program session list }
        Checks 'enforced' 5
        Show-Events $t0 'enforced: what the stand-in blocked'
    } finally {
        Deploy $true '1.0.0.2'
        Say 'remove the policy:'
        citool.exe --remove-policy (Policy-Guid) -json | Out-String | Write-Host
    }
}
}
exit $status
