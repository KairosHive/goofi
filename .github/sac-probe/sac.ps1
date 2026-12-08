# A Smart App Control stand-in on a hosted runner: an App Control policy made from the SAC
# example policy (or Microsoft's template of it), with no cloud reputation, and one test signer
# that stands for "goofi is signed with a public certificate". Each stage prints what it found;
# nothing here decides a build.
param([Parameter(Mandatory = $true)][string]$Stage)

$ErrorActionPreference = 'Continue'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$out = Join-Path $env:RUNNER_TEMP 'sac'
$bin = Join-Path $out 'bin'
$tc = Join-Path $out 'tc'
$xml = Join-Path $out 'sim.xml'
$policyName = 'goofi-sac-sim'
New-Item -ItemType Directory -Force $out, $bin | Out-Null

function Say([string]$text) { Write-Host $text }

# One command, with what it printed and how it ended. A launch the policy refuses is an answer.
function Try-Run([string]$label, [scriptblock]$body) {
    $global:LASTEXITCODE = $null
    try {
        $text = (& $body 2>&1 | Out-String).Trim()
        Say "[$label] exit=$LASTEXITCODE :: $text"
    } catch {
        Say "[$label] REFUSED :: $($_.Exception.Message)"
    }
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

function Show-Options([string]$path) {
    Select-String -Path $path -Pattern '<Option>|<Signer |CertRoot|<Setting |<SigningScenario ' | ForEach-Object { Say $_.Line.Trim() }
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
    $listed | Format-List FriendlyName, PolicyID, Version, IsEnforced, IsAuthorized, IsOnDisk, IsSignedPolicy, IsSystemPolicy | Out-String | Write-Host
}

function Events([datetime]$since) {
    Start-Sleep -Seconds 3
    $ids = 3076, 3077, 3033, 3034, 3114
    $found = Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = $ids; StartTime = $since } -ErrorAction SilentlyContinue
    $rows = foreach ($e in $found) {
        $data = @{}
        foreach ($d in ([xml]$e.ToXml()).Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
        [pscustomobject]@{
            Id      = $e.Id
            File    = [string]$data['File Name']
            Process = [string]$data['Process Name']
            Policy  = [string]$data['PolicyName']
        }
    }
    return @($rows)
}

function Show-Events([datetime]$since, [string]$label) {
    $rows = @(Events $since)
    Say "---- CodeIntegrity events ($label): $($rows.Count) ----"
    $rows | Group-Object Id, File, Process, Policy | Sort-Object Name | ForEach-Object {
        $r = $_.Group[0]
        Say ("{0} x{1} | {2} | by {3} | {4}" -f $r.Id, $_.Count, $r.File, (Split-Path -Leaf $r.Process), $r.Policy)
    }
    return $rows
}

function Sysroot { (& rustc --print sysroot | Out-String).Trim() }

switch ($Stage) {

'inventory' {
    Get-ComputerInfo -Property WindowsProductName, OsVersion, OsBuildNumber, OsArchitecture | Format-List | Out-String | Write-Host
    Get-Command citool.exe -ErrorAction SilentlyContinue | Format-List Source, Version | Out-String | Write-Host
    Get-Module -ListAvailable ConfigCI | Format-List Name, Version | Out-String | Write-Host
    $state = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\CI\Policy' -ErrorAction SilentlyContinue
    Say "VerifiedAndReputablePolicyState: $($state.VerifiedAndReputablePolicyState)"
    $examples = "$env:windir\schemas\CodeIntegrity\ExamplePolicies"
    Get-ChildItem $examples -ErrorAction SilentlyContinue | Select-Object Name, Length | Format-Table | Out-String | Write-Host
    Say '---- policies active before ----'
    citool.exe -lp -json | Out-String | Write-Host
    $sac = Join-Path $examples 'SmartAppControl.xml'
    if (Test-Path $sac) {
        Say '---- SmartAppControl.xml: options, signers, settings ----'
        Show-Options $sac
        Say '---- SmartAppControl.xml: whole ----'
        Get-Content $sac | Write-Host
    } else {
        Say 'SmartAppControl.xml is NOT on this image'
    }
    Say '---- rule option numbers ----'
    Set-RuleOption -Help | Out-String | Write-Host
    Say '---- rust ----'
    rustc -vV | Out-String | Write-Host
}

'prepare' {
    $release = Join-Path $here 'target\release'
    Copy-Item "$release\probe.exe" "$bin\probe.exe" -Force
    Copy-Item "$release\probe.exe" "$bin\probe-signed.exe" -Force
    Copy-Item "$release\victim-exe.exe" "$bin\victim-exe.exe" -Force
    Copy-Item "$release\victim-exe.exe" "$bin\victim-exe-localroot.exe" -Force
    Copy-Item "$release\victim_dll.dll" "$bin\victim_dll.dll" -Force

    # The signer the policy trusts: the stand-in for a public certificate. RSA: SAC takes no ECC.
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=goofi-test-signer' -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddDays(30)
    Export-Certificate -Cert $cert -FilePath "$out\test.cer" | Out-Null
    # A second signer the policy does NOT name, but which this machine is told to trust as a root.
    $other = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=goofi-local-root-only' -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddDays(30)
    Export-Certificate -Cert $other -FilePath "$out\other.cer" | Out-Null
    Import-Certificate -FilePath "$out\other.cer" -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
    Import-Certificate -FilePath "$out\other.cer" -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null

    Set-AuthenticodeSignature -FilePath "$bin\probe-signed.exe" -Certificate $cert -HashAlgorithm SHA256 | Format-List Status, StatusMessage | Out-String | Write-Host
    Set-AuthenticodeSignature -FilePath "$bin\victim-exe-localroot.exe" -Certificate $other -HashAlgorithm SHA256 | Format-List Status, StatusMessage | Out-String | Write-Host

    # The toolchain as goofi would bundle it: every EXE and DLL signed by the test signer.
    $sysroot = Sysroot
    Say "toolchain: $sysroot"
    robocopy $sysroot $tc /E /NFL /NDL /NJH /NJS /XD doc | Out-Null
    $pe = Get-ChildItem $tc -Recurse -Include *.exe, *.dll
    $before = $pe | ForEach-Object { (Get-AuthenticodeSignature $_.FullName).Status } | Group-Object | ForEach-Object { "$($_.Name)=$($_.Count)" }
    Say "toolchain PE files: $($pe.Count); signature state as shipped: $($before -join ', ')"
    foreach ($f in $pe) { Set-AuthenticodeSignature -FilePath $f.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    Say 'toolchain copy signed with the test signer'
    $pe | ForEach-Object { $_.FullName.Substring($tc.Length + 1) } | Sort-Object | Write-Host

    # The policy, from the SAC example where the image has it.
    $sac = "$env:windir\schemas\CodeIntegrity\ExamplePolicies\SmartAppControl.xml"
    $made = $false
    if (Test-Path $sac) {
        Copy-Item $sac $xml -Force
        try {
            Set-Opt $xml 'Enabled:Conditional Windows Lockdown Policy' $false
            ConvertFrom-CIPolicy -XmlFilePath $xml -BinaryFilePath "$out\trial.cip" | Out-Null
            $made = $true
            Say 'policy base: SmartAppControl.xml of this image'
        } catch {
            Say "SmartAppControl.xml does not convert: $($_.Exception.Message)"
        }
    }
    if (-not $made) {
        Invoke-WebRequest 'https://raw.githubusercontent.com/MicrosoftDocs/WDAC-Toolkit/main/WDAC-Policy-Wizard/app/Resources/policyTemplates/SignedReputable.xml' -OutFile $xml
        Set-Opt $xml 'Enabled:Conditional Windows Lockdown Policy' $false
        Say 'policy base: SignedReputable.xml from the WDAC wizard (derived from SAC by Microsoft)'
    }
    Set-Opt $xml 'Enabled:Intelligent Security Graph Authorization' $false
    Set-Opt $xml 'Enabled:Invalidate EAs on Reboot' $false
    Set-Opt $xml 'Enabled:Unsigned System Integrity Policy' $true
    Set-Opt $xml 'Enabled:Update Policy No Reboot' $true
    Set-Opt $xml 'Disabled:Script Enforcement' $true
    Set-CIPolicyIdInfo -FilePath $xml -PolicyName $policyName -ResetPolicyID | Out-String | Write-Host
    Add-SignerRule -FilePath $xml -CertificatePath "$out\test.cer" -User
    Say '---- the stand-in policy: options, signers ----'
    Show-Options $xml
}

'baseline' {
    Say '==== no policy: every way of running code works ===='
    Try-Run 'unsigned host, dll' { & "$bin\probe.exe" dll "$bin\victim_dll.dll" }
    Try-Run 'unsigned host, exe' { & "$bin\probe.exe" exe "$bin\victim-exe.exe" }
    Try-Run 'unsigned host, rawmap' { & "$bin\probe.exe" rawmap }
    Try-Run 'unsigned host, jit' { & "$bin\probe.exe" jit }
    Try-Run 'unsigned host, precompile' { & "$bin\probe.exe" precompile "$out\a.cwasm" }
    Try-Run 'unsigned host, cwasm' { & "$bin\probe.exe" cwasm "$out\a.cwasm" }
}

'audit' {
    Deploy $true '1.0.0.0'
    $t0 = Get-Date
    Say '==== audit: what the policy WOULD block ===='
    Try-Run 'unsigned host' { & "$bin\probe.exe" jit }
    Try-Run 'signed host, dll (unsigned, built here)' { & "$bin\probe-signed.exe" dll "$bin\victim_dll.dll" }
    Try-Run 'signed host, exe (unsigned, built here)' { & "$bin\probe-signed.exe" exe "$bin\victim-exe.exe" }
    Try-Run 'signed host, exe (signed by a locally trusted root)' { & "$bin\probe-signed.exe" exe "$bin\victim-exe-localroot.exe" }
    Try-Run 'signed host, rawmap' { & "$bin\probe-signed.exe" rawmap }
    Try-Run 'signed host, jit' { & "$bin\probe-signed.exe" jit }
    Try-Run 'signed host, precompile' { & "$bin\probe-signed.exe" precompile "$out\b.cwasm" }
    Try-Run 'signed host, cwasm' { & "$bin\probe-signed.exe" cwasm "$out\b.cwasm" }
    $probeRows = Show-Events $t0 'probes'

    $t1 = Get-Date
    Say '==== audit: the stock toolchain (rustup), a build script and a proc macro ===='
    $env:CARGO_TARGET_DIR = "$out\t-bs-audit"
    Try-Run 'cargo build, build script' { & cargo build --offline --manifest-path "$here\fixtures\bs\Cargo.toml" }
    $env:CARGO_TARGET_DIR = "$out\t-pm-audit"
    Try-Run 'cargo build, proc macro' { & cargo build --offline --manifest-path "$here\fixtures\pm\Cargo.toml" }
    Remove-Item Env:\CARGO_TARGET_DIR
    Try-Run 'rustc to wasm' { & rustc --target wasm32-unknown-unknown --crate-type cdylib -C opt-level=2 -o "$out\node-audit.wasm" "$here\fixtures\node.rs" }
    Try-Run 'signed host, wasmfile' { & "$bin\probe-signed.exe" wasmfile "$out\node-audit.wasm" }
    [void](Show-Events $t1 'stock toolchain')

    $t2 = Get-Date
    Say '==== audit: the signed toolchain copy, wasm only ===='
    Try-Run 'signed rustc to wasm' { & "$tc\bin\rustc.exe" --target wasm32-unknown-unknown --crate-type cdylib -C opt-level=2 -o "$out\node-audit2.wasm" "$here\fixtures\node.rs" }
    Try-Run 'signed host, wasmfile' { & "$bin\probe-signed.exe" wasmfile "$out\node-audit2.wasm" }
    $signedRows = Show-Events $t2 'signed toolchain to wasm'

    $t3 = Get-Date
    Say '==== audit: Python and one wheel with native code ===='
    Try-Run 'python' { & python -c "import sys; print(sys.version, sys.executable)" }
    Try-Run 'venv' { & python -m venv "$out\venv" }
    Try-Run 'pip install numpy' { & "$out\venv\Scripts\python.exe" -m pip install --quiet numpy }
    Try-Run 'import numpy' { & "$out\venv\Scripts\python.exe" -c "import numpy; print(numpy.__version__)" }
    [void](Show-Events $t3 'python')

    # The gate for the enforced stage: the policy must be live, and must trust the test signer.
    $live = @($probeRows | Where-Object { $_.File -like '*victim-exe.exe' }).Count -gt 0
    $trusted = @((@($probeRows) + @($signedRows)) | Where-Object { $_.File -like '*probe-signed.exe' -or $_.File -like "*\sac\tc\*" }).Count -eq 0
    Say "gate: policy live=$live, test signer trusted=$trusted"
    Set-Content "$out\gate.txt" "$live $trusted"
}

'enforce' {
    $gate = Get-Content "$out\gate.txt" -ErrorAction SilentlyContinue
    if ($gate -ne 'True True') {
        Say "not enforcing: the audit stage said `"$gate`" (policy live, test signer trusted)"
        exit 1
    }
    $t0 = Get-Date
    try {
        Deploy $false '1.0.0.1'
        $t0 = Get-Date
        Say '==== enforced: the broken variant, a native artifact built on this machine ===='
        Try-Run 'unsigned host starts at all' { & "$bin\probe.exe" jit }
        Try-Run 'signed host, dll (unsigned, built here)' { & "$bin\probe-signed.exe" dll "$bin\victim_dll.dll" }
        Try-Run 'signed host, exe (unsigned, built here)' { & "$bin\probe-signed.exe" exe "$bin\victim-exe.exe" }
        Try-Run 'signed host, exe (signed by a locally trusted root)' { & "$bin\probe-signed.exe" exe "$bin\victim-exe-localroot.exe" }
        Try-Run 'signed rustc builds a native dll' { & "$tc\bin\rustc.exe" --crate-type cdylib -C opt-level=1 -o "$out\fresh.dll" "$here\fixtures\fresh.rs" }
        Try-Run 'signed host, dll (built just now by signed rustc)' { & "$bin\probe-signed.exe" dll "$out\fresh.dll" }
        $env:RUSTC = "$tc\bin\rustc.exe"
        $env:CARGO_TARGET_DIR = "$out\t-bs-enforced"
        Try-Run 'signed cargo, build script' { & "$tc\bin\cargo.exe" build --offline --manifest-path "$here\fixtures\bs\Cargo.toml" }
        $env:CARGO_TARGET_DIR = "$out\t-pm-enforced"
        Try-Run 'signed cargo, proc macro' { & "$tc\bin\cargo.exe" build --offline --manifest-path "$here\fixtures\pm\Cargo.toml" }
        Remove-Item Env:\CARGO_TARGET_DIR
        Remove-Item Env:\RUSTC
        Try-Run 'import numpy' { & "$out\venv\Scripts\python.exe" -c "import numpy; print(numpy.__version__)" }

        Say '==== enforced: the proposed path, code that stays in memory ===='
        Try-Run 'signed host, rawmap' { & "$bin\probe-signed.exe" rawmap }
        Try-Run 'signed host, jit' { & "$bin\probe-signed.exe" jit }
        Try-Run 'signed host, precompile' { & "$bin\probe-signed.exe" precompile "$out\c.cwasm" }
        Try-Run 'signed host, cwasm' { & "$bin\probe-signed.exe" cwasm "$out\c.cwasm" }
        Try-Run 'signed rustc to wasm' { & "$tc\bin\rustc.exe" --target wasm32-unknown-unknown --crate-type cdylib -C opt-level=2 -o "$out\node-enforced.wasm" "$here\fixtures\node.rs" }
        Try-Run 'signed host, wasmfile' { & "$bin\probe-signed.exe" wasmfile "$out\node-enforced.wasm" }
    } finally {
        Deploy $true '1.0.0.2'
        Say 'remove the policy:'
        citool.exe --remove-policy (Policy-Guid) -json | Out-String | Write-Host
    }
    [void](Show-Events $t0 'enforced')
}

'census' {
    # Which native files of goofi's Python tier carry a signature, as PyPI and uv deliver them.
    $venv = Join-Path $out 'census'
    Try-Run 'uv' { & python -m pip install --quiet uv }
    Try-Run 'uv venv' { & python -m uv venv --python 3.12 --python-preference only-managed $venv }
    $packages = 'numpy scipy mne pylsl python-osc python-rtmidi mido websockets aiortc torch transformers diffusers mediapipe opencv-contrib-python onnxruntime cyndilib Pillow PyWavelets antropy networkx'.Split(' ')
    foreach ($package in $packages) {
        Try-Run "uv pip install $package" { & python -m uv pip install --quiet --python "$venv\Scripts\python.exe" $package }
    }
    $site = Join-Path $venv 'Lib\site-packages'
    $rows = Get-ChildItem $site -Recurse -Include *.pyd, *.dll, *.exe | ForEach-Object {
        $s = Get-AuthenticodeSignature $_.FullName
        [pscustomobject]@{
            Package = $_.FullName.Substring($site.Length + 1).Split('\')[0]
            Status  = [string]$s.Status
            Signer  = if ($s.SignerCertificate) { ($s.SignerCertificate.Subject -split ',')[0] } else { '' }
        }
    }
    Say "---- native files in site-packages: $(@($rows).Count) ----"
    $rows | Group-Object Package, Status, Signer | Sort-Object Name | ForEach-Object { Say ("{0,5}  {1}" -f $_.Count, $_.Name) }

    Say '---- the interpreters and the tools ----'
    $real = (& "$venv\Scripts\python.exe" -c "import sys; print(sys.base_prefix)" | Out-String).Trim()
    $stock = Split-Path -Parent (Get-Command python).Source
    $uv = (& python -c "import uv; print(uv.find_uv_bin())" | Out-String).Trim()
    foreach ($place in @(@('uv-managed python (python-build-standalone)', $real), @('runner python (python.org build)', $stock), @('rustup toolchain', (Sysroot)))) {
        $pe = Get-ChildItem $place[1] -Recurse -Include *.exe, *.dll, *.pyd -ErrorAction SilentlyContinue | Where-Object { $_.FullName -notlike '*site-packages*' }
        $states = $pe | ForEach-Object { $s = Get-AuthenticodeSignature $_.FullName; "$($s.Status) $(if ($s.SignerCertificate) { ($s.SignerCertificate.Subject -split ',')[0] })" } | Group-Object | ForEach-Object { "$($_.Count) x $($_.Name)" }
        Say "$($place[0]) at $($place[1]): $($states -join '; ')"
    }
    foreach ($file in @($uv, "$venv\Scripts\python.exe", (Get-Command git).Source, (Get-Command node).Source)) {
        $s = Get-AuthenticodeSignature $file
        Say "$file : $($s.Status) $(if ($s.SignerCertificate) { $s.SignerCertificate.Subject })"
    }
}

default { Say "unknown stage $Stage"; exit 2 }
}
