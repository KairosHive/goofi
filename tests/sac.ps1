# The gate of goofi under Smart App Control, on a Windows machine that is thrown away: it deploys
# a policy, as an administrator. The release files in `-Files` were signed by the certificate
# `CN=goofi-test` of this user's store. The policy is the example of Smart App Control that
# Windows has, enforced, with no answer from Microsoft's cloud. It trusts that certificate in the
# place of the publisher's, and the certificates on the Pythons that this checkout's build
# fetched: Smart App Control itself trusts their maker. Under it, `-Unsigned` (the program as
# the build left it) must not start. goofi starts in a new home: it fetches its Pythons, makes
# its environments, builds a Rust node that the user wrote and loads a Python node. It then
# starts four more times, each after a change of the Rust node. Windows must block no file.
#
#   powershell -File tests/sac.ps1 -Files <dir> -Unsigned <goofi.exe>
param([Parameter(Mandatory = $true)][string]$Files, [Parameter(Mandatory = $true)][string]$Unsigned)
$ErrorActionPreference = 'Stop'
$work = Join-Path $env:RUNNER_TEMP 'sac'
$root, $log, $policy = "$work\goofi", "$work\boot.log", "$work\policy.xml"
$env:GOOFI_HOME = "$work\home"
$custom = "$env:GOOFI_HOME\custom"
New-Item -ItemType Directory -Force $root, $custom | Out-Null
tar -xzf (Get-Item "$Files\*.tar.gz").FullName -C $root
Copy-Item $Unsigned "$root\goofi-unsigned.exe"
Copy-Item "$PSScriptRoot\..\backend\goofi-tests\fixtures\plugins\example\nodes\PluginNumber.rs" $custom
Set-Content "$custom\policy_python.py" @'
import goofi


class PolicyPython(goofi.SignalNode):
    """An array passed through whole."""

    INPUTS = {"data": goofi.InputSlot(goofi.DataType.ARRAY, required=True)}
    OUTPUTS = {"out": goofi.DataType.ARRAY}

    def process(self, data):
        return data.data, data
'@
$env:PATH = "$env:windir\System32;$env:windir"
$env:GOOFI_BOOT_ONLY = 1

# One start of `$program`, its output in the log: whether it ended well.
function Boot([string]$program) {
    cmd /c "`"$program`" --headless > `"$log`" 2>&1 < nul"
    $LASTEXITCODE -eq 0
}
function Stop-Gate([string]$why) {
    if (Test-Path $log) { Get-Content $log }
    throw "sac: $why"
}

Copy-Item "$env:windir\schemas\CodeIntegrity\ExamplePolicies\SmartAppControl.xml" $policy
Set-ItemProperty $policy IsReadOnly $false
[xml]$rules = Get-Content $policy
$rules.SiPolicy.Rules.Rule | Where-Object { $_.Option -in 'Enabled:Conditional Windows Lockdown Policy', 'Enabled:Intelligent Security Graph Authorization', 'Enabled:Invalidate EAs on Reboot', 'Enabled:Audit Mode' } | ForEach-Object { $rules.SiPolicy.Rules.RemoveChild($_) | Out-Null }
$rules.Save($policy)
# An unsigned policy, which takes effect with no restart, and which rules no script.
6, 16, 11 | ForEach-Object { Set-RuleOption -FilePath $policy -Option $_ }
Set-CIPolicyIdInfo -FilePath $policy -PolicyName 'goofi-sac' -ResetPolicyID | Out-Null
$pythons = Get-ChildItem "$PSScriptRoot\..\target\goofi-runtime\python" -Recurse -Include *.exe, *.dll, *.pyd | ForEach-Object { (Get-AuthenticodeSignature $_.FullName).SignerCertificate }
$trusted = @(Get-ChildItem Cert:\CurrentUser\My | Where-Object Subject -eq 'CN=goofi-test') + @($pythons | Where-Object { $_ } | Sort-Object Thumbprint -Unique)
foreach ($certificate in $trusted) {
    Export-Certificate -Cert $certificate -FilePath "$work\$($certificate.Thumbprint).cer" | Out-Null
    Add-SignerRule -FilePath $policy -CertificatePath "$work\$($certificate.Thumbprint).cer" -User
    "the policy trusts $($certificate.Subject.Split(',')[0])"
}
$id = ([xml](Get-Content $policy)).SiPolicy.PolicyID
ConvertFrom-CIPolicy -XmlFilePath $policy -BinaryFilePath "$work\$id.cip" | Out-Null
try {
    citool.exe --update-policy "$work\$id.cip" -json
    Start-Sleep -Seconds 3
    $since = Get-Date
    if (Boot "$root\goofi-unsigned.exe") { Stop-Gate 'the policy let the unsigned program start: it rules nothing' }
    'sac: the policy refuses the unsigned program'
    foreach ($start in 1..5) {
        Add-Content "$custom\PluginNumber.rs" "// start $start"
        if (-not (Boot "$root\goofi.exe")) { Stop-Gate "start $start of the signed goofi failed" }
        $said = Get-Content $log -Raw
        foreach ($expected in 'Building native node PluginNumber.rs', 'signal:PluginNumber', 'signal:PolicyPython') {
            if ($said -notmatch [regex]::Escape($expected)) { Stop-Gate "start $start did not say '$expected'" }
        }
        foreach ($unavailable in 'signal:PluginNumber', 'signal:PolicyPython', 'signal:LFO') {
            if ($said -match [regex]::Escape("node ``$unavailable`` unavailable")) { Stop-Gate "start ${start}: $unavailable is not available" }
        }
        if ($start -eq 1) { $said }
        "sac: start $start built the changed node and opened it"
    }
    # The child of a hosted node opens the node as the program does, and each environment
    # imports what goofi put in it.
    $built = (Get-ChildItem "$env:GOOFI_HOME\runtime\*\build\out\*\PluginNumber" | Select-Object -First 1).FullName
    cmd /c "`"$root\goofi.exe`" host describe `"$built`" > nul 2>&1"
    if ($LASTEXITCODE -ne 0) { Stop-Gate 'the child of a hosted node did not open the node' }
    foreach ($environment in @('expressions', 'import numpy; numpy.zeros(3)'), @('nodes', 'import goofi, numpy')) {
        & (Get-Item "$env:GOOFI_HOME\runtime\*\python\$($environment[0])\Scripts\python.exe").FullName -c $environment[1]
        if ($LASTEXITCODE -ne 0) { Stop-Gate "the environment $($environment[0]) did not run '$($environment[1])'" }
    }
    Start-Sleep -Seconds 3
    $blocked = Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = 3077; StartTime = $since } -ErrorAction SilentlyContinue | ForEach-Object {
        (([xml]$_.ToXml()).Event.EventData.Data | Where-Object Name -eq 'File Name').'#text'
    } | Where-Object { $_ -notlike '*\goofi-unsigned.exe' } | Sort-Object -Unique
    if ($blocked) { Stop-Gate "Windows blocked: $($blocked -join '; ')" }
    'sac: passed'
} finally {
    citool.exe --remove-policy $id -json
}
