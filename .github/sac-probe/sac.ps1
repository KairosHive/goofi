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

# Five runs of one command: each distinct answer, with how many runs gave it.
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

function States($files) {
    ($files | ForEach-Object { [string](Get-AuthenticodeSignature $_.FullName).Status } | Group-Object | ForEach-Object { "$($_.Name)=$($_.Count)" }) -join ', '
}

function Iscc {
    @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
}

# Run one installer without a window, then its uninstaller. A hung one is stopped by its pid.
function Step([string]$label, [string]$file, [string[]]$arguments) {
    try {
        $p = Start-Process -FilePath $file -ArgumentList $arguments -PassThru
        $null = $p.Handle
        if (-not $p.WaitForExit(180000)) {
            Stop-Process -Id $p.Id -Force
            Say "[$label] did not end in 180 s; stopped"
            return
        }
        Say "[$label] exit=$($p.ExitCode)"
    } catch {
        Say "[$label] REFUSED :: $($_.Exception.Message)"
    }
}

function Install([string]$form) {
    $setup = "$out\setup-$form.exe"
    if (-not (Test-Path $setup)) { Say "[installer $form] was not built"; return }
    $dir = "$out\inst-$form"
    Step "installer $form" $setup @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/CURRENTUSER', '/NORESTART', "/DIR=$dir", "/LOG=$out\inst-$form.log")
    Say "[installer $form] installed file present: $(Test-Path "$dir\probe-signed.exe"); uninstaller present: $(Test-Path "$dir\unins000.exe")"
    if (Test-Path "$dir\probe-signed.exe") { Try-Run "installed program, $form" { & "$dir\probe-signed.exe" jit } }
    if (Test-Path "$dir\unins000.exe") {
        Say "[uninstaller $form] signature: $((Get-AuthenticodeSignature "$dir\unins000.exe").Status)"
        Step "uninstaller $form" "$dir\unins000.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
        Start-Sleep -Seconds 3
        Say "[uninstaller $form] installed file still present: $(Test-Path "$dir\probe-signed.exe")"
    }
    Get-Content "$out\inst-$form.log" -ErrorAction SilentlyContinue | Select-String -Pattern 'error|denied|blocked|4551|fail' | Select-Object -First 12 | ForEach-Object { Say "    log: $($_.Line)" }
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
        $by = if ($r.Process) { Split-Path -Leaf $r.Process } else { '?' }
        Say ("{0} x{1} | {2} | by {3} | {4}" -f $r.Id, $_.Count, $r.File, $by, $r.Policy)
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

    # goofi's Python tier as it would ship: a standalone interpreter and packages with native
    # code. One tree as uv and PyPI deliver it, and one copy with every unsigned file signed.
    Try-Run 'uv' { & python -m pip install --quiet uv }
    $uv = (& python -c "import uv; print(uv.find_uv_bin())" | Out-String).Trim()
    Set-Content "$out\uv.txt" $uv
    $env:UV_PYTHON_INSTALL_DIR = "$out\pbs"
    Try-Run 'uv python install' { & $uv python install 3.12 }
    $stock = (Get-ChildItem "$out\pbs" -Directory | Where-Object { -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -and (Test-Path "$($_.FullName)\python.exe") } | Select-Object -First 1).FullName
    Say "standalone python: $stock"
    Set-Content "$out\stock.txt" $stock
    foreach ($package in 'numpy', 'scipy') {
        Try-Run "install $package" { & $uv pip install --quiet --python "$stock\python.exe" --system --break-system-packages $package }
    }
    robocopy $stock "$out\py-signed" /E /NFL /NDL /NJH /NJS | Out-Null
    $pe = Get-ChildItem "$out\py-signed" -Recurse -Include *.exe, *.dll, *.pyd
    Say "standalone python with numpy and scipy: $($pe.Count) PE files; as delivered: $(States $pe)"
    foreach ($f in $pe) {
        if ((Get-AuthenticodeSignature $f.FullName).Status -eq 'NotSigned') { Set-AuthenticodeSignature -FilePath $f.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    }
    Say "the signed copy: $(States $pe) (UnknownError is a signature whose root this machine does not trust; the policy names the signer)"
    $pe | Where-Object { (Get-AuthenticodeSignature $_.FullName).Status -eq 'NotSigned' } | Select-Object -First 10 | ForEach-Object { Say "    still unsigned: $($_.FullName)" }

    # A per-user installer of the common kind (Inno Setup), in two forms: only the outer file
    # signed after the build, and signed through the tool's own SignTool hook.
    if (-not (Iscc)) { Try-Run 'choco install innosetup' { & choco install innosetup -y --no-progress } }
    $iscc = Iscc
    Say "Inno Setup compiler: $iscc"
    if ($iscc) {
        Set-Content "$out\sign.ps1" @'
param([string]$File)
$cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq 'CN=goofi-test-signer' } | Select-Object -First 1
$r = Set-AuthenticodeSignature -FilePath $File -Certificate $cert -HashAlgorithm SHA256
if (-not $r.SignerCertificate) { exit 1 }
'@
        Set-Content "$out\probe.iss" @'
[Setup]
AppId=goofi-sac-probe-{#Form}
AppName=goofi-sac-probe-{#Form}
AppVersion=0.0.1
DefaultDirName={localappdata}\Programs\goofi-sac-probe-{#Form}
PrivilegesRequired=lowest
DisableProgramGroupPage=yes
DisableDirPage=yes
OutputDir={#Out}
OutputBaseFilename=setup-{#Form}
#ifdef Signed
SignTool=tsign
#endif

[Files]
Source: "{#Bin}\probe-signed.exe"; DestDir: "{app}"
'@
        Try-Run 'iscc, outer file signed after the build' { & $iscc /Q "/DForm=outer" "/DOut=$out" "/DBin=$bin" "$out\probe.iss" }
        if (Test-Path "$out\setup-outer.exe") { Set-AuthenticodeSignature -FilePath "$out\setup-outer.exe" -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
        $hook = '/Stsign=powershell.exe -NoProfile -ExecutionPolicy Bypass -File $q' + "$out\sign.ps1" + '$q $f'
        Try-Run 'iscc, signed through SignTool' { & $iscc /Q "/DForm=hook" "/DOut=$out" "/DBin=$bin" /DSigned $hook "$out\probe.iss" }
        foreach ($form in 'outer', 'hook') {
            if (Test-Path "$out\setup-$form.exe") { Say "setup-$form.exe: $((Get-AuthenticodeSignature "$out\setup-$form.exe").Status)" }
        }
    }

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
    $stock = Get-Content "$out\stock.txt"
    Try-Run 'python as delivered: numpy, scipy, ctypes' { & "$stock\python.exe" "$here\fixtures\pycheck.py" }
    Try-Run 'python, signed copy: numpy, scipy, ctypes' { & "$out\py-signed\python.exe" "$here\fixtures\pycheck.py" }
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

    $t4 = Get-Date
    Say '==== audit: the standalone Python tier, as delivered and signed ===='
    $stock = Get-Content "$out\stock.txt"
    Try-Run 'python as delivered: numpy, scipy, ctypes' { & "$stock\python.exe" "$here\fixtures\pycheck.py" }
    [void](Show-Events $t4 'python as delivered')
    $t5 = Get-Date
    Try-Run 'python, signed copy: numpy, scipy, ctypes' { & "$out\py-signed\python.exe" "$here\fixtures\pycheck.py" }
    [void](Show-Events $t5 'python, signed copy')

    $t6 = Get-Date
    Say '==== audit: a per-user installer, outer file signed ===='
    Install 'outer'
    [void](Show-Events $t6 'installer, outer file signed')
    $t7 = Get-Date
    Say '==== audit: a per-user installer, signed through SignTool ===='
    Install 'hook'
    [void](Show-Events $t7 'installer, signed through SignTool')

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
        Five 'unsigned host starts at all' { & "$bin\probe.exe" jit }
        Five 'signed host, dll (unsigned, built here)' { & "$bin\probe-signed.exe" dll "$bin\victim_dll.dll" }
        Five 'signed host, exe (unsigned, built here)' { & "$bin\probe-signed.exe" exe "$bin\victim-exe.exe" }
        Five 'signed host, exe (signed by a locally trusted root)' { & "$bin\probe-signed.exe" exe "$bin\victim-exe-localroot.exe" }
        Five 'signed rustc builds a native dll' { & "$tc\bin\rustc.exe" --crate-type cdylib -C opt-level=1 -o "$out\fresh.dll" "$here\fixtures\fresh.rs" }
        Five 'signed host, dll (built just now by signed rustc)' { & "$bin\probe-signed.exe" dll "$out\fresh.dll" }
        $env:RUSTC = "$tc\bin\rustc.exe"
        $env:CARGO_TARGET_DIR = "$out\t-bs-enforced"
        Five 'signed cargo, build script' { & "$tc\bin\cargo.exe" build --offline --manifest-path "$here\fixtures\bs\Cargo.toml" }
        $env:CARGO_TARGET_DIR = "$out\t-pm-enforced"
        Five 'signed cargo, proc macro' { & "$tc\bin\cargo.exe" build --offline --manifest-path "$here\fixtures\pm\Cargo.toml" }
        Remove-Item Env:\CARGO_TARGET_DIR
        Remove-Item Env:\RUSTC
        Five 'import numpy, venv of the runner python' { & "$out\venv\Scripts\python.exe" -c "import numpy; print(numpy.__version__)" }

        Say '==== enforced: the proposed path, code that stays in memory ===='
        Five 'signed host, rawmap' { & "$bin\probe-signed.exe" rawmap }
        Five 'signed host, jit' { & "$bin\probe-signed.exe" jit }
        Five 'signed host, precompile' { & "$bin\probe-signed.exe" precompile "$out\c.cwasm" }
        Five 'signed host, cwasm' { & "$bin\probe-signed.exe" cwasm "$out\c.cwasm" }
        Five 'signed rustc to wasm' { & "$tc\bin\rustc.exe" --target wasm32-unknown-unknown --crate-type cdylib -C opt-level=2 -o "$out\node-enforced.wasm" "$here\fixtures\node.rs" }
        Five 'signed host, wasmfile' { & "$bin\probe-signed.exe" wasmfile "$out\node-enforced.wasm" }

        Say '==== enforced: the Python tier ===='
        $stock = Get-Content "$out\stock.txt"
        $uv = Get-Content "$out\uv.txt"
        Five 'python as delivered: numpy, scipy, ctypes' { & "$stock\python.exe" "$here\fixtures\pycheck.py" }
        Five 'python, signed copy: numpy, scipy, ctypes' { & "$out\py-signed\python.exe" "$here\fixtures\pycheck.py" }
        Five 'uv.exe, signed by its publisher' { & $uv --version }
        Try-Run 'signed python: uv adds a wheel with native code at run time' { & $uv pip install --quiet --python "$out\py-signed\python.exe" --system --break-system-packages pillow }
        Try-Run 'signed python: pip adds the same wheel (no change if uv did)' { & "$out\py-signed\python.exe" -m pip install --quiet --disable-pip-version-check --no-warn-script-location pillow }
        Five 'signed python: import of that wheel' { & "$out\py-signed\python.exe" -c "from PIL import Image; print(Image.new('RGB', (2, 2)).size)" }

        Say '==== enforced: PowerShell, for an install script ===='
        Five 'powershell language mode' { & powershell.exe -NoProfile -Command '$ExecutionContext.SessionState.LanguageMode' }
        Five 'powershell runs a piped script' { & powershell.exe -NoProfile -Command "iex 'Write-Output piped-script-ran'" }

        Say '==== enforced: a per-user installer ===='
        Install 'outer'
        Install 'hook'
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
    $env:UV_PYTHON_INSTALL_DIR = "$out\pbs"
    Try-Run 'uv python install' { & python -m uv python install 3.12 }
    $managed = (Get-ChildItem "$out\pbs" -Directory | Where-Object { -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -and (Test-Path "$($_.FullName)\python.exe") } | Select-Object -First 1).FullName
    Try-Run 'uv venv' { & python -m uv venv --python "$managed\python.exe" $venv }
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
