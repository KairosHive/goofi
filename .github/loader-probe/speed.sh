# r11/U, r12/V, r13/W: the timed parts of probe.sh (sourced by it): two loaders in one process.
# See speed/src/main.rs for the rows and the arms.
#
# Both loaders are built into one program: the `objload` of one copy under the package name
# `objload_old`, the one of the other under its own. The names the first copy gives the linker
# (`objload_tl*`, `objload_tsd*`: its thread-local entry code) get the prefix `objold_`, or the
# program would define them twice. Nothing else of either copy changes.
#
# The copies (probe.sh makes them): `old` is the loader of the checkout, `new` is the proposed
# one. `three` is the loader before round 12 (three format files, each a whole pipeline): the
# control of round 12's row for Windows x64. `t1` and `t2` are the proposed loader after its
# first and its second step; a STEP line has the loader before a step as arm `old` and the loader
# after it as arm `new`.
#
# The part `t1` is also the part of the tries for one kind of `windows-2025` machine (the workflow
# then lists that label alone): its rows THREE and THREE1 are the rows of Task 1. Try 4 was run
# 48397902403 (twelve machines, `directives` 0.46 to 0.95 ms), try 5 run 48399365558 (twenty
# machines, 0.46 to 0.96 ms).
#
# The words that start a line, each followed by `run <n> | <row> | ...`:
#   SPEED    old, new          every load and call row (part speed)
#   THREE    three, new        the load rows (parts speed, steps and t1, Windows)
#   THREE1   three, t1         the same for the plan's step alone: one thread, as `three` has
#   STEP1    old, t1           the plan: a name looked up once and the symbol keeps the answer,
#                              no table of bound symbols, a funclet's name tested by its first
#                              byte, one hash for each global definition, a COFF relocation
#                              table as one slice (part steps)
#   STEP1X   t1d, t1           `t1d` is that step with a relocation record of 16 bytes: the
#                              record was measured (runs 48387505399 and 48392151856, words
#                              STEP1B and STEPR) and taken out; this is the take-out (part t1)
#   STEP2    t1, t2            one walk of an archive, one table of opened libraries for the
#                              process, one rule for a thread-local place; no threads
#   STEP3    t2, new           the files of a bundle read and its objects parsed on more than one
#                              thread
#   FIRST    old, new          all of a first load, by its parts (part first)
#   FILL, FILLSTD, FILLREACH   the limit of the thread-local place, each in a process of its own
#   FILLOLD, FILLSTDOLD        the first two of them with the loader of `old` first and the
#                              runtime library of `old` (Windows: the arena is the runtime
#                              library's)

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

# Windows: the load rows against the loader before round 12.
three_rows() {
    if [ -d "$w/three/objload" ]; then
        speed_build "$w/s0" "$w/three" "$w/new" b_walk
        speed_runs "$w/s0" THREE "$rt" "${loads[@]}"
        speed_build "$w/s01" "$w/three" "$w/t1"
        speed_runs "$w/s01" THREE1 "$rt" "${loads[@]}"
    fi
}

if [ "$part" = speed ]; then
    speed_build "$w" "$w/old" "$w/new" b_walk
    speed_runs "$w" SPEED "$rt" "${loads[@]}" \
        "call,probe,$d/probe,all,0;0.5;2,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "call,thread-local,$d/tls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "call,std thread-local,$d/probetls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}"
    three_rows
fi

if [ "$part" = steps ]; then
    three_rows
    speed_build "$w/s1" "$w/old" "$w/t1"
    speed_runs "$w/s1" STEP1 "$rt" "${loads[@]}"
    speed_build "$w/s2" "$w/t1" "$w/t2" b_walk
    speed_runs "$w/s2" STEP2 "$rt" "${loads[@]}" "${firsts[@]:1}"
    speed_runs "$w/s2" STEP2 "$rt" "$reach"
    speed_build "$w/s3" "$w/t2" "$w/new" a_walk,b_walk
    speed_runs "$w/s3" STEP3 "$rt" "${loads[@]}" "${firsts[@]:1}"
    speed_runs "$w/s3" STEP3 "$rt" "$reach"
fi

if [ "$part" = t1 ]; then
    three_rows
    speed_build "$w/x" "$w/t1d" "$w/t1"
    speed_runs "$w/x" STEP1X "$rt" "${loads[@]}"
fi

if [ "$part" = first ]; then
    speed_build "$w" "$w/old" "$w/new" b_walk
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
