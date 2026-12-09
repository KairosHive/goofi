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

# One program without a window, to its end: how it ended. A hung one is stopped by its pid.
function Step([string]$file, [string[]]$arguments) {
    try {
        $p = Start-Process -FilePath $file -ArgumentList $arguments -PassThru
        $null = $p.Handle
        if (-not $p.WaitForExit(180000)) {
            Stop-Process -Id $p.Id -Force
            return 'no end in 180 s, stopped'
        }
        return "exit=$($p.ExitCode)"
    } catch {
        return "REFUSED ($($_.Exception.Message))"
    }
}

# One installer, through `$times` cycles of install, run and uninstall: each distinct course,
# with how many cycles took it.
function Install([string]$form, [int]$times = 1) {
    $setup = "$out\setup-$form.exe"
    if (-not (Test-Path $setup)) { Say "[installer $form] was not built"; return }
    $dir = "$out\inst-$form"
    $courses = foreach ($i in 1..$times) {
        $course = 'setup ' + (Step $setup @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/CURRENTUSER', '/NORESTART', "/DIR=$dir", "/LOG=$out\inst-$form.log"))
        $course += "; program present=$(Test-Path "$dir\probe-signed.exe"), uninstaller present=$(Test-Path "$dir\unins000.exe")"
        if (Test-Path "$dir\probe-signed.exe") {
            $text = try { (& "$dir\probe-signed.exe" jit 2>&1 | Out-String).Trim() } catch { "REFUSED ($($_.Exception.Message))" }
            $course += "; program says: $text"
        }
        if (Test-Path "$dir\unins000.exe") {
            $course += "; uninstaller signature=$((Get-AuthenticodeSignature "$dir\unins000.exe").Status), " + (Step "$dir\unins000.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'))
            Start-Sleep -Seconds 3
            $course += ", program still present=$(Test-Path "$dir\probe-signed.exe")"
        }
        $course
    }
    $courses | Group-Object | ForEach-Object { Say "[installer $form] x$($_.Count) $($_.Name)" }
    Get-Content "$out\inst-$form.log" -ErrorAction SilentlyContinue | Select-String -Pattern 'error|denied|blocked|4551|fail' | Select-Object -First 12 | ForEach-Object { Say "    log: $($_.Line)" }
}

# A node file of goofi to WebAssembly: ONE rustc call from the minimal signed toolchain, against
# the SDK's .rlib files, with the proc-macro libraries of `$macros`. No cargo, and a PATH that
# holds Windows alone.
function Node-Build([string]$engine, [string]$file, [string]$macros, [string]$wasm) {
    $stem = [IO.Path]::GetFileNameWithoutExtension($file)
    New-Item -ItemType Directory -Force "$out\wrap" | Out-Null
    $wrapper = "$out\wrap\${engine}_$stem.rs"
    $path = $file -replace '\\', '/'
    Set-Content $wrapper "#[forbid(unsafe_code)]`n#[path = `"$path`"]`nmod node;`ngoofi_sdk::${engine}::cdylib!(node, `"$engine`", `"probe-sdk-hash`");"
    $ext = { param($name) (Get-ChildItem "$out\sdk\wasm" -Filter "lib$name-*.rlib" | Select-Object -First 1).FullName }
    $saved = $env:PATH
    $env:PATH = "$env:SystemRoot\System32"
    try {
        & "$out\mini\bin\rustc.exe" --edition 2021 --crate-name ("${engine}_$stem".ToLower()) --crate-type cdylib --target wasm32-wasip1 -C opt-level=3 -C debuginfo=0 -C strip=debuginfo `
            --extern "goofi_sdk=$(& $ext goofi_sdk)" --extern "goofi_core=$(& $ext goofi_core)" --extern "rustfft=$(& $ext rustfft)" --extern "realfft=$(& $ext realfft)" --extern "libm=$(& $ext libm)" `
            -L "dependency=$out\sdk\wasm" -L "dependency=$macros" -o $wasm $wrapper
    } finally {
        $env:PATH = $saved
    }
}

# The three nodes the stages build: an FFT (the largest crate), a reverb, a gain.
function Nodes {
    $repo = (Resolve-Path "$here\..\..").Path
    @(@('signal', "$repo\node-bundles\signal\Fft.rs"), @('audio', "$repo\node-bundles\audio\Reverb.rs"), @('audio', "$repo\node-bundles\audio\Gain.rs"))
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

# The reputation events (3090 allowed, 3091 would be blocked, 3092 blocked): how many of each,
# by what the two reputation sources answered.
function Show-Reputation([datetime]$since) {
    Start-Sleep -Seconds 3
    $found = Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = 3090, 3091, 3092; StartTime = $since } -ErrorAction SilentlyContinue
    $rows = foreach ($e in $found) {
        $data = @{}
        foreach ($d in ([xml]$e.ToXml()).Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
        "$($e.Id) | graph on=$($data['SmartlockerEnabled']) passes=$($data['PassesSmartlocker']) | installer on=$($data['ManagedInstallerEnabled']) passes=$($data['PassesManagedInstaller'])"
    }
    Say "---- reputation events: $(@($rows).Count) ----"
    $rows | Group-Object | Sort-Object Name | ForEach-Object { Say "$($_.Name) x$($_.Count)" }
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

# The events of the files under one directory: how many, and for how many distinct files.
function Count-Events([datetime]$since, [string]$under) {
    $rows = @(Events $since | Where-Object { $_.File -like "*\$under\*" })
    $files = @($rows | ForEach-Object { $_.File } | Sort-Object -Unique)
    Say "---- CodeIntegrity events for files under ${under}: $($rows.Count), for $($files.Count) distinct files ----"
    $rows | Group-Object Id | Sort-Object Name | ForEach-Object { Say "    event $($_.Name) x$($_.Count)" }
    $files | Select-Object -First 40 | ForEach-Object { Say "    $($_ -replace ('^.*\\' + [regex]::Escape($under) + '\\'), '')" }
}

# Who signed a file: the signer, the certificate that issued it, the root of the chain, the
# algorithm of the signer's key.
function Chain([string]$file) {
    $s = Get-AuthenticodeSignature $file
    if (-not $s.SignerCertificate) { return [string]$s.Status }
    $chain = New-Object Security.Cryptography.X509Certificates.X509Chain
    $chain.ChainPolicy.RevocationMode = 'NoCheck'
    [void]$chain.Build($s.SignerCertificate)
    $names = @($chain.ChainElements | ForEach-Object { ($_.Certificate.Subject -split ',')[0] })
    "$($s.Status): $($names -join ' <- ') [$($s.SignerCertificate.PublicKey.Oid.FriendlyName), $($s.SignerCertificate.SignatureAlgorithm.FriendlyName)]"
}

# The files of a tree that someone other than Microsoft signed (goofi's own signature apart).
function Vendor-Signed([string]$tree) {
    Get-ChildItem $tree -Recurse -Include *.exe, *.dll, *.pyd | Where-Object {
        $s = Get-AuthenticodeSignature $_.FullName
        $s.Status -eq 'Valid' -and $s.SignerCertificate.Subject -notmatch 'Microsoft'
    }
}

function Signtool {
    Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue | Where-Object { $_.FullName -like '*\x64\*' } | Sort-Object FullName | Select-Object -Last 1 -ExpandProperty FullName
}

function Test-Signer { Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq 'CN=goofi-test-signer' } | Select-Object -First 1 }

# One closure tree under the enforced policy, in three states of the files that a vendor signed:
# as the vendor signed them, with goofi's signature added beside the vendor's, and with goofi's
# signature in place of the vendor's.
function Closure-States([string]$label, [string]$python) {
    $tree = Split-Path -Parent $python
    $name = Split-Path -Leaf $tree
    $vendor = @(Vendor-Signed $tree)
    Say "$label tier: $($vendor.Count) files signed by a vendor that is not Microsoft"
    $vendor | ForEach-Object { Chain $_.FullName } | Group-Object | Sort-Object Name | ForEach-Object { Say "    x$($_.Count) $($_.Name)" }
    # Each of those files by itself under the policy, before any signature changes.
    if ($vendor.Count) {
        $vendor | ForEach-Object { Say "    $($_.FullName.Substring($tree.Length + 1)): $(((Chain $_.FullName) -split ' <- ')[0])" }
        $paths = @($vendor | ForEach-Object { $_.FullName })
        Five "$label tier, each vendor-signed file mapped alone" { & $python "$here\fixtures\pysweep.py" --raw $paths }
    }
    $t = Get-Date
    Five "closure, $label tier, vendor signatures as they are" { Sweep $python }
    Count-Events $t $name
    $signtool = Signtool
    $signer = Test-Signer
    Say "signtool: $signtool"
    $added = 0
    foreach ($f in $vendor) {
        $text = (& $signtool sign /as /fd SHA256 /sha1 $signer.Thumbprint $f.FullName 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -eq 0) { $added++ } else { Say "    signtool /as on $($f.Name): exit=$LASTEXITCODE :: $text" }
    }
    Say "$label tier: goofi's signature added beside the vendor's on $added of $($vendor.Count) files; first signature now: $(States $vendor)"
    $t = Get-Date
    Five "closure, $label tier, goofi's signature added beside the vendor's" { Sweep $python }
    Count-Events $t $name
    foreach ($f in $vendor) { Set-AuthenticodeSignature -FilePath $f.FullName -Certificate $signer -HashAlgorithm SHA256 | Out-Null }
    Say "$label tier: goofi's signature in place of the vendor's; now: $(States $vendor)"
    $t = Get-Date
    Five "closure, $label tier, goofi's signature in place of the vendor's" { Sweep $python }
    Count-Events $t $name
}

# The sweep of one Python tree: every native file loaded, every bundle package used. The two
# controls are files the policy must refuse.
function Sweep([string]$python) {
    & $python "$here\fixtures\pysweep.py" --control "$bin\victim_dll.dll" "$bin\victim-exe.exe"
}

function Sign-Unsigned($files, $cert) {
    $count = 0
    foreach ($f in $files) {
        if ([string](Get-AuthenticodeSignature $f.FullName).Status -in 'NotSigned', 'HashMismatch') {
            Set-AuthenticodeSignature -FilePath $f.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null
            $count++
        }
    }
    $count
}

function Sysroot { (& rustc --print sysroot | Out-String).Trim() }

# The update prototype: Update-Prepare, Update-Enforce.
. "$here\update\windows\update-probe.ps1"

# A node as native objects linked in memory: ObjNode-Prepare, ObjNode-Run.
. "$here\objnode\win\sac-fragment.ps1"

# The trust gate's question to Windows about a file of node source: Wldp-Fixtures, Wldp.
. "$here\gate\sac-gate-fragment.ps1"

# One part of a stage that must not end the stage when it fails.
function Part([string]$label, [scriptblock]$body) {
    try { & $body } catch { Say "[$label] FAILED :: $($_.Exception.Message)" }
}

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

    # The SDK a release would ship: the node vocabulary and the allowed crates as .rlib files for
    # the wasm target, and the proc-macro libraries those name. cargo builds them here, before a
    # policy is live: this machine stands in for the release machine.
    $sdk = "$out\sdk"
    New-Item -ItemType Directory -Force "$sdk\wasm", "$sdk\host", "$sdk\host-signed" | Out-Null
    $repo = (Resolve-Path "$here\..\..").Path
    Try-Run 'the wasm patch of the SDK' { & git -C $repo apply -p1 "$here\sdk-wasm.patch" }
    $env:CARGO_TARGET_DIR = "$out\t-sdk"
    $lines = & cargo build --release --target wasm32-wasip1 --manifest-path "$here\closure\Cargo.toml" --message-format=json 2>"$out\sdk-build.err"
    Say "cargo build of the SDK closure: exit=$LASTEXITCODE"
    Get-Content "$out\sdk-build.err" -Tail 3 | ForEach-Object { Say "    $_" }
    Remove-Item Env:\CARGO_TARGET_DIR
    foreach ($line in $lines) {
        if ($line -notlike '{"reason":"compiler-artifact"*') { continue }
        $a = $line | ConvertFrom-Json
        foreach ($f in $a.filenames) {
            if ($f -like '*.rlib' -and $f -like '*wasm32-wasip1*') {
                Copy-Item $f "$sdk\wasm" -Force
            } elseif (($a.target.kind -contains 'proc-macro') -and $f -like '*.dll') {
                Copy-Item $f "$sdk\host" -Force
                Copy-Item $f "$sdk\host-signed" -Force
            }
        }
    }
    Get-ChildItem "$sdk\host-signed" -Filter *.dll | ForEach-Object { Set-AuthenticodeSignature -FilePath $_.FullName -Certificate $cert -HashAlgorithm SHA256 | Out-Null }
    Say "SDK: $(@(Get-ChildItem "$sdk\wasm" -Filter *.rlib).Count) wasm rlibs; proc-macro libraries: $((Get-ChildItem "$sdk\host" -Filter *.dll | ForEach-Object { $_.Name }) -join ', ')"

    # The compiler a release would ship for node builds: three PE files and the wasm std.
    $triple = ((& rustc -vV | Select-String '^host: ').Line -replace '^host: ', '').Trim()
    $mini = "$out\mini"
    New-Item -ItemType Directory -Force "$mini\bin", "$mini\lib\rustlib\$triple\bin" | Out-Null
    Copy-Item "$tc\bin\rustc.exe" "$mini\bin\" -Force
    Copy-Item "$tc\bin\rustc_driver-*.dll" "$mini\bin\" -Force
    Copy-Item "$tc\lib\rustlib\$triple\bin\rust-lld.exe" "$mini\lib\rustlib\$triple\bin\" -Force
    robocopy "$tc\lib\rustlib\wasm32-wasip1" "$mini\lib\rustlib\wasm32-wasip1" /E /NFL /NDL /NJH /NJS | Out-Null
    $files = Get-ChildItem $mini -Recurse -File
    Say "minimal toolchain: $($files.Count) files, $([math]::Round(($files | Measure-Object Length -Sum).Sum / 1MB)) MB; PE files: $((Get-ChildItem $mini -Recurse -Include *.exe, *.dll | ForEach-Object { $_.Name }) -join ', ')"

    # What those files need from the machine. A C runtime that Windows does not ship would be a
    # prerequisite on the user's machine.
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $dumpbin = if (Test-Path $vswhere) { & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\dumpbin.exe' | Select-Object -First 1 }
    Say "dumpbin: $dumpbin"
    if ($dumpbin) {
        foreach ($f in @(Get-ChildItem $mini -Recurse -Include *.exe, *.dll) + @(Get-Item "$bin\probe-signed.exe") + @(Get-ChildItem "$sdk\host" -Filter *.dll)) {
            $needs = & $dumpbin /nologo /dependents $f.FullName | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() }
            Say "    $($f.Name) needs: $($needs -join ', ')"
        }
    }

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

    Try-Run 'uv venv on the signed python' { & $uv venv --quiet --python "$out\py-signed\python.exe" "$out\uvvenv" }
    Say "the venv launcher uv wrote: $((Get-AuthenticodeSignature "$out\uvvenv\Scripts\python.exe").Status)"
    Try-Run 'a wheel that carries a library built here' { & python "$here\fixtures\mkwheel.py" "$bin\victim_dll.dll" "$out\wheel" }

    # The whole closure of the bundles' requirement files (the two git requirements apart, and
    # with what the depth model needs), on each interpreter: as PyPI delivers it, and a copy with
    # every unsigned native file signed. A requirement with no wheel for this machine says so.
    $lines = { param($names) Get-ChildItem "$repo\node-bundles" -Recurse -Include $names | Get-Content | ForEach-Object { ($_ -replace '#.*$', '').Trim() } | Where-Object { $_ -and $_ -notmatch '@\s*git\+' } | Sort-Object -Unique }
    $closure = {
        param([string]$label, [string]$python, [string[]]$wanted)
        $tree = Split-Path -Parent $python
        foreach ($r in $wanted) {
            Try-Run "closure, $label tier: $r" { & $uv pip install --quiet --only-binary ':all:' --python $python --system --break-system-packages $r }
        }
        robocopy $tree "$tree-signed" /E /NFL /NDL /NJH /NJS | Out-Null
        $pe = Get-ChildItem "$tree-signed" -Recurse -Include *.exe, *.dll, *.pyd
        Say "closure, $label tier: $($pe.Count) native files, $([math]::Round(($pe | Measure-Object Length -Sum).Sum / 1MB)) MB; as delivered: $(States $pe)"
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $count = Sign-Unsigned $pe $cert
        Say "closure, $label tier: $count files signed in $([int]$watch.Elapsed.TotalSeconds) s; now: $(States $pe)"
    }
    robocopy $stock "$out\py-all" /E /NFL /NDL /NJH /NJS | Out-Null
    & $closure 'GIL' "$out\py-all\python.exe" (@(& $lines @('requirements.txt', 'requirements-gil.txt')) + 'timm', 'torchvision')
    Try-Run 'uv python install, free-threaded' { & $uv python install 3.14t }
    $ft = (& $uv python find --managed-python 3.14t | Out-String).Trim()
    Say "free-threaded python: $ft"
    if ($ft -and (Test-Path $ft)) {
        robocopy (Split-Path -Parent $ft) "$out\py-ft" /E /NFL /NDL /NJH /NJS | Out-Null
        $ftExe = "$out\py-ft\$(Split-Path -Leaf $ft)"
        & $closure 'free-threaded' $ftExe @(& $lines @('requirements.txt'))
        Set-Content "$out\ft.txt" "$out\py-ft-signed\$(Split-Path -Leaf $ft)"
    }

    # One package as an index of goofi would hold it: the wheel of PyPI, its unsigned native
    # files signed, packed again under a build tag; and a lock line with the hash of each form.
    $tag = (& "$out\py-signed\python.exe" -c "import sysconfig; print(sysconfig.get_platform().replace('-', '_'))" | Out-String).Trim()
    New-Item -ItemType Directory -Force "$out\idx-pypi", "$out\idx-u", "$out\idx" | Out-Null
    Try-Run 'the wheel tool' { & python -m pip install --quiet --disable-pip-version-check wheel }
    Try-Run "pip download pillow, cp312 $tag" { & python -m pip download --quiet --disable-pip-version-check --only-binary ':all:' --no-deps --python-version 3.12 --implementation cp --abi cp312 --platform $tag -d "$out\idx-pypi" pillow }
    $src = Get-ChildItem "$out\idx-pypi" -Filter *.whl | Select-Object -First 1
    if ($src) {
        Try-Run 'wheel unpack' { & python -m wheel unpack $src.FullName -d "$out\idx-u" }
        $dir = Get-ChildItem "$out\idx-u" -Directory | Select-Object -First 1
        $inside = Get-ChildItem $dir.FullName -Recurse -Include *.pyd, *.dll
        Say "the wheel of PyPI: $($src.Name); native files as delivered: $(States $inside)"
        [void](Sign-Unsigned $inside $cert)
        Try-Run 'wheel pack, under a build tag' { & python -m wheel pack $dir.FullName -d "$out\idx" --build-number 1goofi }
        $made = Get-ChildItem "$out\idx" -Filter *.whl | Select-Object -First 1
        $version = $src.Name.Split('-')[1]
        Set-Content "$out\lock-pypi.txt" "pillow==$version --hash=sha256:$((Get-FileHash $src.FullName -Algorithm SHA256).Hash.ToLower())"
        Set-Content "$out\lock-index.txt" "pillow==$version --hash=sha256:$((Get-FileHash $made.FullName -Algorithm SHA256).Hash.ToLower())"
        Say "the wheel of the index: $($made.Name)"
    }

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
        Say '---- the SAC example policy of this image: options as shipped ----'
        Select-String -Path $sac -Pattern '<Option>' | ForEach-Object { Say $_.Line.Trim() }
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
    Part 'update: prepare' { Update-Prepare }
    Part 'objnode: prepare' { ObjNode-Prepare }
    Part 'gate: fixtures' { Wldp-Fixtures }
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
    Try-Run 'closure, GIL tier, signed copy' { Sweep "$out\py-all-signed\python.exe" }
    $ft = Get-Content "$out\ft.txt" -ErrorAction SilentlyContinue
    if ($ft) { Try-Run 'closure, free-threaded tier, signed copy' { Sweep $ft } }
    foreach ($node in Nodes) {
        $name = "$($node[0])_$([IO.Path]::GetFileNameWithoutExtension($node[1]))"
        Try-Run "one rustc call, $name" { Node-Build $node[0] $node[1] "$out\sdk\host" "$out\base-$name.wasm" }
        Try-Run "unsigned host runs $name" { & "$bin\probe.exe" node "$out\base-$name.wasm" }
    }
    Part 'update: no policy' { Update-Enforce }
    Part 'objnode: no policy' { ObjNode-Run 'baseline' }
    Part 'gate: no policy' { Wldp 'no policy' }
}

'audit' {
    Try-Run 'a larger event log' { & wevtutil.exe sl Microsoft-Windows-CodeIntegrity/Operational /ms:268435456 }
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

    $t10 = Get-Date
    Say '==== audit: the whole Python closure of the bundles, as delivered and signed ===='
    Try-Run 'closure, GIL tier, as delivered' { Sweep "$out\py-all\python.exe" }
    Count-Events $t10 'py-all'
    $t11 = Get-Date
    Try-Run 'closure, GIL tier, signed copy' { Sweep "$out\py-all-signed\python.exe" }
    Count-Events $t11 'py-all-signed'

    $t8 = Get-Date
    Say '==== audit: a real node, proc-macro libraries as cargo made them ===='
    $node = (Nodes)[0]
    Try-Run 'one rustc call, signal_Fft' { Node-Build $node[0] $node[1] "$out\sdk\host" "$out\audit-a.wasm" }
    [void](Show-Events $t8 'node build, proc-macro libraries unsigned')
    $t9 = Get-Date
    Say '==== audit: a real node, proc-macro libraries signed ===='
    Try-Run 'one rustc call, signal_Fft' { Node-Build $node[0] $node[1] "$out\sdk\host-signed" "$out\audit-b.wasm" }
    Try-Run 'signed host runs signal_Fft' { & "$bin\probe-signed.exe" node "$out\audit-b.wasm" }
    [void](Show-Events $t9 'node build, proc-macro libraries signed')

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

        Say '==== enforced: a real goofi node, one rustc call from the minimal signed toolchain ===='
        foreach ($node in Nodes) {
            $name = "$($node[0])_$([IO.Path]::GetFileNameWithoutExtension($node[1]))"
            Five "$name, proc-macro libraries as cargo made them" { Node-Build $node[0] $node[1] "$out\sdk\host" "$out\enf-a-$name.wasm" }
            Five "$name, proc-macro libraries signed" { Node-Build $node[0] $node[1] "$out\sdk\host-signed" "$out\enf-b-$name.wasm" }
            Five "signed host runs $name" { & "$bin\probe-signed.exe" node "$out\enf-b-$name.wasm" }
        }

        Say '==== enforced: the Python tier ===='
        $stock = Get-Content "$out\stock.txt"
        $uv = Get-Content "$out\uv.txt"
        Five 'python as delivered: numpy, scipy, ctypes' { & "$stock\python.exe" "$here\fixtures\pycheck.py" }
        Five 'python, signed copy: numpy, scipy, ctypes' { & "$out\py-signed\python.exe" "$here\fixtures\pycheck.py" }
        Five 'uv.exe, signed by its publisher' { & $uv --version }
        Try-Run 'signed python: uv adds a wheel with native code at run time' { & $uv pip install --quiet --python "$out\py-signed\python.exe" --system --break-system-packages pillow }
        Try-Run 'signed python: pip adds the same wheel (no change if uv did)' { & "$out\py-signed\python.exe" -m pip install --quiet --disable-pip-version-check --no-warn-script-location pillow }
        Five 'signed python: import of that wheel' { & "$out\py-signed\python.exe" -c "from PIL import Image; print(Image.new('RGB', (2, 2)).size)" }
        Five 'a venv uv made on the signed python: its launcher' { & "$out\uvvenv\Scripts\python.exe" -c "print('venv-ran')" }

        Say '==== enforced: a signed wheel index, a wheel its publisher signed, a console script ===='
        $vpy = "$out\uvvenv\Scripts\python.exe"
        $pil = "from PIL import Image; print(Image.new('RGB', (2, 2)).size)"
        Try-Run 'venv: uv installs the wheel of PyPI under its hash' { & $uv pip install --quiet --no-cache --python $vpy --no-index --find-links "$out\idx-pypi" --require-hashes -r "$out\lock-pypi.txt" }
        Five 'venv: import of the wheel of PyPI' { & $vpy -c $pil }
        Try-Run 'venv: uv removes it' { & $uv pip uninstall --quiet --python $vpy pillow }
        Try-Run 'venv: the index wheel under the hash of PyPI' { & $uv pip install --quiet --no-cache --python $vpy --no-index --find-links "$out\idx" --require-hashes -r "$out\lock-pypi.txt" }
        Try-Run 'venv: the index wheel under its own hash' { & $uv pip install --quiet --no-cache --python $vpy --no-index --find-links "$out\idx" --require-hashes -r "$out\lock-index.txt" }
        Five 'venv: import of the index wheel' { & $vpy -c $pil }
        Try-Run 'signed python: uv adds onnxruntime as its publisher signed it' { & $uv pip install --quiet --python "$out\py-signed\python.exe" --system --break-system-packages onnxruntime }
        Say "onnxruntime native files as delivered: $(States (Get-ChildItem "$out\py-signed\Lib\site-packages\onnxruntime" -Recurse -Include *.pyd, *.dll))"
        Five 'signed python: onnxruntime runs' { & "$out\py-signed\python.exe" -c "import onnxruntime; print(onnxruntime.get_available_providers())" }
        Try-Run 'venv: uv adds a pure package with a console script' { & $uv pip install --quiet --python $vpy pyflakes }
        Say "the console-script launcher uv wrote: $((Get-AuthenticodeSignature "$out\uvvenv\Scripts\pyflakes.exe").Status)"
        Five 'venv: the console-script launcher' { & "$out\uvvenv\Scripts\pyflakes.exe" --version }
        Five 'venv: the same tool as a module' { & $vpy -m pyflakes --version }

        Say '==== enforced: the whole Python closure of the bundles, every unsigned file signed ===='
        # Programs that a publisher signed through a public certificate authority: does this
        # stand-in accept such a chain, as Smart App Control is documented to?
        foreach ($tool in 'node', 'git', 'python') {
            $file = (Get-Command $tool).Source
            Say "$tool at ${file}: $(Chain $file)"
            Five "a program its publisher signed: $tool" { & $file --version }
        }
        Say "uv: $(Chain $uv)"
        Closure-States 'GIL' "$out\py-all-signed\python.exe"
        $ft = Get-Content "$out\ft.txt" -ErrorAction SilentlyContinue
        if ($ft) { Closure-States 'free-threaded' $ft }

        Say '==== enforced: a per-user installer, five cycles each ===='
        Install 'outer' 5
        Install 'hook' 5
        Part 'update: enforced' { Update-Enforce }
        Part 'objnode: enforced' { ObjNode-Run 'enforced' }
        Part 'gate: enforced' { Wldp 'enforced, script enforcement off' }

        # The example policy asks Microsoft's cloud whether a file is known good (the
        # Intelligent Security Graph); the stand-in did not, so far. With it on: which unsigned
        # files does the cloud vouch for, and does a file that a vouched-for program writes
        # inherit that? An answer here can change from day to day.
        Say '==== enforced, cloud reputation on ===='
        $t1 = Get-Date
        $load = "import ctypes, os, freshpkg; print(ctypes.CDLL(os.path.join(os.path.dirname(freshpkg.__file__), 'victim_dll.dll')).victim_answer())"
        Try-Run 'cloud off: uv installs the wheel that carries the library built here' { & $uv pip install --quiet --python "$out\py-signed\python.exe" --system --break-system-packages --no-index --find-links "$out\wheel" freshpkg }
        Five 'cloud off: signed python loads that library' { & "$out\py-signed\python.exe" -c $load }
        Try-Run 'uv removes it' { & $uv pip uninstall --quiet --python "$out\py-signed\python.exe" --system --break-system-packages freshpkg }
        Set-Opt $xml 'Enabled:Intelligent Security Graph Authorization' $true
        Set-Opt $xml 'Enabled:Invalidate EAs on Reboot' $true
        Try-Run 'appidtel start' { & appidtel.exe start }
        Deploy $false '1.0.0.2'
        Try-Run 'services' { Get-Service appidsvc, applockerfltr -ErrorAction SilentlyContinue | ForEach-Object { "$($_.Name)=$($_.Status)" } }
        Five 'cloud on: unsigned host built here' { & "$bin\probe.exe" jit }
        Five 'cloud on: signed host, dll built here' { & "$bin\probe-signed.exe" dll "$bin\victim_dll.dll" }
        Five 'cloud on: the stock toolchain (rustup), rustc' { & rustc -vV }
        Five 'cloud on: python as delivered: numpy, scipy, ctypes' { & "$stock\python.exe" "$here\fixtures\pycheck.py" }
        Five 'cloud on: import numpy, venv of the runner python' { & "$out\venv\Scripts\python.exe" -c "import numpy; print(numpy.__version__)" }
        Five 'cloud on: a venv uv made on the signed python: its launcher' { & "$out\uvvenv\Scripts\python.exe" -c "print('venv-ran')" }
        Five 'cloud on: signed python, import of the wheel uv added before' { & "$out\py-signed\python.exe" -c "from PIL import Image; print(Image.new('RGB', (2, 2)).size)" }
        Try-Run 'cloud on: uv installs the wheel that carries the library built here' { & $uv pip install --quiet --python "$out\py-signed\python.exe" --system --break-system-packages --no-index --find-links "$out\wheel" freshpkg }
        Five 'cloud on: signed python loads that library (written by uv)' { & "$out\py-signed\python.exe" -c $load }
        Try-Run 'cloud on: the signed python copies the library' { & "$out\py-signed\python.exe" -c "import shutil, sys; shutil.copyfile(sys.argv[1], sys.argv[2])" "$bin\victim_dll.dll" "$out\copied.dll" }
        Five 'cloud on: signed host, dll (written by the signed python)' { & "$bin\probe-signed.exe" dll "$out\copied.dll" }
        $marked = @("$stock\python.exe", "$out\py-signed\Lib\site-packages\freshpkg\victim_dll.dll", "$out\copied.dll") + @(Get-ChildItem "$out\venv\Lib\site-packages\numpy\_core\_multiarray_umath*.pyd" | ForEach-Object { $_.FullName })
        foreach ($f in $marked) {
            if (Test-Path $f) { Say "extended attributes of ${f}: $((& fsutil.exe file queryEA $f | Out-String).Trim() -replace '\s+', ' ')" }
        }
        Show-Reputation $t1
        Set-Opt $xml 'Enabled:Intelligent Security Graph Authorization' $false
        Set-Opt $xml 'Enabled:Invalidate EAs on Reboot' $false

        # The stand-in policy has script enforcement off, so that this script itself runs. A new
        # PowerShell reads the policy when it starts: this is the one place where it is on.
        Say '==== enforced, script enforcement on: PowerShell, for an install script ===='
        Set-Content "$out\hello.ps1" 'Write-Output "script-file-ran in $($ExecutionContext.SessionState.LanguageMode)"'
        Five 'script enforcement off: powershell language mode' { & powershell.exe -NoProfile -Command '$ExecutionContext.SessionState.LanguageMode' }
        Set-Opt $xml 'Disabled:Script Enforcement' $false
        Deploy $false '1.0.0.3'
        Five 'script enforcement on: powershell language mode' { & powershell.exe -NoProfile -Command '$ExecutionContext.SessionState.LanguageMode' }
        Five 'script enforcement on: a piped script' { & powershell.exe -NoProfile -Command "iex 'Write-Output piped-script-ran'" }
        Five 'script enforcement on: a piped script that calls .NET' { & powershell.exe -NoProfile -Command "iex '[System.IO.Path]::GetTempPath().Length -gt 0'" }
        Five 'script enforcement on: an unsigned script file' { & powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$out\hello.ps1" }
        Five 'script enforcement on: cmd runs a batch line' { & cmd.exe /c 'echo batch-ran' }
        Part 'gate: enforced, script enforcement on' { Wldp 'enforced, script enforcement on' }
        Set-Opt $xml 'Disabled:Script Enforcement' $true
    } finally {
        Deploy $true '1.0.0.4'
        Say 'remove the policy:'
        citool.exe --remove-policy (Policy-Guid) -json | Out-String | Write-Host
    }
    [void](Show-Events $t0 'enforced')
}

'msaudit' {
    # Microsoft's own audit policy of Smart App Control, without the reputation service: the rule
    # set of the real feature, in audit mode. It answers what the stand-in cannot: which vendor
    # signatures the real rules accept. A file with an event 3076 here would be blocked by Smart
    # App Control for want of an accepted signature; a file with no event passes on its signature.
    Try-Run 'a larger event log' { & wevtutil.exe sl Microsoft-Windows-CodeIntegrity/Operational /ms:268435456 }
    $zip = "$out\sacaudit.zip"
    $dir = "$out\sacaudit"
    try {
        Invoke-WebRequest 'https://aka.ms/sacauditpolicies' -OutFile $zip -UseBasicParsing
        Expand-Archive $zip $dir -Force
    } catch {
        Say "msaudit: the policy archive was not fetched: $($_.Exception.Message)"
        break
    }
    Get-ChildItem $dir -Recurse -File | ForEach-Object { Say "msaudit: archive holds $($_.FullName.Substring($dir.Length + 1)) ($($_.Length) bytes, sha256 $((Get-FileHash $_.FullName -Algorithm SHA256).Hash.Substring(0, 16)))" }
    $policy = Get-ChildItem $dir -Recurse -Filter 'SmartAppControlAuditNoISG.bin' | Select-Object -First 1
    if (-not $policy) { Say 'msaudit: the archive has no SmartAppControlAuditNoISG.bin'; break }
    $before = @((citool.exe -lp -json | Out-String | ConvertFrom-Json).Policies | ForEach-Object { "$($_.PolicyID) $($_.IsEnforced)" })
    Say 'msaudit: deploy:'
    citool.exe --update-policy $policy.FullName -json | Out-String | Write-Host
    Start-Sleep -Seconds 5
    $after = @((citool.exe -lp -json | Out-String | ConvertFrom-Json).Policies)
    $new = @($after | Where-Object { "$($_.PolicyID) $($_.IsEnforced)" -notin $before })
    Say "msaudit: policies that changed with the deploy: $($new.Count)"
    $new | Format-List FriendlyName, PolicyID, VersionString, IsEnforced, IsAuthorized, IsOnDisk, IsSignedPolicy, IsSystemPolicy, PolicyOptions | Out-String | Write-Host
    try {
        $t0 = Get-Date
        Say '==== msaudit: controls ===='
        Try-Run 'a Windows program (control: no event)' { & "$env:SystemRoot\System32\where.exe" where.exe }
        Try-Run 'unsigned host (control: event 3076)' { & "$bin\probe.exe" jit }
        Try-Run 'host signed by the test signer (its root is not in the Trusted Root Program: event 3076)' { & "$bin\probe-signed.exe" jit }
        Try-Run 'signed host, dll (unsigned, built here)' { & "$bin\probe-signed.exe" dll "$bin\victim_dll.dll" }
        $controlRows = Show-Events $t0 'controls'
        if (-not @($controlRows | Where-Object { $_.File -like '*probe.exe' }).Count) {
            Say 'msaudit: NO event for the unsigned host: the policy is not active on this machine, and the lines below say nothing'
        }

        # The node loader under Microsoft's rules. EXPECTED: events name the two PE files of the
        # test signer (objhost.exe, probe_rt.dll), and no event names an object file: the node's
        # code is never a file that Windows judges.
        Part 'objnode: msaudit' {
            $tn = Get-Date
            Say '==== msaudit: a node as native objects, linked in memory ===='
            Five 'msaudit: the host links the objects in memory and calls the node' { & "$out\objnode\bin\objhost.exe" obj "$out\objnode\bin\probe_rt.dll" "$out\objnode\baseline-probe" }
            Show-Events $tn 'objnode' | Out-Null
        }
        Part 'gate: msaudit' { Wldp 'msaudit' }

        $t1 = Get-Date
        Say '==== msaudit: the stock toolchain of rustup and the Python of python.org ===='
        Try-Run 'rustc' { & rustc -vV }
        Try-Run 'cargo' { & cargo -V }
        Try-Run 'python of the runner' { & python -c "import sys, ctypes, sqlite3, ssl; print(sys.version)" }
        [void](Show-Events $t1 'stock toolchain, runner python')

        $python = "$out\py-all\python.exe"
        if (Test-Path $python) {
            $t2 = Get-Date
            Say '==== msaudit: each vendor-signed file of the closure, mapped alone ===='
            $vendor = @(Vendor-Signed "$out\py-all")
            Try-Run 'vendor-signed files mapped alone' { & $python "$here\fixtures\pysweep.py" --raw @($vendor | ForEach-Object { $_.FullName }) }
            $rows = @(Events $t2)
            foreach ($f in $vendor) {
                $rel = $f.FullName.Substring("$out\py-all".Length + 1)
                $hit = @($rows | Where-Object { $_.File -like "*\py-all\$rel" })
                $verdict = if ($hit.Count) { "event $(($hit | ForEach-Object Id | Sort-Object -Unique) -join ',') ($($hit[0].Policy))" } else { 'no event' }
                Say "    $rel :: $(((Chain $f.FullName) -split ' \[')[0]) :: $verdict"
            }
            $t3 = Get-Date
            Say '==== msaudit: the whole closure as delivered ===='
            Try-Run 'closure, GIL tier, as delivered' { Sweep $python }
            Count-Events $t3 'py-all'
        } else {
            Say "msaudit: no $python (see the prepare stage)"
        }
    } finally {
        foreach ($p in $new) {
            Say "msaudit: remove $($p.PolicyID):"
            citool.exe --remove-policy $p.PolicyID -json | Out-String | Write-Host
        }
        Start-Sleep -Seconds 3
        $left = @((citool.exe -lp -json | Out-String | ConvertFrom-Json).Policies | Where-Object { $_.PolicyID -in @($new | ForEach-Object PolicyID) })
        Say "msaudit: of the deployed policies, still listed: $($left.Count) $(($left | ForEach-Object { "$($_.FriendlyName) enforced=$($_.IsEnforced) ondisk=$($_.IsOnDisk)" }) -join '; ')"
    }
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

'realsac' {
    # Loaded here alone: a defect of this file must not end another stage.
    try {
        . "$here\realsac\realsac.ps1"
        RealSac-Run
    } catch {
        Say "realsac: FAILED :: $($_ | Out-String)"
    }
}

default { Say "unknown stage $Stage"; exit 2 }
}
