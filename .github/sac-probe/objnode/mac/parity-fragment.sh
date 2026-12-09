# ---- r13/W begin: one case list under the hardened runtime ----
# The parity driver (objnode/win/parity: the node cases of the object loader, the same list and
# the same lines on Linux, Windows and macOS) beside the script cases of mac-fragment.sh. No
# script case is removed.
#
# Use: at the end of mac-fragment.sh, which gives `say`, `entitlements`, `$here`, `$out`,
# `$objdir`, `$objrel`, `$objrt` and `$objsdk`:
#     source "$here/objnode/mac/parity-fragment.sh"
#
# The driver stands beside `objhost` and the runtime dylib. It runs once for each of the two
# variants of this stage that stand for goofi's own signature: `jit` (the hardened runtime and
# allow-jit) and `forced-jit` (the same rules asked for by name: the one to read on a runner
# with System Integrity Protection off). The directory of a variant holds
#     objhost              a copy of this stage's signed `objhost-<variant>`
#     libprobe_rt.dylib    a copy of this stage's signed runtime dylib
#     libprobe_sdk-*.rlib  the SDK
#     parity               the driver of the stage's cargo build, signed as the `hardened`
#                          variant is: the code-signing options of the variant, no entitlement
# and the driver builds each node with the `rustc` and `cargo` of PATH, as on a plain runner.
#
# How to read the output. Every line of the driver is printed as it is:
#   PARITY-TARGET <triple> | <rustc> | macos
#   BUILD <step> | ok | ...
#   PARITY <case> | x5 | exit=<code> | <answer>
#   FACTS  <case> | <numbers of the link>
#   PARITY-END cases=<n> five-of-five=<n> other=<n> build-errors=<n>
# EXPECTED for each variant: the `PARITY` lines that the loader probe prints for the same system
# (.github/loader-probe, part parity), and
#   PARITY-END cases=85 five-of-five=85 other=0 build-errors=0
# (85 with the cases of round 13, 81 without them). Then, after the second variant:
#   [objparity: forced-jit against jit] PARITY-SAME 85 lines equal, 0 differ
# with a line `PARITY-DIFF jit: ...` or `PARITY-DIFF forced-jit: ...` before it for each `PARITY`
# line that one of the two has and the other has not.
# Other answers name the step:
#   "BUILD setup | ..."                  objhost, the runtime dylib or the SDK rlib is not beside the driver
#   "PARITY <case> | x5 | exit=not started | ..."   macOS did not start objhost
#   "... FAILED: the link in memory: mmap(MAP_JIT) ..."   the variant has no allow-jit
#   "... the runtime library: ... different Team IDs"     library validation refused the ad hoc
#                                        runtime dylib (see the head of mac-fragment.sh)
objpw="$objdir/parity-w"
objpfirst=''
for objpv in jit forced-jit; do
    if [ ! -x "$objdir/objhost-$objpv" ] || [ ! -x "$objrel/parity" ]; then
        say "objparity $objpv: no objhost-$objpv or no parity of the cargo build; this part is skipped"
        continue
    fi
    objpd="$objdir/parity-$objpv"
    rm -rf "$objpd"
    mkdir -p "$objpd"
    cp "$objdir/objhost-$objpv" "$objpd/objhost"
    cp "$objrt" "$objsdk" "$objrel/parity" "$objpd/"
    case "$objpv" in forced-*) objpo=runtime,enforcement,kill,hard ;; *) objpo=runtime ;; esac
    entitlements objnode-parity
    codesign --force --sign - --options "$objpo" --entitlements "$out/objnode-parity.plist" "$objpd/parity" || say "codesign refused the options $objpo"
    say "==== objparity $objpv: the parity driver, the case list of the loader probe ===="
    say "objparity $objpv: parity: $(codesign -dv "$objpd/parity" 2>&1 | grep -E 'flags|Signature' | tr '\n' ' ')"
    say "objparity $objpv: objhost: $(codesign -dv "$objpd/objhost" 2>&1 | grep -E 'flags|Signature' | tr '\n' ' ')"
    objpstart=$(date +%s)
    "$objpd/parity" "$here/objnode" "$objpw" >"$objpd.log" 2>"$objpd.err"
    objpcode=$?
    cat "$objpd.log"
    say "objparity $objpv: the driver ended with exit=$objpcode in $(($(date +%s) - objpstart)) s"
    tail -5 "$objpd.err" | sed 's/^/    stderr: /'
    grep '^PARITY ' "$objpd.log" >"$objpd.parity"
    if [ -z "$objpfirst" ]; then
        objpfirst="$objpv"
        continue
    fi
    diff "$objdir/parity-$objpfirst.parity" "$objpd.parity" | grep '^[<>]' | sed "s/^</PARITY-DIFF $objpfirst:/; s/^>/PARITY-DIFF $objpv:/"
    say "[objparity: $objpv against $objpfirst] PARITY-SAME $(comm -12 <(sort "$objdir/parity-$objpfirst.parity") <(sort "$objpd.parity") | wc -l | tr -d ' ') lines equal, $(diff "$objdir/parity-$objpfirst.parity" "$objpd.parity" | grep -c '^[<>]') differ"
done
# ---- r13/W end ----
