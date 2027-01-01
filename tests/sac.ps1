# goofi under Smart App Control, on a Windows machine that is thrown away: it deploys a policy, as
# an administrator. The release files in `-Files` (`goofi-dist <dir>`) are unpacked, and every
# program file of them is signed by a test certificate that stands for goofi's. The policy is the
# example of Smart App Control that Windows has, enforced, with no answer from Microsoft's cloud.
# An unsigned goofi is then refused; the signed one starts, builds a Rust node that was written
# under the policy, and opens it.
#
#   powershell -File tests/sac.ps1 -Files <dir>
param([Parameter(Mandatory = $true)][string]$Files)
$ErrorActionPreference = 'Stop'
$work = Join-Path $env:RUNNER_TEMP 'sac'
$root, $profile, $log = "$work\goofi", "$work\home", "$work\boot.log"
$source = "$PSScriptRoot\..\backend\goofi-tests\fixtures\plugins\example\nodes\PluginNumber.rs"
New-Item -ItemType Directory -Force $root, "$profile\.goofi\custom" | Out-Null
tar -xzf (Get-Item "$Files\*.tar.gz").FullName -C $root
$env:HOME = $env:USERPROFILE = $profile
$env:PATH = "$env:windir\System32;$env:windir"

# One start of `$program`, its output in the log: whether it ended well.
function Boot([string]$program) {
    $env:GOOFI_BOOT_ONLY = 1
    cmd /c "`"$program`" --headless > `"$log`" 2>&1 < nul"
    $LASTEXITCODE -eq 0
}
function Sign([string]$dir) {
    $bare = Get-ChildItem $dir -Recurse -File -Include *.exe, *.dll, *.pyd | Where-Object { $_.FullName -notlike '*\build\out\*' -and (Get-AuthenticodeSignature $_.FullName).Status -eq 'NotSigned' }
    $bare | ForEach-Object { Set-AuthenticodeSignature -FilePath $_.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    "signed $(@($bare).Count) files of $dir"
}
function Blocked([datetime]$since) {
    Start-Sleep -Seconds 2
    Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = 3077; StartTime = $since } -ErrorAction SilentlyContinue | ForEach-Object {
        $file = ([xml]$_.ToXml()).Event.EventData.Data | Where-Object { $_.Name -in 'File Name', 'Process Name' } | ForEach-Object { $_.'#text' }
        $file -join '  by  '
    } | Group-Object | Sort-Object Name | ForEach-Object { "  blocked x$($_.Count) $($_.Name)" }
}

"first start, no policy: $(Boot "$root\goofi.exe")"
$cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=goofi-test' -CertStoreLocation Cert:\CurrentUser\My
Export-Certificate -Cert $cert -FilePath "$work\test.cer" | Out-Null
Copy-Item "$root\goofi.exe" "$root\goofi-unsigned.exe"
Sign $root
Copy-Item "$work\home\.goofi" "$work\kept" -Recurse

$policy = "$work\policy.xml"
Copy-Item "$env:windir\schemas\CodeIntegrity\ExamplePolicies\SmartAppControl.xml" $policy
Set-ItemProperty $policy IsReadOnly $false
'Enabled:Conditional Windows Lockdown Policy', 'Enabled:Intelligent Security Graph Authorization', 'Enabled:Invalidate EAs on Reboot', 'Enabled:Audit Mode' | ForEach-Object {
    [xml]$x = Get-Content $policy
    $x.SiPolicy.Rules.Rule | Where-Object Option -eq $_ | ForEach-Object { $x.SiPolicy.Rules.RemoveChild($_) | Out-Null }
    $x.Save($policy)
}
6, 16, 11 | ForEach-Object { Set-RuleOption -FilePath $policy -Option $_ }
Set-CIPolicyIdInfo -FilePath $policy -PolicyName 'goofi-sac' -ResetPolicyID | Out-Null
Add-SignerRule -FilePath $policy -CertificatePath "$work\test.cer" -User
Select-String -Path $policy -Pattern '<Option>' | ForEach-Object { $_.Line.Trim() }
$id = ([xml](Get-Content $policy)).SiPolicy.PolicyID
ConvertFrom-CIPolicy -XmlFilePath $policy -BinaryFilePath "$work\$id.cip" | Out-Null
try {
    citool.exe --update-policy "$work\$id.cip" -json
    Start-Sleep -Seconds 3
    $t = Get-Date
    "enforced, the unsigned goofi starts: $(Boot "$root\goofi-unsigned.exe")"
    Get-Content $log | Select-Object -First 5
    "enforced, goofi with the Pythons as fetched: $(Boot "$root\goofi.exe")"
    Get-Content $log
    Blocked $t
    $t = Get-Date
    Sign "$profile\.goofi\runtime"
    Copy-Item $source "$profile\.goofi\custom\PluginNumber.rs"
    "enforced, goofi with signed Pythons and a new node: $(Boot "$root\goofi.exe")"
    Get-Content $log
    Blocked $t
    Get-ChildItem "$profile\.goofi\runtime\*\build\out\*\PluginNumber" | ForEach-Object { cmd /c "`"$root\goofi.exe`" host describe `"$($_.FullName)`" 2>&1" }
} finally {
    citool.exe --remove-policy $id -json
}
