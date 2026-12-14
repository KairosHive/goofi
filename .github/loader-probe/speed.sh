# r11/U, r12/V, r13/W, r14/A, r15/L, r16/L: the timed parts of probe.sh (sourced by it): two loaders in one process.
# See speed/src/main.rs for the rows and the arms.
#
# Both loaders are built into one program: the `objload` of one copy under the package name
# `objload_old`, the one of the other under its own. The names the first copy gives the linker
# (`objload_tl*`, `objload_tsd*`: its thread-local entry code) get the prefix `objold_`, or the
# program would define them twice. Nothing else of either copy changes.
#
# The copies (probe.sh makes them): `old` is the loader of the checkout, `new` is the proposed
# one (round 15: the retired ranges of unmapped images have one bound in bytes). Both have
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
#   RELOADKEEP, RELOADOLD      r15/L: the GPU edits with every retired range kept (part broken)
#   LONG, STAY                 r15/L: 10000 GPU edits with the memory of the process; GPU
#                              images that all stay, until the refusal (part long)
#   ARENA                      r15/L: a thread that never runs a node, and the first call of a
#                              node on a new thread, with the arena at 16, 64, 256 and 1024 KiB
#                              (part arena)
#   FILLCALL, FILLNORULE, FITS r15/L part 2: images that stay with the host's rule of a full
#                              arena and without it; the images of each bundle the arena holds
#   COST, COST14               r16/L: the first loads and the first access, the loader of the
#                              checkout (round 15, COST) or of round 14 (COST14) as `old`
#                              against the proposed one (part cost)
#   COST14S                    r16/L: COST14 with the two loaders in the other places
#   AA, P1                     r16/L: the first access, the checkout against itself (two builds
#                              of the same sources, AA) and round 15 part 1 against the
#                              checkout (P1) (part cost)
#   TLS                        r16/L: the parts of the thread-local template of a node
#   FITSGPU                    r16/L: images of the GPU bundle that stay, in a process of its own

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
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call,b_bound
    speed_runs "$w" SPEED "$rt" "${loads[@]}" \
        "call,probe,$d/probe,all,0;0.5;2,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "call,thread-local,$d/tls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "call,std thread-local,$d/probetls,all,0,${SPEED_CALLS:-2000000},${SPEED_ROUNDS:-15}" \
        "firstaccess,thread-local,$d/tls,all,0,${SPEED_THREADS:-300},1" \
        "firstaccess,std thread-local,$d/probetls,all,0,${SPEED_THREADS:-300},1" \
        "firstaccess,hold,$d/hold,all,0,${SPEED_THREADS:-300},1"
fi

if [ "$part" = first ]; then
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call,b_bound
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

if [ "$part" = fill ]; then
    # r15/L part 2: images that stay with the host's rule of a full arena (FILLCALL) and without
    # it (FILLNORULE), until a refusal or 2000 images; then how many images of the bundles of
    # tokio and of the GPU node the arena of 16 KiB holds (FITS). Run 48829138613: 30000 images
    # took 556-758 s a run on Windows, and the `first` jobs of Windows and macOS ended at their
    # 50 minutes before these rows ended. The part `fill` runs these rows; `first` does not.
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call,b_bound,b_parts
    # r16/L: what the thread-local template of each bundle holds (macOS: the GPU bundle takes
    # 320 bytes, Linux 48).
    "$w/speed-t/release/speed" "$rt" "tls,gpu,$d/gpu-node" "tls,tokio,$d/reach-tokio" "tls,thread-local,$d/tls" 2>&1 | sed "s/^SPEED /TLS | /" | cut -c1-400
    speed_runs "$w" FILLCALL "$rt" "fillcall,thread-local,$d/tls,all,0,${SPEED_FILLCALL:-2000},${SPEED_ROUNDS:-15}"
    speed_runs "$w" FILLNORULE "$rt" "fillnorule,thread-local,$d/tls,all,0,${SPEED_FILLCALL:-2000},${SPEED_ROUNDS:-15}"
    speed_runs "$w" FITS "$rt" "fillnorule,tokio,$d/reach-tokio,all@$libs,-,3000,1" "fillnorule,gpu,$d/gpu-node,$grant@$libs,-,3000,1"
    # r16/L: the GPU bundle in an arena no image used (FITS has the tokio bundle's places first).
    speed_runs "$w" FITSGPU "$rt" "fillnorule,gpu,$d/gpu-node,$grant@$libs,-,3000,1"
fi

# r14/A, r15/L: edits of a node, each row in a process of its own. Every arm uses the runtime
# library of `new`: the nodes are compiled for its build (a runtime of another build refuses
# them). A row ends with where the images lay and the memory of the process (see main.rs).
n="${SPEED_RELOADS:-1500}"
if [ "$part" = reload ]; then
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call,b_bound
    # The loader `new`: 1500 edits of each node.
    speed_runs "$w" RELOAD "$rt" "reload,thread-local,$d/tls,all,0,$n,1"
    speed_runs "$w" RELOAD "$rt" "reload,hold,$d/hold,all,0;1,$n,1"
    speed_runs "$w" RELOAD "$rt" "reload,hold-emu,$d/hold-emu,all,0;1,$n,1"
    speed_runs "$w" RELOAD "$rt" "reload,tokio,$d/reach-tokio,all@$libs,1,$n,1"
    speed_runs "$w" RELOAD "$rt" "reload,gpu,$d/gpu-node,$grant@$libs,-,$n,1"
fi
if [ "$part" = broken ]; then
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call,b_bound
    # r15/L: the broken variant of the bound of the retired ranges: the loader `new` with every
    # range kept (RELOADKEEP), and the loader `old`, which keeps every range (RELOADOLD).
    speed_runs "$w" RELOADKEEP "$rt" "reloadkeep,gpu,$d/gpu-node,$grant@$libs,-,$n,1"
    speed_runs "$w" RELOADOLD "$rt" "reloadold,gpu,$d/gpu-node,$grant@$libs,-,$n,1"
fi
if [ "$part" = long ]; then
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call,b_bound
    # r15/L: 10000 edits of the GPU bundle in one process, one run: the memory at each 1000th.
    "$w/speed-t/release/speed" "$rt" "reload,gpu,$d/gpu-node,$grant@$libs,-,${SPEED_LONG:-10000},1" 2>&1 | sed "s/^SPEED /LONG run 1 | /" | cut -c1-3000
    # The GPU bundle loaded again and again, every image staying: how many fit, and the end.
    speed_runs "$w" STAY "$rt" "stay,gpu,$d/gpu-node,$grant@$libs,-,${SPEED_STAY:-3000},1"
fi
if [ "$part" = cost ]; then
    # r16/L: four pairs of loaders in one job, five runs each (probe.sh makes the copies). COST:
    # the checkout (round 15) against the proposed one, the broken and the fixed form of the
    # first call on a new thread on macOS. COST14: round 14 against the proposed one. AA: the
    # checkout against itself, the control of a build. P1: round 15 part 1 against the checkout.
    # The arm `old, 5 % longer` of each first access row is the control of a 5 % change.
    access=(
        "firstaccess,thread-local,$d/tls,all,0,${SPEED_THREADS:-300},1"
        "firstaccess,hold,$d/hold,all,0,${SPEED_THREADS:-300},1"
        "firstaccess,std thread-local,$d/probetls,all,0,${SPEED_THREADS:-300},1"
    )
    speed_build "$w" "$w/old" "$w/new" a_walk,b_walk,b_call,b_bound
    speed_runs "$w" COST "$rt" "${firsts[@]}" "${access[@]}"
    speed_build "$w/c14" "$w/r14" "$w/new" a_walk,b_walk,b_call,b_bound
    speed_runs "$w/c14" COST14 "$rt" "${firsts[@]}" "${access[@]}"
    # The same two loaders in the other places of the program: the proposed one as `old`, round
    # 14 as `new` (run 49329298548: AA, one source in both places, read up to 1.06 on Intel Mac
    # and 1.13 to 1.39 on Arm Mac).
    speed_build "$w/c14s" "$w/new" "$w/r14" a_walk,b_walk,b_call,b_norule
    speed_runs "$w/c14s" COST14S "$rt" "${access[@]}"
    speed_build "$w/caa" "$w/old" "$w/old" a_walk,b_walk,b_call,b_bound
    speed_runs "$w/caa" AA "$rt" "${access[@]}"
    speed_build "$w/cp1" "$w/p1" "$w/old" a_walk,b_walk,b_call,b_bound
    speed_runs "$w/cp1" P1 "$rt" "${access[@]}"
fi
if [ "$part" = arena ]; then
    # r15/L, r16/L: the thread-local arena at 512 bytes (r16/L; macOS: with the word in front,
    # an allocation of the allocator's small class, not its tiny one), 16 KiB (as it is), 64 KiB,
    # 256 KiB and 1 MiB: a copy of `new` with `places::ARENA` set, and the program built with it
    # (Linux, macOS: the arena is the host's, in the loader) and its runtime library (Windows: the
    # arena is the library's). Then, five runs, the sizes in turn: what a thread costs that never
    # runs a node, and (Linux, macOS, where the runtime library is the one the nodes are built
    # for) the first call of a node on a new thread.
    sizes="512 16384 65536 262144 1048576"
    for b in $sizes; do
        rm -rf "$w/a$b"
        cp -R "$w/new" "$w/a$b"
        sed -i.bak "s/^pub(crate) const ARENA: usize = 16 \* 1024;/pub(crate) const ARENA: usize = $b;/" "$w/a$b/objload/src/places.rs"
        echo "arena $b bytes: $(grep -c "^pub(crate) const ARENA: usize = $b;" "$w/a$b/objload/src/places.rs") line set"
        speed_build "$w/s$b" "$w/old" "$w/a$b" a_walk,b_walk,b_call,b_bound
        CARGO_TARGET_DIR="$w/a$b-t" RUSTFLAGS="$hostflags" cargo build --release -p probe_rt --manifest-path "$w/a$b/win/Cargo.toml" >"$w/a$b-build.log" 2>&1
        echo "build: the runtime library with the arena at $b bytes: cargo exit=$?"
    done
    for n in 1 2 3 4 5; do
        for b in $sizes; do
            case "$(uname -s)" in
                MINGW* | MSYS* | CYGWIN*) lib="$w/a$b-t/release/probe_rt.dll"; rows=("threads,arena $b bytes,${SPEED_THREADS:-2000}") ;;
                *) lib="$rt"; rows=("threads,arena $b bytes,${SPEED_THREADS:-2000}" "firstaccess,arena $b bytes,$d/tls,all,0,${SPEED_THREADS:-300},1") ;;
            esac
            "$w/s$b/speed-t/release/speed" "$lib" "${rows[@]}" 2>&1 | sed "s/^SPEED /ARENA run $n | /" | cut -c1-400
        done
    done
fi

