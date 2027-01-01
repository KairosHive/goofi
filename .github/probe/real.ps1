# A probe, not a gate: what the REAL Smart App Control (its cloud included) says of the files that
# goofi does not make: the PSF's Python builds, the packages of PyPI, uv, the Rust toolchain.
# Everything is installed with no policy; then Smart App Control is turned on, each file is tried,
# and the state is put back.
$ErrorActionPreference = 'Continue'
$work = Join-Path $env:RUNNER_TEMP 'real'
New-Item -ItemType Directory -Force $work | Out-Null
function Say([string]$t) { Write-Host $t }
function Try-Run([string]$label, [scriptblock]$body) {
    $global:LASTEXITCODE = $null
    try { $text = (& $body 2>&1 | Out-String).Trim(); Say "[$label] exit=$LASTEXITCODE :: $($text.Substring(0, [Math]::Min(1500, $text.Length)))" }
    catch { Say "[$label] REFUSED :: $($_.Exception.Message)" }
}
function Status([string]$file) { $s = Get-AuthenticodeSignature $file; "$($s.Status) $(($s.SignerCertificate.Subject -split ',')[0])" }

Say "machine: $((Get-CimInstance Win32_OperatingSystem).Caption) build $([Environment]::OSVersion.Version.Build) $env:PROCESSOR_ARCHITECTURE"
foreach ($p in @(@('python', '3.12.10'), @('python-freethreaded', '3.14.6'))) {
    $zip = "$work\$($p[0]).zip"
    Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$($p[0])/$($p[1])/$($p[0]).$($p[1]).nupkg" -OutFile $zip
    Expand-Archive $zip "$work\$($p[0])"
}
$psf, $psft = "$work\python\tools\python.exe", "$work\python-freethreaded\tools\python.exe"
Invoke-WebRequest 'https://github.com/astral-sh/uv/releases/download/0.11.32/uv-x86_64-pc-windows-msvc.zip' -OutFile "$work\uv.zip"
Expand-Archive "$work\uv.zip" "$work\uv"
$uv = (Get-ChildItem "$work\uv" -Recurse -Filter uv.exe | Select-Object -First 1).FullName
$env:UV_PYTHON_INSTALL_DIR = "$work\managed"
$env:UV_CACHE_DIR = "$work\cache"
& $uv venv --python $psf "$work\nodes" 2>&1 | Out-String | Write-Host
& $uv venv --python $psft "$work\expressions" 2>&1 | Out-String | Write-Host
& $uv pip install --python "$work\expressions\Scripts\python.exe" 'numpy>=2,<3' 2>&1 | Select-Object -Last 3 | Out-String | Write-Host
$reqs = Get-ChildItem node-bundles -Filter requirements.txt -Recurse -Depth 1 | ForEach-Object { '-r'; $_.FullName }
& $uv pip install --python "$work\nodes\Scripts\python.exe" 'numpy>=2,<3' 2>&1 | Select-Object -Last 2 | Out-String | Write-Host

& $uv python install 3.12.13 2>&1 | Out-String | Write-Host
& $uv venv --managed-python --python 3.12.13 "$work\managedenv" 2>&1 | Out-String | Write-Host
$managed = (Get-ChildItem "$work\managed" -Recurse -Filter python.exe | Select-Object -First 1).FullName
$rustc = (Get-Command rustc.exe -ErrorAction SilentlyContinue).Source
$sysroot = if ($rustc) { (& rustc --print sysroot) } else { '' }
$realrustc = "$sysroot\bin\rustc.exe"
$git = 'C:\Program Files\Git'
foreach ($f in "$git\bin\bash.exe", "$git\usr\bin\bash.exe", "$git\usr\bin\msys-2.0.dll", "$git\usr\bin\tar.exe", "$git\usr\bin\sh.exe", "$git\cmd\git.exe", "$git\mingw64\bin\curl.exe", "$git\clangarm64\bin\curl.exe") { if (Test-Path $f) { Say "signature: $f :: $(Status $f)" } else { Say "absent: $f" } }
Say "git: $((& "$git\cmd\git.exe" --version) -join ' ')"
foreach ($f in $psf, $psft, "$work\nodes\Scripts\python.exe", "$work\expressions\Scripts\python.exe", "$work\managedenv\Scripts\python.exe", $uv, $managed, $realrustc) { Say "signature: $f :: $(Status $f)" }

Set-Content "$work\load.py" @'
import ctypes, os, sys, collections
root = sys.argv[1]
files = [os.path.join(d, f) for d, _, fs in os.walk(root) for f in fs if f.lower().endswith((".pyd", ".dll"))]
for d in {os.path.dirname(f) for f in files}:
    try: os.add_dll_directory(d)
    except OSError: pass
answers = collections.defaultdict(list)
for f in files:
    try:
        ctypes.WinDLL(f); answers["loaded"].append(f)
    except OSError as e:
        answers[f"winerror {e.winerror}"].append(f)
for k, v in sorted(answers.items()):
    print(k, len(v))
for k, v in sorted(answers.items()):
    if k != "loaded":
        tops = collections.Counter(os.path.relpath(f, root).split(os.sep)[0] for f in v)
        print("  ", k, dict(tops.most_common(60)))
        for f in v[:12]: print("      ", os.path.relpath(f, root))
'@
Set-Content "$work\imports.py" @'
import importlib, sys
for name in sys.argv[1:]:
    try:
        importlib.import_module(name); print("import", name, "ok")
    except Exception as e:
        print("import", name, "FAILED", type(e).__name__, str(e)[:160])
'@
$modules = 'numpy', 'scipy.signal', 'torch', 'cv2', 'mediapipe', 'mne', 'onnxruntime', 'PIL.Image', 'pylsl', 'rtmidi', 'mido', 'websockets', 'aiortc', 'antropy', 'pywt', 'networkx', 'transformers', 'cyndilib', 'pydantic_ai', 'ssl', 'sqlite3', 'ctypes'

function Round([string]$label) {
    $t = Get-Date
    Try-Run "$label, a Windows program" { & "$env:SystemRoot\System32\where.exe" where.exe }
    Try-Run "$label, PSF python 3.12" { & $psf -c "import ssl, sqlite3, ctypes; print('ok')" }
    Try-Run "$label, PSF python 3.14t" { & $psft -c "import ssl, sqlite3, ctypes; print('ok')" }
    Try-Run "$label, expressions: numpy" { & "$work\expressions\Scripts\python.exe" "$work\imports.py" numpy ssl }
    Try-Run "$label, expressions: every library file" { & "$work\expressions\Scripts\python.exe" "$work\load.py" "$work\expressions\Lib\site-packages" }
    Try-Run "$label, nodes: imports" { & "$work\nodes\Scripts\python.exe" "$work\imports.py" @modules }
    Try-Run "$label, nodes: every library file" { & "$work\nodes\Scripts\python.exe" "$work\load.py" "$work\nodes\Lib\site-packages" }
    Try-Run "$label, uv" { & $uv --version }
    Try-Run "$label, uv's python" { & $managed -c "print('ok')" }
    Try-Run "$label, uv's environment python" { & "$work\managedenv\Scripts\python.exe" -c "print('ok')" }
    Try-Run "$label, rustc" { & $realrustc -vV }
    Try-Run "$label, PowerShell language mode" { & powershell.exe -NoProfile -Command '$ExecutionContext.SessionState.LanguageMode; [Environment]::GetEnvironmentVariable(\"Path\", \"User\").Length' }
    Try-Run "$label, reg" { & reg.exe query 'HKCU\Environment' /v Path }
    Try-Run "$label, Git Bash" { & 'C:\Program Files\Git\bin\bash.exe' -c 'uname -s; curl --version | head -1; tar --version | head -1; command -v reg setx cygpath' }
    Try-Run "$label, Git's own bash" { & "$git\usr\bin\bash.exe" -c 'echo ok' }
    Try-Run "$label, Git's sh with a script" { & "$git\usr\bin\sh.exe" -c 'uname -s; command -v curl tar reg setx cygpath' }
    Try-Run "$label, curl and tar of Windows" { & "$env:SystemRoot\System32\curl.exe" --version; & "$env:SystemRoot\System32\tar.exe" --version }
    Start-Sleep -Seconds 3
    $found = @(Get-WinEvent -FilterHashtable @{ LogName = 'Microsoft-Windows-CodeIntegrity/Operational'; Id = 3076, 3077, 3091, 3092; StartTime = $t } -ErrorAction SilentlyContinue)
    Say "---- ${label}: $($found.Count) CodeIntegrity events ----"
    $found | ForEach-Object { $d = @{}; foreach ($x in ([xml]$_.ToXml()).Event.EventData.Data) { $d[[string]$x.Name] = [string]$x.'#text' }; "$($_.Id) $(Split-Path -Leaf ([string]$d['File Name'])) by $(Split-Path -Leaf ([string]$d['Process Name'])) policy=$($d['PolicyName'])" } | Group-Object | Sort-Object Count -Descending | Select-Object -First 70 | ForEach-Object { Say "    x$($_.Count) $($_.Name)" }
}
function Mode {
    $p = @(((& citool.exe -lp -json 2>&1 | Out-String) | ConvertFrom-Json).Policies | Where-Object { "$($_.IsEnforced)" -eq 'True' -and "$($_.PolicyID)" -match '[0-9]283ac0f' })
    "enforced Smart App Control policies: $(($p | ForEach-Object { "$($_.FriendlyName) $($_.PolicyID)" }) -join '; ')"
}

Round 'no policy'
$key = 'HKLM:\SYSTEM\CurrentControlSet\Control\CI\Policy'
$was = (Get-ItemProperty $key -ErrorAction SilentlyContinue).VerifiedAndReputablePolicyState
Say "state before: $was; $(Mode)"
try {
    Set-ItemProperty $key -Name VerifiedAndReputablePolicyState -Value 1 -Type DWord
    Say "refresh: $((& citool.exe -r -json 2>&1 | Out-String).Trim() -replace '\s+', ' ')"
    Start-Sleep -Seconds 8
    Say "state on: $((Get-ItemProperty $key).VerifiedAndReputablePolicyState); $(Mode)"
    Round 'Smart App Control on'
    Round 'Smart App Control on, again'
} finally {
    if ($null -eq $was) { Remove-ItemProperty $key -Name VerifiedAndReputablePolicyState } else { Set-ItemProperty $key -Name VerifiedAndReputablePolicyState -Value $was -Type DWord }
    Say "restore: $((& citool.exe -r -json 2>&1 | Out-String).Trim() -replace '\s+', ' '); $(Mode)"
}
