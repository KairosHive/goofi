# r11/U, r12/V: the second part of probe.sh (sourced by it): the speed of today's loader and of the
# proposed one, in one process. See speed/src/main.rs for the rows and the arms.
#
# Both loaders are built into one program: the `objload` of the copy `old` under the package name
# `objload_old`, the one of `new` under its own. The names the old copy gives the linker
# (`objload_tl*`, `objload_tsd*`: its thread-local entry code) get the prefix `objold_`, or the
# program would define them twice. Nothing else of either copy changes.
speed_build() {
    local start
    cp -R "$here/speed" "$w/speed"
    cp -R "$w/old/objload" "$w/objload_old"
    cp -R "$w/new/objload" "$w/objload_new"
    sed -i.bak 's/^name = "objload"/name = "objload_old"/' "$w/objload_old/Cargo.toml"
    find "$w/objload_old/src" -name '*.rs' -exec sed -i.bak 's/objload_tl/objold_tl/g; s/objload_tsd/objold_tsd/g' {} +
    start=$(date +%s)
    CARGO_TARGET_DIR="$w/speed-t" RUSTFLAGS="$hostflags" cargo build --release --manifest-path "$w/speed/Cargo.toml" >"$w/speed-build.log" 2>&1
    echo "build: speed: cargo exit=$? in $(($(date +%s) - start)) s"
    grep -E '^(warning|error)' -A6 "$w/speed-build.log" | head -30 | sed 's/^/    /'
}

# The nodes: the parity driver of the copy `new` builds them (the GPU bundle with them).
speed_nodes() {
    local start
    start=$(date +%s)
    "$w/new-t/release/parity" "$w/new" "$w/new-w" only loadtime.gpu >"$w/nodes.log" 2>"$w/nodes.err"
    echo "nodes: exit=$? in $(($(date +%s) - start)) s"
    grep -E '^(BUILD .*(gpu|FAILED)|PARITY|NOTE)' "$w/nodes.log" | cut -c1-400 | sed 's/^/    /'
    tail -3 "$w/nodes.err" | sed 's/^/    stderr: /'
}

# The rows hold `;` and `,`: the shell of Windows must hand them on as they are.
export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'
speed_build
if [ -z "${SPEED_NODES_BUILT:-}" ]; then speed_nodes; fi
rt="$(ls "$w"/new-t/release/libprobe_rt.so "$w"/new-t/release/libprobe_rt.dylib "$w"/new-t/release/probe_rt.dll 2>/dev/null | head -1)"
libs="$(sed -n 's/^NOTE gpu libraries //p' "$w/nodes.log" | tr ',' '+')"
grant="$(sed -n 's/^NOTE gpu grant //p' "$w/nodes.log" | tr ',' '+')"
d="$w/new-w"
echo "speed: runtime library $rt"
for n in 1 2 3 4 5; do
    start=$(date +%s)
    "$w/speed-t/release/speed" "$rt" \
        "load,small,$d/edit-a,none,-,${SPEED_SMALL:-300}" \
        "load,gpu,$d/gpu-node,$grant,$libs,${SPEED_GPU:-11}" \
        "loadq,small,$d/edit-a,none,-,${SPEED_SMALL:-300}" \
        "loadq,gpu,$d/gpu-node,$grant,$libs,${SPEED_GPU:-11}" \
        "call,probe,$d/probe,all,0;0.5;2,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "call,thread-local,$d/tls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "call,std thread-local,$d/probetls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" >"$w/speed-$n.log" 2>"$w/speed-$n.err"
    echo "speed: run $n: exit=$? in $(($(date +%s) - start)) s"
    sed "s/^SPEED /SPEED run $n | /" "$w/speed-$n.log"
    tail -3 "$w/speed-$n.err" | cut -c1-300 | sed 's/^/    stderr: /'
done
