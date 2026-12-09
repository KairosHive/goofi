# The trust gate, Windows' own answer: WldpCanExecuteFile / WldpCanExecuteBuffer through the signed
# probe (`probe-signed.exe wldp <path> [file|buffer] [other|python]`). The question: when goofi
# asks Windows about a file of node source, as an "enlightened" host does, what does a policy say
# for a local file and for a file with a Mark of the Web?
#
# Use: dot-source this file in sac.ps1 (it uses `$out`, `$bin`, `Say`, `Five`), then
#     Part 'gate: fixtures' { Wldp-Fixtures }              # at the end of stage 'prepare'
#     Part 'gate: no policy' { Wldp 'no policy' }          # at the end of stage 'baseline'
#     Wldp 'enforced, script enforcement off'              # in 'enforce', after the first deploy
#     Wldp 'enforced, script enforcement on'               # in 'enforce', in the script-enforcement block
#     Part 'gate: msaudit' { Wldp 'msaudit' }              # in 'msaudit', after the controls
#
# How to read a line: `wldp: OK file host=OTHER NONE hr=0x00000000 ALLOWED; EXECUTE_IN_INTERACTIVE_SESSION ...`
#   ALLOWED            the policy lets a host run this file
#   REQUIRE_SANDBOX    the host must run it in a sandbox mode or not at all
#   BLOCKED            the host must not run it
#   FAILED ... not exported    this Windows has no WldpCanExecuteFile (before build 22621)

# The fixtures: a node source, the same bytes with a Mark of the Web of zone 3, the same for a
# Python node, and a .gfi (a zip) with and without the mark. Made in `prepare`, with no policy.
function Wldp-Fixtures {
    $g = "$out\gate"
    New-Item -ItemType Directory -Force $g | Out-Null
    Set-Content "$g\Local.rs" 'pub fn gain(x: f32) -> f32 { x * 0.5 }'
    Copy-Item "$g\Local.rs" "$g\Marked.rs" -Force
    Set-Content -Path "$g\Marked.rs" -Stream Zone.Identifier -Value '[ZoneTransfer]', 'ZoneId=3', 'HostUrl=https://example.org/Marked.rs'
    Set-Content "$g\Local.py" 'print("node")'
    Copy-Item "$g\Local.py" "$g\Marked.py" -Force
    Set-Content -Path "$g\Marked.py" -Stream Zone.Identifier -Value '[ZoneTransfer]', 'ZoneId=3'
    Compress-Archive -Path "$g\Local.rs", "$g\Local.py" -DestinationPath "$g\patch.zip" -Force
    Copy-Item "$g\patch.zip" "$g\Local.gfi" -Force
    Copy-Item "$g\patch.zip" "$g\Marked.gfi" -Force
    Set-Content -Path "$g\Marked.gfi" -Stream Zone.Identifier -Value '[ZoneTransfer]', 'ZoneId=3'
    foreach ($f in 'Local.rs', 'Marked.rs', 'Marked.py', 'Local.gfi', 'Marked.gfi') {
        $s = (Get-Content -Path "$g\$f" -Stream Zone.Identifier -ErrorAction SilentlyContinue) -join ' | '
        Say "gate fixture ${f}: Zone.Identifier = [$s]"
    }
}

# One pass: each fixture, five runs, each run one line with both evaluation options.
function Wldp([string]$label) {
    $g = "$out\gate"
    $t = Get-Date
    foreach ($f in 'Local.rs', 'Marked.rs', 'Local.gfi', 'Marked.gfi') {
        Five "wldp $label, $f, host OTHER, file" { & "$bin\probe-signed.exe" wldp "$g\$f" file other }
    }
    Five "wldp $label, Marked.rs, host OTHER, buffer" { & "$bin\probe-signed.exe" wldp "$g\Marked.rs" buffer other }
    foreach ($f in 'Local.py', 'Marked.py') {
        Five "wldp $label, $f, host PYTHON, file" { & "$bin\probe-signed.exe" wldp "$g\$f" file python }
    }
    # The auditInfo string "goofi wldp probe" lands here when a query is not allowed or audited.
    Get-WinEvent -LogName 'Microsoft-Windows-AppLocker/MSI and Script' -ErrorAction SilentlyContinue |
        Where-Object { $_.TimeCreated -ge $t } | Select-Object -First 40 |
        ForEach-Object { Say "    wldp $label event $($_.Id): $((($_.Message -split "`n")[0]).Trim())" }
}
