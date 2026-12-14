# ---- r5/Z begin: a node with ONE local pure-Rust dependency (an rlib, no linker) ----
# A bundle may name dependencies outside the runtime DLL. The bundled rustc compiles such a crate
# to an rlib: rustc writes the archive itself, so no linker and no lib.exe run, and no PE file is
# made. The node is compiled against the rlib (one more `--extern`), and the signed host reads the
# objects out of the rlib with the loader's own archive reader (objload::archive) and links them
# in memory together with the node's objects. The dependency `zdep` (objnode\deps\zdep) holds
# what a node file may not: `unsafe`, writable statics, a lock, a thread-local, panics in its own
# code. The node is objnode\deps\local\Local.rs.
#
# EXPECTED under the enforced policy and with no policy, each line x5 (the native model's four
# link lines are the parity cases `dep.*`; the script runs them for the emulated model):
#   [objdep: one rustc call: zdep to an rlib ...] exit=0 :: 1 rlib (N bytes), 0 PE files
#   [objdep: one rustc call: the node against the rlib ...] exit=0 :: 5 object files (N bytes), 0 PE files
#   [objdep: node objects + zdep rlib, linked in memory ...] exit=0 :: linked 18 object(s): ... pinned
#       None :: version 7; a[0.0, 0.5, 1.0, 2.0] -> [3.5, 4.0];
#       a[1.0] -> Err("panic: zdep: negative input -1"); a[0.0, 0.5, 1.0, 2.0] -> [3.5, 4.0];
#       a[2.0] -> [1.0]; a[3.0] -> [-1.0, 1.0, 2.0, 1.0, 1.0]; a[3.0] -> [3.0, 2.0, 3.0, 2.0, 2.0];
#       b[0.0, 3.0] -> [3.0, 4.0]; b[1.0] -> Err("panic: zdep: negative input -1") :: unloaded
#     (Linux x86-64 gives exactly this line; the object count may differ on Windows. -1.0 in the
#     first a[3.0]: the node's panic unwound through zdep's frame and was caught; the drop count
#     1.0 shows zdep's guard ran during that unwind. a[2.0] -> [1.0]: zdep's thread-local starts
#     at zero on a new thread.)
#   [objdep: BROKEN the node objects without the rlib] exit=1 :: FAILED: the link in memory: the node
#       asks for unknown, which no grant holds (zdep::..., and N more) ...
#   [objdep: grant none ...] exit=0 :: REFUSED: the node asks for threads (...); environment (...); ...
#   [objdep: BROKEN zdep and the node linked by link.exe into a DLL]
#       no policy:  exit=0 :: Windows loaded ...dep-node.dll; victim_answer() = 42
#       enforced:   exit=1 :: FAILED: Windows did not load ...dep-node.dll: os error 4551
#   [objdep: the rlib twice] exit=0 :: linked 31 object(s): ... (COFF: rustc puts every function in
#       a COMDAT section, and a COMDAT name may repeat, as link.exe takes it; the ELF and Mach-O
#       loaders refuse the same case with "the symbol `...` is defined twice")
#   Other answers name the step: "FAILED: ...: not an archive" (the archive reader), "the node has
#   thread-local data of its own" (the TLS place; the emulated variant must still pass).
$objdepSrc = "$here\objnode\deps"

# ONE rustc call from the minimal signed toolchain: the dependency crate to an rlib in `$dir`.
function ObjDep-Rlib([string]$dir, [string[]]$more = @()) {
    New-Item -ItemType Directory -Force $dir | Out-Null
    Get-ChildItem $dir -File | Remove-Item -Force
    $saved = $env:PATH
    $env:PATH = "$env:SystemRoot\System32"
    if ($more.Count) { $env:RUSTC_BOOTSTRAP = '1' }
    try {
        & "$objnode\mini\bin\rustc.exe" --edition 2021 --crate-name zdep --crate-type rlib --emit=link `
            -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C embed-bitcode=no -C extra-filename=-local `
            -C target-feature=+crt-static @more --out-dir $dir "$objdepSrc\zdep\src\lib.rs"
    } finally {
        $env:PATH = $saved
        Remove-Item Env:\RUSTC_BOOTSTRAP -ErrorAction SilentlyContinue
    }
    $made = Get-ChildItem $dir -File
    "$(@($made | Where-Object Extension -eq '.rlib').Count) rlib ($(($made | Measure-Object Length -Sum).Sum) bytes), $(@($made | Where-Object { $_.Extension -in '.dll', '.exe' }).Count) PE files"
}

# The release machine's part (no policy yet): the broken variant, zdep and a caller linked by
# rustc and the machine's link.exe into a DLL, as a cargo build of a dependency would make it.
function ObjDep-Prepare {
    Try-Run 'objdep: zdep and a caller as a DLL (rustc and link.exe of this machine)' {
        & "$tc\bin\rustc.exe" --edition 2021 --crate-name zdep --crate-type rlib -C opt-level=3 -C target-feature=+crt-static `
            -C extra-filename=-rel --out-dir "$objnode\zdep-rel" "$objdepSrc\zdep\src\lib.rs"
        & "$tc\bin\rustc.exe" --edition 2021 --crate-name victim_dep --crate-type cdylib -C opt-level=3 -C target-feature=+crt-static `
            --extern "zdep=$objnode\zdep-rel\libzdep-rel.rlib" -o "$objnode\dep-node.dll" "$objdepSrc\local\victim_dep.rs"
        "signature: $((Get-AuthenticodeSignature "$objnode\dep-node.dll").Status)"
    }
}

# The user's machine: the rlib, the node, the link in memory; the native thread-local model and
# the emulated one (the dependency is compiled with the node's flags, the TLS model included).
function ObjDep-Run([string]$when, [string]$hostExe, [string]$rt) {
    Say "==== ${when}: a node with one local pure-Rust dependency (rlib, no linker) ===="
    foreach ($v in @(@('native TLS', @()), @('emulated TLS', @('-Z', 'tls-model=emulated')))) {
        $label = $v[0]
        $more = $v[1]
        $rlib = "$objnode\$when-zdep-$($label -replace ' ', '-')"
        $dir = "$objnode\$when-local-$($label -replace ' ', '-')"
        Five "objdep: one rustc call: zdep to an rlib, $label" { ObjDep-Rlib $rlib $more }
        Five "objdep: one rustc call: the node against the rlib, $label" { ObjNode-Build "$objdepSrc\local\local_wrap.rs" 'local' "$objnode\sdk" @('probe_sdk') $dir (@('--extern', "zdep=$rlib\libzdep-local.rlib", '-L', "dependency=$rlib") + $more) }
        New-Item -ItemType Directory -Force "$dir-norlib", "$dir-twice" | Out-Null
        Get-ChildItem "$dir-norlib", "$dir-twice" -File | Remove-Item -Force
        Copy-Item "$dir\*.o" "$dir-norlib" -Force
        Copy-Item "$rlib\libzdep-local.rlib" $dir -Force
        Copy-Item "$dir\*" "$dir-twice" -Force
        Copy-Item "$rlib\libzdep-local.rlib" "$dir-twice\libzdep-again.rlib" -Force
        # r15/L task 5: the parity cases `dep.obj`, `dep.no-rlib`, `dep.grant-none` and
        # `dep.rlib-twice` link the native model in the same stage.
        if ($label -eq 'native TLS') { continue }
        Five "objdep: node objects + zdep rlib, linked in memory, $label" { & $hostExe obj $rt $dir }
        Five "objdep: BROKEN the node objects without the rlib, $label" { & $hostExe obj $rt "$dir-norlib" }
        Five "objdep: grant none, the node with zdep, $label" { & $hostExe grant none $rt $dir }
        Five "objdep: the rlib twice, $label" { & $hostExe obj $rt "$dir-twice" }
    }
    Five 'objdep: BROKEN zdep and the node linked by link.exe into a DLL' { & $hostExe dll "$objnode\dep-node.dll" victim_answer }
}
# ---- r5/Z end ----
