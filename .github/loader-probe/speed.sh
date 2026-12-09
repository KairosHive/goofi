# r11/U, r12/V: the second part of probe.sh (sourced by it): the speed of today's loader and of the
# proposed one, in one process. See speed/src/main.rs for the rows and the arms.
#
# Both loaders are built into one program: the `objload` of the copy `old` under the package name
# `objload_old`, the one of `new` under its own. The names the old copy gives the linker
# (`objload_tl*`, `objload_tsd*`: its thread-local entry code) get the prefix `objold_`, or the
# program would define them twice. Nothing else of either copy changes.

# directory, the copy of today's arm, the copy of the proposed arm.
speed_build() {
    local dir="$1" start
    mkdir -p "$dir"
    cp -R "$here/speed" "$dir/speed"
    cp -R "$2/objload" "$dir/objload_old"
    cp -R "$3/objload" "$dir/objload_new"
    sed -i.bak 's/^name = "objload"/name = "objload_old"/' "$dir/objload_old/Cargo.toml"
    find "$dir/objload_old/src" -name '*.rs' -exec sed -i.bak 's/objload_tl/objold_tl/g; s/objload_tsd/objold_tsd/g' {} +
    start=$(date +%s)
    CARGO_TARGET_DIR="$dir/speed-t" RUSTFLAGS="$hostflags" cargo build --release --manifest-path "$dir/speed/Cargo.toml" >"$dir/speed-build.log" 2>&1
    echo "build: speed in $(basename "$dir"): cargo exit=$? in $(($(date +%s) - start)) s"
    grep -E '^(warning|error)' -A6 "$dir/speed-build.log" | head -30 | sed 's/^/    /'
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

# directory of the program, the word that starts each line, then the rows: five runs.
speed_runs() {
    local dir="$1" word="$2" n start
    shift 2
    for n in 1 2 3 4 5; do
        start=$(date +%s)
        "$dir/speed-t/release/speed" "$rt" "$@" >"$dir/speed-$n.log" 2>"$dir/speed-$n.err"
        echo "speed: $word run $n: exit=$? in $(($(date +%s) - start)) s"
        sed "s/^SPEED /$word run $n | /" "$dir/speed-$n.log"
        tail -3 "$dir/speed-$n.err" | cut -c1-300 | sed 's/^/    stderr: /'
    done
}

# The rows hold `;` and `,`: the shell of Windows must hand them on as they are.
export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'
speed_build "$w" "$w/old" "$w/new"
if [ -z "${SPEED_NODES_BUILT:-}" ]; then speed_nodes; fi
rt="$(ls "$w"/new-t/release/libprobe_rt.so "$w"/new-t/release/libprobe_rt.dylib "$w"/new-t/release/probe_rt.dll 2>/dev/null | head -1)"
libs="$(sed -n 's/^NOTE gpu libraries //p' "$w/nodes.log" | tr ',' '+')"
grant="$(sed -n 's/^NOTE gpu grant //p' "$w/nodes.log" | tr ',' '+')"
d="$w/new-w"
echo "speed: runtime library $rt"
speed_runs "$w" SPEED \
    "load,small,$d/edit-a,none,-,${SPEED_SMALL:-300}" \
    "load,gpu,$d/gpu-node,$grant,$libs,${SPEED_GPU:-11}" \
    "loadq,small,$d/edit-a,none,-,${SPEED_SMALL:-300}" \
    "loadq,gpu,$d/gpu-node,$grant,$libs,${SPEED_GPU:-11}" \
    "call,probe,$d/probe,all,0;0.5;2,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
    "call,thread-local,$d/tls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
    "call,std thread-local,$d/probetls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}"
# The last step of the proposed loader alone: the arm `old` of a STEP line is the proposed loader
# before that step (the copy `prev`, from prev.patch), the arm `new` is the proposed loader.
if [ -d "$w/prev" ]; then
    speed_build "$w/step" "$w/prev" "$w/new"
    speed_runs "$w/step" STEP \
        "load,small,$d/edit-a,none,-,${SPEED_SMALL:-300}" \
        "load,gpu,$d/gpu-node,$grant,$libs,${SPEED_GPU:-11}" \
        "loadq,small,$d/edit-a,none,-,${SPEED_SMALL:-300}" \
        "loadq,gpu,$d/gpu-node,$grant,$libs,${SPEED_GPU:-11}"
fi
