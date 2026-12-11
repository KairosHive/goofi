# Task 4: the uv door under the Smart App Control stand-in of .github/sac-probe/sac.ps1 (copied
# from its prepare, audit, enforce and msaudit stages; that file is not changed), and under
# Microsoft's SmartAppControlAuditNoISG policy in audit mode. Facts only: the signature status
# that Windows reports and the CodeIntegrity events.
#
#   policy.ps1 -Stage prepare|install|audit|enforce|msaudit -Bins DIR -Key KEY -Uv UV.EXE -Tag TAG
#
# prepare  the test signer; signed copies of the launcher and the version program; the releases;
#          the wheel of the launcher (the scripts form) and the BROKEN wheel (an entry point);
#          the stand-in policy
# install  no policy: both wheels by `uv tool install` into two tool folders, the first run of
#          the scripts form (it places version 1.0.0), the signature status of every file
# audit    the stand-in in audit mode: what it would block
# enforce  the stand-in enforced, five runs of each start
# msaudit  Microsoft's policy in audit mode
param(
    [Parameter(Mandatory = $true)][string]$Stage,
    [Parameter(Mandatory = $true)][string]$Bins,
    [Parameter(Mandatory = $true)][string]$Key,
    [Parameter(Mandatory = $true)][string]$Uv,
    [Parameter(Mandatory = $true)][string]$Tag,
    # The interpreter request for the tool environment (Windows on Arm: uv downloads an x64
    # interpreter by default, and the tool environment then takes no win_arm64 wheel).
    [string]$PyReq = ''
)

$ErrorActionPreference = 'Continue'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$out = Join-Path $env:RUNNER_TEMP 'uvp'
$xml = Join-Path $out 'sim.xml'
$policyName = 'goofi-uv-sim'
$port = 28911
$root = Join-Path $env:LOCALAPPDATA 'Programs\goofi'
New-Item -ItemType Directory -Force $out | Out-Null

# The uv folders of the two forms, and of the interpreter that uv manages.
$env:UV_CACHE_DIR = "$out\cache"
$env:UV_PYTHON_INSTALL_DIR = "$out\py"
$env:UV_PYTHON_BIN_DIR = "$out\pybin"
$env:UV_NO_CONFIG = '1'
$env:UV_NO_PROGRESS = '1'
$tA = "$out\tA"; $bA = "$out\bA"; $tB = "$out\tB"; $bB = "$out\bB"

function Say([string]$text) { Write-Host $text }

function Try-Run([string]$label, [scriptblock]$body) {
    $global:LASTEXITCODE = $null
    try {
        $text = (& $body 2>&1 | Out-String).Trim()
        Say "[$label] exit=$LASTEXITCODE :: $text"
    } catch {
        Say "[$label] REFUSED :: $($_.Exception.Message)"
    }
}

function Five([string]$label, [scriptblock]$body) {
    $answers = foreach ($i in 1..5) {
        $global:LASTEXITCODE = $null
        try {
            $text = (& $body 2>&1 | Out-String).Trim()
            "exit=$LASTEXITCODE :: $text"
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

function Events([datetime]$since) {
    Start-Sleep -Seconds 3
    $found = Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = 3076, 3077, 3033, 3034; StartTime = $since } -ErrorAction SilentlyContinue
    $rows = foreach ($e in $found) {
        $data = @{}
        foreach ($d in ([xml]$e.ToXml()).Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
        [pscustomobject]@{ Id = $e.Id; File = [string]$data['File Name']; Process = [string]$data['Process Name']; Policy = [string]$data['PolicyName'] }
    }
    return @($rows)
}

function Show-Events([datetime]$since, [string]$label) {
    $rows = @(Events $since)
    Say "---- CodeIntegrity events ($label): $($rows.Count) ----"
    $rows | Group-Object Id, File, Process, Policy | Sort-Object Name | ForEach-Object {
        $r = $_.Group[0]
        $by = if ($r.Process) { Split-Path -Leaf $r.Process } else { '?' }
        Say ("{0} x{1} | {2} | by {3} | {4}" -f $r.Id, $_.Count, $r.File, $by, $r.Policy)
    }
    return $rows
}

function Chain([string]$file) {
    if (-not (Test-Path $file)) { return 'absent' }
    $s = Get-AuthenticodeSignature $file
    if (-not $s.SignerCertificate) { return [string]$s.Status }
    $chain = New-Object Security.Cryptography.X509Certificates.X509Chain
    $chain.ChainPolicy.RevocationMode = 'NoCheck'
    [void]$chain.Build($s.SignerCertificate)
    $names = @($chain.ChainElements | ForEach-Object { ($_.Certificate.Subject -split ',')[0] })
    "$($s.Status): $($names -join ' <- ')"
}

function Test-Signer { Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq 'CN=goofi-test-signer' } | Select-Object -First 1 }

# The files whose facts this task reads.
function Files {
    $managed = Get-ChildItem "$out\py" -Recurse -Filter python.exe -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName
    [ordered]@{
        'the launcher (signed copy)'                     = "$out\signed\goofi.exe"
        'the launcher, unsigned (control)'               = "$out\unsigned\goofi.exe"
        "uv's bin: goofi.exe of the scripts form"         = "$bA\goofi.exe"
        'the tool env: Scripts\goofi.exe of the scripts form' = "$tA\goofi\Scripts\goofi.exe"
        "BROKEN: uv's bin: goofi.exe of the entry point"  = "$bB\goofi.exe"
        'the tool env: Scripts\python.exe'               = "$tA\goofi\Scripts\python.exe"
        'the interpreter that uv manages'                = $managed
        "Astral's uv.exe"                                = $Uv
        "Astral's uvx.exe"                               = (Join-Path (Split-Path -Parent $Uv) 'uvx.exe')
        'version 1.0.0: goofi-app.exe'                   = "$root\versions\1.0.0\goofi-app.exe"
    }
}

function Starts([string]$mode) {
    $f = Files
    $py = $f['the interpreter that uv manages']
    $run = [ordered]@{
        'the launcher from uv''s bin starts'                    = { & "$bA\goofi.exe" --launcher-version }
        'the launcher from uv''s bin starts version 1.0.0'      = { & "$bA\goofi.exe" update status }
        'BROKEN: the entry point from uv''s bin starts'          = { & "$bB\goofi.exe" --launcher-version }
        'the unsigned launcher (control)'                       = { & "$out\unsigned\goofi.exe" --launcher-version }
        'uv.exe --version'                                      = { & $Uv --version }
        'the interpreter that uv manages'                       = { & $py -c "print('python runs')" }
        'the tool env Scripts\python.exe'                       = { & "$tA\goofi\Scripts\python.exe" -c "print('python runs')" }
    }
    foreach ($k in $run.Keys) {
        if ($mode -eq 'five') { Five $k $run[$k] } else { Try-Run $k $run[$k] }
    }
}

switch ($Stage) {
'prepare' {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=goofi-test-signer' -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddDays(30)
    Export-Certificate -Cert $cert -FilePath "$out\test.cer" | Out-Null
    New-Item -ItemType Directory -Force "$out\signed", "$out\unsigned", "$out\tree-v1", "$out\www\dist", "$out\wh", "$out\ep" | Out-Null
    Copy-Item "$Bins\goofi.exe" "$out\unsigned\goofi.exe" -Force
    Copy-Item "$Bins\goofi.exe" "$out\signed\goofi.exe" -Force
    Copy-Item "$Bins\goofi-app.exe" "$out\tree-v1\goofi-app.exe" -Force
    foreach ($f in "$out\signed\goofi.exe", "$out\tree-v1\goofi-app.exe") {
        Set-AuthenticodeSignature -FilePath $f -Certificate $cert -HashAlgorithm SHA256 | Out-Null
        Say "signed $f :: $(Chain $f)"
    }
    Set-Content "$out\tree-v1\asset.txt" 'asset of 1.0.0'
    & "$Bins\mkrelease.exe" release --key $Key --dist "$out\www\dist" --version 1.0.0 --tree "$out\tree-v1"
    & python -I "$here\wheel.py" --launcher "$out\signed\goofi.exe" --version 1.0.0 --tag $Tag --out "$out\wh"
    & python -I "$here\wheel.py" --launcher "$out\signed\goofi.exe" --version 1.0.0 --tag $Tag --out "$out\ep" --entry-point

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
}

'install' {
    Say "uv: $(& $Uv --version)"
    $http = Start-Process -FilePath python -ArgumentList '-m', 'http.server', '--bind', '127.0.0.1', '--directory', "$out\www", "$port" -PassThru -WindowStyle Hidden
    Start-Sleep -Seconds 2
    try {
        $req = @('--managed-python') + $(if ($PyReq) { @('--python', $PyReq) } else { @() })
        $env:UV_TOOL_DIR = $tA; $env:UV_TOOL_BIN_DIR = $bA
        Try-Run 'uv tool install, the scripts form' { & $Uv tool install goofi --no-index --find-links "$out\wh" @req }
        $env:UV_TOOL_DIR = $tB; $env:UV_TOOL_BIN_DIR = $bB
        Try-Run 'uv tool install, BROKEN: the entry point' { & $Uv tool install goofi --no-index --find-links "$out\ep" @req }
        Remove-Item Env:\UV_TOOL_DIR, Env:\UV_TOOL_BIN_DIR
        Try-Run 'first run: goofi update status (places version 1.0.0)' { & "$bA\goofi.exe" update status }
    } finally {
        Stop-Process -Id $http.Id -Force -ErrorAction SilentlyContinue
    }
    Say '---- signature status, as Windows reports it ----'
    $f = Files
    foreach ($k in $f.Keys) { Say "$k :: $($f[$k]) :: $(Chain $f[$k])" }
    Say "sha256 equal, uv's bin and the signed launcher: $((Get-FileHash "$bA\goofi.exe").Hash -eq (Get-FileHash "$out\signed\goofi.exe").Hash)"
}

'audit' {
    & wevtutil.exe sl Microsoft-Windows-CodeIntegrity/Operational /ms:268435456
    Deploy $true '1.0.0.0'
    $t0 = Get-Date
    Say '==== the stand-in in audit mode: what it would block ===='
    Starts 'once'
    $rows = Show-Events $t0 'audit'
    $live = @($rows | Where-Object { $_.File -like '*\unsigned\goofi.exe' }).Count -gt 0
    $trusted = @($rows | Where-Object { $_.File -like '*\signed\goofi.exe' -or $_.File -like '*\bA\goofi.exe' }).Count -eq 0
    Say "gate: policy live=$live, test signer trusted=$trusted"
    Set-Content "$out\gate.txt" "$live $trusted"
}

'enforce' {
    $gate = Get-Content "$out\gate.txt" -ErrorAction SilentlyContinue
    if ($gate -ne 'True True') {
        Say "not enforcing: the audit stage said `"$gate`" (policy live, test signer trusted)"
        exit 1
    }
    try {
        Deploy $false '1.0.0.1'
        $t0 = Get-Date
        Say '==== the stand-in enforced ===='
        Starts 'five'
    } finally {
        Deploy $true '1.0.0.4'
        Say 'remove the policy:'
        citool.exe --remove-policy (Policy-Guid) -json | Out-String | Write-Host
    }
    [void](Show-Events $t0 'enforced')
}

'msaudit' {
    $zip = "$out\sacaudit.zip"
    $dir = "$out\sacaudit"
    try {
        Invoke-WebRequest 'https://aka.ms/sacauditpolicies' -OutFile $zip -UseBasicParsing
        Expand-Archive $zip $dir -Force
    } catch {
        Say "msaudit: the policy archive was not fetched: $($_.Exception.Message)"
        break
    }
    $policy = Get-ChildItem $dir -Recurse -Filter 'SmartAppControlAuditNoISG.bin' | Select-Object -First 1
    if (-not $policy) { Say 'msaudit: the archive has no SmartAppControlAuditNoISG.bin'; break }
    Say 'msaudit: deploy:'
    citool.exe --update-policy $policy.FullName -json | Out-String | Write-Host
    Start-Sleep -Seconds 5
    $t0 = Get-Date
    Say "==== Microsoft's policy in audit mode ===="
    Try-Run 'a Windows program (control: no event)' { & "$env:SystemRoot\System32\where.exe" where.exe }
    Starts 'once'
    $rows = Show-Events $t0 'msaudit'
    if (-not @($rows | Where-Object { $_.File -like '*\unsigned\goofi.exe' }).Count) {
        Say 'msaudit: NO event for the unsigned launcher: the policy is not active on this machine, and the lines above say nothing'
    }
}
}
