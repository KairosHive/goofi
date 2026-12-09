# r11/U, r12/V, r13/W: the timed parts of probe.sh (sourced by it): two loaders in one process.
# See speed/src/main.rs for the rows and the arms.
#
# Both loaders are built into one program: the `objload` of one copy under the package name
# `objload_old`, the one of the other under its own. The names the first copy gives the linker
# (`objload_tl*`, `objload_tsd*`: its thread-local entry code) get the prefix `objold_`, or the
# program would define them twice. Nothing else of either copy changes.
#
# The copies (probe.sh makes them): `old` is the loader of the checkout, `new` is the proposed
# one (round 14: the runtime library holds an image while its code can run). Both have
# `archive::read_files`, so the program is built with the features `a_walk,b_walk`; `b_call`:
# the arm `new` reads the objects and the import records of a first load in one call, as the
# host of round 14 (Task 4).
#
# The words that start a line, each followed by `run <n> | <row> | ...`:
#   SPEED    old, new          every load and call row, and the first access (part speed)
#   FIRST    old, new          all of a first load, by its parts (part first)
#   FILL, FILLSTD, FILLREACH   the limit of the thread-local place, each in a process of its own
#   FILLOLD, FILLSTDOLD        the first two of them with the loader of `old` first and the
#                              runtime library of `old` (Windows: the arena is the runtime
#                              library's)
#   RELOAD, RELOADOLD          r14/A: edits of a node, each image called on two threads and
#                              dropped; then the images still mapped and held (part reload)

# directory, the copy of arm old, the copy of arm new, the features of the program (`a_walk`,
# `b_walk`: that arm's loader has `archive::read_files`).
speed_build() {
    local dir="$1" start
    mkdir -p "$dir"
    cp -R "$here/speed" "$dir/speed"
    cp -R "$2/objload" "$dir/objload_old"
    cp -R "$3/objload" "$dir/objload_new"
    sed -i.bak 's/^name = "objload"/name = "objload_old"/' "$dir/objload_old/Cargo.toml"
    find "$dir/objload_old/src" -name '*.rs' -exec sed -i.bak 's/objload_tl/objold_tl/g; s/objload_tsd/objold_tsd/g' {} +
    start=$(date +%s)
    CARGO_TARGET_DIR="$dir/speed-t" RUSTFLAGS="$hostflags" cargo build --release --manifest-path "$dir/speed/Cargo.toml" --features "${4:-}" >"$dir/speed-build.log" 2>&1
    echo "build: speed in $(basename "$dir") ($(basename "$2"), $(basename "$3")): cargo exit=$? in $(($(date +%s) - start)) s"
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

# directory of the program, the word that starts each line, the runtime library, then the rows:
# five runs.
speed_runs() {
    local dir="$1" word="$2" lib="$3" n start
    shift 3
    for n in 1 2 3 4 5; do
        start=$(date +%s)
        "$dir/speed-t/release/speed" "$lib" "$@" >"$dir/speed-$n.log" 2>"$dir/speed-$n.err"
        echo "speed: $word run $n: exit=$? in $(($(date +%s) - start)) s"
        sed "s/^SPEED /$word run $n | /" "$dir/speed-$n.log"
        tail -3 "$dir/speed-$n.err" | cut -c1-300 | sed 's/^/    stderr: /'
    done
}

# The rows hold `;` and `,`: the shell of Windows must hand them on as they are.
export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'
if [ -z "${SPEED_NODES_BUILT:-}" ]; then speed_nodes; fi
rt="$(ls "$w"/new-t/release/libprobe_rt.so "$w"/new-t/release/libprobe_rt.dylib "$w"/new-t/release/probe_rt.dll 2>/dev/null | head -1)"
libs="$(sed -n 's/^NOTE gpu libraries //p' "$w/nodes.log" | tr ',' '+')"
grant="$(sed -n 's/^NOTE gpu grant //p' "$w/nodes.log" | tr ',' '+')"
d="$w/new-w"
echo "speed: runtime library $rt"
loads=(
    "load,small,$d/edit-a,none,-,${SPEED_SMALL:-300}"
    "load,gpu,$d/gpu-node,$grant,$libs,${SPEED_GPU:-11}"
    "loadq,small,$d/edit-a,none,-,${SPEED_SMALL:-300}"
    "loadq,gpu,$d/gpu-node,$grant,$libs,${SPEED_GPU:-11}"
)
# small: 5 object files. mid: 16 object files. reach: the node that uses tokio, 16 object files
# and 21 archives. gpu: 16 object files and about 50 archives.
firsts=(
    "first,small,$d/edit-a,none,-,${SPEED_SMALL:-300}"
    "first,gpu,$d/gpu-node,$grant,$libs,${SPEED_FIRST:-7}"
    "first,mid,$d/probe,all,-,${SPEED_SMALL:-300}"
)
# The bundle of the node that uses tokio has thread-locals with destructors: each image keeps
# its place of the thread-local arena for good (Windows refuses a load when it is full, Linux
# gives the slower form). So the row has a process of its own and 84 loads in it.
reach="first,reach,$d/reach-tokio,all,$libs,${SPEED_REACH:-20}"

if [ "$part" = speed ]; then
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call
    speed_runs "$w" SPEED "$rt" "${loads[@]}" \
        "call,probe,$d/probe,all,0;0.5;2,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "call,thread-local,$d/tls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "call,std thread-local,$d/probetls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "firstaccess,thread-local,$d/tls,all,0,${SPEED_THREADS:-300},1" \
        "firstaccess,std thread-local,$d/probetls,all,0,${SPEED_THREADS:-300},1" \
        "firstaccess,hold,$d/hold,all,0,${SPEED_THREADS:-300},1"
fi

if [ "$part" = first ]; then
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call
    speed_runs "$w" FIRST "$rt" "${firsts[@]}"
    speed_runs "$w" FIRST "$rt" "$reach"
    # A fill row can fill the place of a loader for good: a process for each.
    speed_runs "$w" FILL "$rt" "fill,thread-local,$d/tls,all,0,${SPEED_FILL:-200000},${SPEED_ROUNDS:-15}"
    speed_runs "$w" FILLSTD "$rt" "fill,std thread-local,$d/probetls,all,0,${SPEED_FILL:-200000},${SPEED_ROUNDS:-15}"
    # The same with the bundle of the node that uses tokio (88 bytes of thread-locals with
    # destructors): few calls, each makes a runtime of tokio.
    speed_runs "$w" FILLREACH "$rt" "fill,reach,$d/reach-tokio,all@$libs,0,${SPEED_FILLREACH:-20},3"
    # The loader of `old` first, with its own runtime library where the arena is in it (Windows).
    echo "speed: runtime library of old ${oldrt:-$rt}"
    speed_runs "$w" FILLOLD "${oldrt:-$rt}" "fillold,thread-local,$d/tls,all,0,${SPEED_FILL:-200000},${SPEED_ROUNDS:-15}"
    speed_runs "$w" FILLSTDOLD "${oldrt:-$rt}" "fillold,std thread-local,$d/probetls,all,0,${SPEED_FILL:-200000},${SPEED_ROUNDS:-15}"
fi

if [ "$part" = reload ]; then
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call
    # r14/A: 1500 edits of a node with the loader `new`, then with the loader `old` (300 of the
    # GPU bundle: an image of `old` stays mapped), each row in a process of its own.
    n="${SPEED_RELOADS:-1500}"
    # Both arms use the runtime library of `new`: the nodes are compiled for its build (a
    # runtime of another build refuses them), and its thread-local arena is the one of `old`.
    for arm in reload reloadold; do
        word=RELOAD
        gpus="$n"
        if [ $arm = reloadold ]; then
            word=RELOADOLD
            gpus=300
        fi
        speed_runs "$w" $word "$rt" "$arm,thread-local,$d/tls,all,0,$n,1"
        speed_runs "$w" $word "$rt" "$arm,hold,$d/hold,all,0;1,$n,1"
        speed_runs "$w" $word "$rt" "$arm,hold-emu,$d/hold-emu,all,0;1,$n,1"
        speed_runs "$w" $word "$rt" "$arm,tokio,$d/reach-tokio,all@$libs,1,$n,1"
        speed_runs "$w" $word "$rt" "$arm,gpu,$d/gpu-node,$grant@$libs,-,$gpus,1"
    done
fi
