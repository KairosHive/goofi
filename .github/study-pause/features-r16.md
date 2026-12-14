# Round 16, F: every feature of goofi against the distribution path

Repository at `0f023bc` (branch `claude/affectionate-albattani-giwcir`). `R` = `/home/user/goofi`,
`D` = `R/roadmap/distribution.md`, `P` = `S/shared/windows-probe-results.md`.

## State

| Task | State | Evidence |
|---|---|---|
| 1 Inventory from the code | done | file reads in this round; references `path:line` below |
| 2 Each line against the design | done, 44 rows | `D` and `P` as cited; no run of mine |
| 3 Order of work | done, 18 items | derived from the gaps of Task 2 |

I ran no build, no test and no CI job. I changed no file of the repository. One read outside
the repository: the `jack-sys 0.5.1` crate from crates.io (its `build.rs` calls
`pkg_config::find_library("jack")` and unwraps it on Linux); the download is removed.
Every number below is copied from `D` or `P` at the line given, or counted by `ls`/`grep` on the
tree in this round. Evidence grades: **M** measured (a run the lead read, place given), **A**
agent report, **D** designed, not built, **N** not covered, **I** my inference from code (no run).

## Task 1: inventory

### 1.1 Node files (full list: Appendix A)

`ls R/node-bundles/*/*.{rs,py,wgsl}`: 15 bundles, 222 node files: 85 `.rs`, 85 `.py`, 52 `.wgsl`.
Not counted: `image-generation/tools/*.py` (setup scripts), `texture/tests/*.py` (tests).

| Kind | Engine | Count | Beyond the SDK | OS service |
|---|---|---|---|---|
| `.rs` | signal | 65 (signal 48, simulation 14, eeg 1, graphics 1, image 1) | `rustfft` in 6 (Fft, Psd, Hilbert, Autocorrelation, FreqShift, Wavelet); `realfft`, `libm` allowed, used by none (`grep`) | files: ColorLut (`std::fs`), Array-, String-, TablePlayback (`goofi_core::replay::open`); threads: Vectorize; time: Noise, ColorLut. These 6 files match "79 of 85 ask nothing" (`D:207`) by count (I) |
| `.rs` | audio | 20 (audio 19, biotuner 1) | none | none |
| `.rs` | graphics | 0 | - | - |
| `.wgsl` | graphics | 52 | naga/wgpu of the program | GPU |
| `.py` | signal (`goofi.SignalNode`) | 81 | see 1.3 | network 8, MIDI 1, NDI out 1, agent 1, model downloads 7 |
| `.py` | graphics (`goofi.GraphicsNode`) | 4 (Depth, camera, ndi_in, video_file) | torch, cv2, cyndilib | camera, NDI, CUDA |

Engine of a `.py` node: its base class, read by `grep`. Allowed crates per engine:
`R/backend/goofi-build/src/lib.rs:31-39`. Model downloads: the 8 files that call
`from_pretrained`, `hf_hub_download` or a dataset fetch (DINO, Depth, DinoDecode, eeg_playback,
material_encoder, material_space, prompt_mask, space_draw); Depth is a graphics node.

### 1.2 Engines and devices (all code in the program unless named)

| Surface | Code | Platform reach |
|---|---|---|
| Audio hosts | cpal 0.18 `pulseaudio, jack, realtime, realtime-dbus` (`engines/goofi-audio/Cargo.toml:25`), ASIO feature on by default (`goofi-cli/Cargo.toml:41-45`) | WASAPI, ASIO (vendor driver DLL in process), CoreAudio, ALSA (linked), PulseAudio (Rust client), JACK (system or user library; Linux build needs `libjack` by pkg-config, `goofi-init/src/lib.rs:131-133`) |
| RT priority | `audio_thread_priority` (git fork, `Cargo.toml` patch), `libdbus-sys` vendored (`goofi-audio/Cargo.toml:38`) | RTKit over D-Bus, MMCSS, Mach thread policy |
| Browser clock | `BROWSER_DEVICE = "browser"` (`goofi-audio/src/lib.rs:250`), `/audio` Opus or PCM (`goofi-bridge/src/listen.rs:14-47`), `unsafe-libopus` (Rust), browser `AudioDecoder` + worklet (`frontend/src/lib/stores/listen.svelte.ts:15-51`) | any browser with WebCodecs, else PCM |
| MIDI | midir 0.11 in bridge (`goofi-bridge/Cargo.toml:47`) and audio `MidiIn` (`goofi-audio/src/nodes/midi_in.rs`) | ALSA seq, WinMM, CoreMIDI |
| VST3 | `vst3` 0.3 + libloading (`goofi-audio/Cargo.toml:30`), scan child `goofi vst3-scan` (`goofi-audio/src/vst3/mod.rs:321`, `goofi-cli/src/main.rs:33`), editors in native windows | vendor plug-in binaries in process |
| GPU | wgpu 30 `vulkan, metal, dx12` (`goofi-graphics/Cargo.toml:17`), `ash` on Linux | system loader and drivers |
| Windows | `goofi-window`: X11 by `dl-libxcb`, Win32, Cocoa through objc2 (`goofi-window/Cargo.toml:17-32`) | no Wayland-native path |
| Texture to Python | Vulkan buffer exported as fd, mapped with CUDA in the child (`goofi-graphics/src/share.rs:1-12`; `goofi-pymod/src/gpu.py:41-43` `ctypes.CDLL("libcuda.so.1")`) | Linux only; elsewhere pixels (`share.rs:257-262`) |
| Video in/out | Python: OpenCV camera and file, NDI by cyndilib (Vizrt runtime) | OS camera API through OpenCV |
| Video record | `ffmpeg` from PATH (`goofi-record/src/video.rs:46,185,233`); encoders tried: videotoolbox (macOS), nvenc, amf (Windows), qsv, vaapi per `/dev/dri/renderD*` (Linux), libx264 (`video.rs:96-135`); container `mkv` (`video.rs:52`) | |
| Other records | `npy`, `csv`, `txt`, `wav` in the program (`goofi-record/src/stream.rs:55-63`) | files |
| Network | Python nodes: OSC, LSL, WebSocket, WebRTC (`node-bundles/signal/*_in.py`, `*_out.py`), origin check `goofi.net` | LAN sockets |
| File watch | `notify` 8 (`goofi-bridge/Cargo.toml:40`) | inotify, ReadDirectoryChangesW, FSEvents |

### 1.3 Python tiers and packages

- Two interpreters by uv: free-threaded `3.14.6t` (embedded through pyo3, in process) and GIL
  `3.12.13` (subprocess) (`goofi-init/src/python.rs:12-15`). A node runs in process when it is
  free-threading safe and the `embed` feature is on (`goofi-runtime/src/python/catalog.rs:21-31`).
  Graphics tick nodes run in a child (`roadmap/texture-plane.md:17`).
- `requirements.txt` goes to both interpreters, `requirements-gil.txt` to the GIL one only
  (`goofi-init/src/python.rs:94-97`). 16 requirement files in 15 bundles plus
  `image-generation/tools/requirements.txt`. Versions are not pinned (`>=` or bare names).
- Direct requirements (25): pydantic-ai-slim[9 providers], elevenlabs, torch, transformers,
  huggingface_hub, depth_pro_2 (git), biotuner (git, pinned commit), Pillow, antropy, PyWavelets,
  mediapipe, opencv-contrib-python, mne, scipy, networkx, cyndilib, onnxruntime, aiortc, mido,
  pylsl, python-osc, python-rtmidi, websockets, diffusers, peft. Tools file adds diffusers,
  transformers, optimum-quanto, accelerate, safetensors, peft, opencv pins. Imported but not
  named: numpy, openai, av, safetensors, `fluxrt` (a prepared checkout).
- Native files, Windows x64 census (`P:41-48`, M): NotSigned in numpy, scipy, sklearn, av, torch,
  numba, cyndilib, PIL, matplotlib, cv2, mediapipe, pylsl, rtmidi, pywt; signed by vendor:
  onnxruntime (Microsoft), cyndilib NDI runtime (Vizrt), torch OpenMP (Intel).
- Wheels missing per target (`P:180-183`, M, closure with `--only-binary :all:`): x64 FT:
  opencv-contrib-python, python-rtmidi, safetensors and transformers pins. arm64 GIL: torch,
  torchvision, timm, cyndilib, aiortc, python-rtmidi, peft, accelerate, optimum-quanto, opencv
  pin. arm64 FT: antropy, python-rtmidi and the same pins. x64 GIL: none. Linux and macOS: not
  measured.
- Run-time install: at serve start, a terminal `y/N` prompt, then `uv pip install`
  (`goofi-cli/src/main.rs:625-676`).
- CUDA PyTorch for FluxRT: a manual `uv pip install ... --index-url download.pytorch.org` and
  `tools/prepare.py` (`git clone`, `git apply`, Hugging Face download)
  (`node-bundles/image-generation/README.md`, `tools/prepare.py:27-37`).

### 1.4 Programs goofi starts

| Program | Who, when | Function |
|---|---|---|
| `cargo` | node build: every `.rs` not built yet; at goofi build for the 85 shipped | `goofi-build/src/lib.rs:125-170,172-175`; `goofi-bridge/build.rs:44-78` |
| `rustc` | `goofi-init` (host triple) | `goofi-init/src/lib.rs:290-296` |
| `uv` | init (venvs, wheels, packages, `tool run maturin`); serve start (missing packages); plugin `uv sync --locked` | `goofi-init/src/python.rs:19`, `lib.rs:206-233`; `goofi-cli/src/main.rs:646,675`; `goofi-bridge/src/plugins.rs:745` |
| `npm` | init (`npm install`); goofi build (`npm run build`); plugin load (`npm ci`, `npm run build`) | `goofi-init/src/lib.rs:75`; `goofi-bridge/build.rs:203-204`; `plugins.rs:696-705` |
| `ffmpeg` | probe, one trial encode per encoder, the recording | `goofi-record/src/video.rs:46,173,233` |
| `pkg-config`, `clang` | init only (Linux audio libs; Windows libclang for ASIO bindgen) | `goofi-init/src/lib.rs:140,175` |
| `python` (GIL venv) | node probe `python -c` per `.py` at scan; GIL node child; plugin backend `python -u -m goofi_plugin` | `goofi-runtime/src/library/probe.rs:88-95`; `python/subproc.rs:19`; `plugins.rs:168` |
| `goofi` itself | `host serve` (signal/graphics node built after boot), `host describe` (read a library in a child), `vst3-scan` | `goofi-runtime/src/hosted.rs:37-46`; `library/rust.rs:55-65`; `vst3/mod.rs:321` |
| `$SHELL -lc` / `cmd /C` + agent CLI | `agent start` in a PTY (portable-pty); defaults claude, codex, opencode | `goofi-agent/src/lib.rs:836-850`; `goofi-supervisor/src/layout.rs:73-79` |
| `git` | FluxRT setup script only (a person runs it) | `image-generation/tools/prepare.py:27-37` |
| a browser | none at HEAD: goofi prints the URL | `R/AGENTS.md` Architecture |

`Tool` enum: Cargo, Rustc, Uv, Npm, Ffmpeg, all from PATH (`goofi-supervisor/src/layout.rs:127-146`).

### 1.5 Other surfaces

| Surface | Code |
|---|---|
| Hosted child and exchange | shm mailboxes + loopback doorbell (`goofi-transport/src/{exchange,shm,door}.rs`), `Spawned` (`hosted.rs:51-90`) |
| Native load today | libloading of a cdylib in process (`goofi-build/src/lib.rs:282-366`); audio always in process (`lib.rs:37` `hosted: false`) |
| Expressions | `PyExprEvaluator` on the embedded FT interpreter (`goofi-cli/src/main.rs:617-623`) |
| Plugins | `~/.goofi/plugins/<id>`, Python backend, optional `pyproject.toml` + `uv.lock`, npm-built frontend, `nodes/` scanned as a bundle (`R/sdk/README.md:1-40,205-207`) |
| Agent plane | portable-pty, session-wide record, loopback views (`goofi-agent/src/lib.rs`) |
| MCP | `/mcp`, one tool `goofi_exec`, off by default (`goofi-bridge/src/mcp.rs:1-30`, `lib.rs:550`) |
| Skills | `skills/*` embedded and seeded (`goofi-bridge/build.rs:84-90`) |
| `.gfi` | zip of `patch.yaml` + `workspace/` (`goofi-graph/src/archive.rs:1-15,141,221`) |
| Trust-relevant paths | workspace `.rs`/`.py`/`.wgsl`, expressions, requirement installs, agent start, plugin backends and frontends, `~/.goofi/custom` |
| Library ops at HEAD | `library list/get/save/refresh` (`goofi-bridge/src/ops/library.rs:9-32`); `library install` from git is not built (`roadmap/library.md:5-7`) |
| Origin guard | `goofi-bridge/src/origin.rs` |

### 1.6 What `goofi-init` provisions and what the binary embeds

- `goofi-init` (`goofi-init/src/lib.rs:36-81`): needs `uv` and `npm` on PATH; Linux `pkg-config`,
  ALSA and JACK dev packages (`:131-161`); Windows libclang (`:169-184`); two venvs; the `goofi`
  wheel built by `uv tool run maturin` per interpreter (`:206-233`); every bundle requirement;
  `.cargo/config.toml` with `PYO3_PYTHON` and an absolute `-Wl,-rpath` to libpython
  (`:256-278`); `npm install`; removes `target/` artifacts older than three days.
- `goofi-cli/build.rs:25-47` copies `python*.dll` beside the executable on Windows.
- Embedded in the binary: the SPA (`goofi-bridge/build.rs:245-258`), the skills (`:84-90`), every
  bundle file and the 85 built cdylibs (`:44-78`), the SDK sources with the workspace
  `Cargo.toml` and `Cargo.lock` (`goofi-build/build.rs:8-49`), the plugin SDKs
  (`plugins.rs:19-20`).
- CI today: Linux runs the situations; macOS runs a platform subset; Windows only builds and
  boots (`.github/workflows/ci.yml:111-145`, `roadmap/windows-cleanup.md`).

## Task 2: each line against the design

Columns: design decision in `D`; evidence; hot path (what runs for each frame, block or tick);
gap and the smallest experiment with its pass line.

| # | Feature | Design (`D`) | Evidence | Hot path | Gap, experiment, pass line |
|---|---|---|---|---|---|
| 1 | 65 shipped Rust signal nodes | objects in the signed version tree, one loader (`D:172-173`, `D:58-104`) | M for Fft, Psd, Math, Filter, Null on Windows (`D:155-162`, `P:617-678`); "every node of the study answers the same" on Linux (`D:78`); 79 of 85 ask no class (`D:207`, run not named) | CHANGES: non-inline SDK and std calls go through stubs into the runtime library (256 calls 1.02 Win Arm, 0.93 x64 noisy, `P:908,918`); TLS native model 1.00 Win Arm (`D:168-171`); first call on a new thread +0.5 to 0.7 µs Linux x64 (`D:114-116`); past 256 fast TLS places each access is a call, 13 against 16 ns x64 (`D:628-632`). Linux steady rows: none (`D:161`: 0.56 to 1.02, spread to 80 %) | Not all 85 run through the path. Driver case: the 85 shipped objects against the 85 cdylibs, fixed requests, 6 runners, bit-equal 5 of 5. Linux speed rows on hosted ubuntu x64 and arm64 with a 5 % control: pass = every row inside the spread of the control |
| 2 | 20 shipped Rust audio nodes | same | M Win Arm: Gain 1.03 to 1.04, the audio call alone 1.03 steady (`D:157-158`); x64 inside 5 % (`D:159-160`); macOS no steady row | CHANGES as row 1, in the audio callback. A 3 % to 4 % loss is measured on Win Arm. `D:162` accepts "inside 5 %"; the owner asks "without any runtime performance impact" | Decision or fix. Experiment: the hypotheses of `P:650-655` (import call, runtime TLS accessor, unwind lookup), each a fixture on Win Arm, 5 of 5; pass = audio Null at 1.00 within the control spread |
| 3 | Run-time Rust nodes (custom, workspace, plugin `nodes/`) | bundled `rustc --emit=obj`, in-memory link, unmap on edit (`D:62-66,174-175`) | M build on Windows (`D:65-66`); hold rule 1500 of 1500 on 6 runners (`D:105-113`); limit of edits Win x64 709, Arm 820, Arm Mac 496 in 2 of 5 (`D:620-627`) | Signal/graphics today pay a process hop (`hosted.rs:37-46`); design in process removes it, or keeps the child (`D:801-803`, open) | Not built in `goofi_build` (`D:709-711`). Save-to-running time not measured against cargo. Experiment after the move: situation "an edited node answers the new value", 6 runners; time from save to first reply, cargo vs rustc, pass = not slower |
| 4 | Allowed crates rustfft, realfft, libm | precompiled SDK rlibs (`D:47-49`) | M Fft 0.97 to 0.98, Psd 1.00 Win Arm (`P:630-631`) | rustfft is generic: monomorphized in the node, same as the cdylib (I) | realfft, libm used by no shipped node: one case each in the driver |
| 5 | Graphics-engine Rust nodes (SDK, texture in/out) | same path, `hosted: true` | N: no shipped node, no bench row; the GPU node of the study is a node's own wgpu device (`D:373-379`), another feature | CHANGES as row 1, on the render tick | Experiment: a graphics SDK node with a texture in and out, linked, CPU adapter on each runner, bytes equal to the cdylib 5 of 5 |
| 6 | 52 WGSL shader nodes | not named | none needed for SAC (naga/wgpu in the signed program; no file the OS loads) (I) | same machine code if the release profile is the same (`R/Cargo.toml` `lto = "thin"`, `codegen-units = 1`) | Trust gate: `D:248-249` names workspace `.rs` and `.py`, not `.wgsl`. Decision: does `restricted` stop workspace shaders? |
| 7 | Python FT in process (embedded) | Windows: signed index, `--require-hashes` (`D:392-397`); Linux/macOS: PyPI (`D:402`) | M Windows (`P:180-195`, `P:261-266`) | Same interpreter and wheel code; Authenticode adds a certificate table and leaves code bytes (I, not measured as speed) | (a) How the program finds libpython in a component tree: today an absolute rpath (`goofi-init/src/lib.rs:256-278`) and DLL copy beside the exe (`goofi-cli/build.rs:25-47`); `D:43-46` puts the interpreter in `components/`. N. Experiment: release-form program with the interpreter in `components/python-<v>`, start on 6 runners, `import numpy` in process, 5 of 5. (b) macOS: libpython and PyPI extension modules in a hardened-runtime program: N (`P:220-240`: under `runtime,library` a dlopen of an ad hoc library FAILED, a floor). Experiment: the program signed with the hardened runtime and `allow-jit`, embedded FT Python imports numpy, scipy, Pillow on a Mac with SIP on (owner) and on the hosted Mac with forced flags (floor); pass = import works 5 of 5 |
| 8 | Python GIL subprocess tier | same | M Windows (`P:52-77,171-205`) | same as row 7 | Wheels missing per target (1.3): `D:816` "which bundles are absent" open. Experiment: CI wheel build for each missing package and target, or the list of absent bundles; Linux arm64 and macOS x64 closures not measured |
| 9 | Python graphics tick nodes (Depth, camera, ndi_in, video_file) | as row 8 | as row 8 | child call per tick, same as today | camera: macOS camera permission for a process started under `Goofi.app` N (I). Experiment on a Mac with SIP on (owner) |
| 10 | CUDA texture sharing | not named | none | Linux only today (`share.rs:5-8`); design keeps Linux Python from PyPI, so same (I) | None for the path on Linux. Windows has no sharing today |
| 11 | CUDA PyTorch (FluxRT, `image-generation`) | not named | N | same | Windows under SAC: a wheel from download.pytorch.org is outside goofi's index and its DLLs are unsigned (torch NotSigned, `P:44`) (I). A narrowing until the index carries CUDA torch. Owner: NVIDIA GPU, size decision |
| 12 | Param expressions | trust gate stops them in `restricted` (`D:248`) | D | same evaluator in process | Not built |
| 13 | Python probe at scan (`python -c`) | not named | N | not hot | Under SAC it runs the signed interpreter: covered by row 8 (I) |
| 14 | Package install at run time | approval op, index, hashes (`D:397,401`) | D; today a terminal prompt (`goofi-cli/src/main.rs:663-675`) | not hot | Not built. A package the user adds outside the index stays blocked on Windows (M `P:65-66`): a stated narrowing (`D:543-546`) |
| 15 | Rust engine code (signal, audio, graphics engines, bridge) | signed program built by CI | M only for probe programs, not goofi (`D:870-871`) | same code if CI builds with the same profile and the dynamic CRT (`D:53-56`) (I) | The real goofi binary never ran under the policy. Experiment: the release-form goofi under the enforced stand-in, `goofi --headless` boots and answers `session status`, 5 of 5 |
| 16 | Audio: WASAPI, CoreAudio, ALSA, PulseAudio | in the program | none needed (I) | same | Linux: the release binary links `libasound.so.2`; `libjack` by pkg-config at build (`goofi-init/src/lib.rs:131-133`, jack-sys `build.rs`). NEEDED list not read. Experiment: `readelf -d` of a release build, then start on the five distros of `D:424-428` without audio dev packages; pass = boots |
| 17 | Audio: ASIO | vendor DLL, refusal reported (`D:543-550`) | D | same | Not built; ASIO licence check open (`D:748-749`). Owner: a sound card with an ASIO driver |
| 18 | Audio: JACK on Windows and macOS | not named | N | same | JACK libraries are user-installed third-party files: pass or fail on their signature (I) |
| 19 | Browser clock + Opus | not named | none needed: same embedded bytes | same | Firefox and WebKit e2e not run (`D:747`) |
| 20 | MIDI (midir) | not named | none needed | same | none |
| 21 | MIDI out from Python (mido + python-rtmidi) | as row 8 | M: python-rtmidi has no wheel on x64 FT, arm64 GIL and FT (`P:180-183`) | same | signal `requirements.txt` goes to FT too (`python.rs:94-97`): CI wheel or absent |
| 22 | VST3 hosting and the scan child | vendor signature, refusal reported (`D:543-550`) | D | same | macOS: third-party plug-ins in a hardened-runtime host are not covered (`D:138-139` names only `allow-jit`). Experiment on a Mac with SIP on (owner): load a vendor plug-in in the signed host, 5 of 5 |
| 23 | GPU device of the engine | not named | none needed: system loader and drivers | same | The node-side rule (`D:386-388`) does not apply to the engine (I). A discrete GPU never ran (`D:864-865`): owner |
| 24 | Native output windows | not named | N | same | macOS: a window of a program started from `Contents/Helpers` (`D:435-440`) not seen (I). Experiment on the hosted Mac: `Window.wgsl` opens a window under `open Goofi.app` |
| 25 | A node's own GPU device (wgpu in a node) | system grant (`D:359-366`) | M Linux lavapipe, macOS Metal, Windows DX12 CPU (`D:373-379`, `P:1146-1165,1295-1310`) | node's own device | Not a HEAD feature: a node can use only rustfft, realfft, libm today (`goofi-build/src/lib.rs:31-39`) |
| 26 | Network nodes (OSC, LSL, WebSocket, WebRTC) | Python tier | as row 8; aiortc no arm64 GIL wheel (`P:182`) | same | Windows Firewall rule follows the listening program; a Python child under `components/python-<v>` changes path with the version (`D:451-452` covers only goofi's program) (I). macOS local network permission N (I) |
| 27 | Bluetooth LE biosignals | today through LSL; `goofi_sdk::device` (`D:355-358`) | D; device bundle M (`D:373-379`) | same today | `goofi_sdk::device` not built (`D:716`); Bluetooth adapter on Windows: owner (`D:866`) |
| 28 | NDI (cyndilib) | goofi signs beside the vendor (`P:268-279`) | M Windows (`P:268-279`) | same | No arm64 GIL wheel (`P:182`); legal review (`D:750`) |
| 29 | Camera and video file (OpenCV) | Python tier | M Windows import only | same | macOS camera permission as row 9 |
| 30 | Record npy, csv, txt, wav | in the program | none needed | same | none |
| 31 | Record video (ffmpeg) | signed ffmpeg component with `h264_mf`, `h264_videotoolbox` (`D:551-552`) | D | encoder runs in ffmpeg, fed by a pipe: same shape | The code never tries `h264_mf`; it tries nvenc, amf, qsv, vaapi, libx264 (`video.rs:96-135`), which `D` does not name; libx264 is an open licence decision (`D:811-812`). Experiment: component build with the code's list made to match, record test on a runner with no ffmpeg on PATH (`D:722`); hardware encoders need a GPU (owner) |
| 32 | Hosted child `goofi host serve` | crash isolation open (`D:801-803`) | A hop cost (`D:239-242`); M confinement (`D:231-238`) | hop as today, or none | Decide; then the child links objects in memory: measured only in the confined form |
| 33 | `goofi host describe` | N | N | not hot | Under the design the loader reads the manifest in process or in the child: decide |
| 34 | Exchange (shm + loopback doorbell) | not named | none needed | same | none |
| 35 | Plugin frontend build (npm at load) | plugins ship `frontend/dist`; goofi runs no npm (`D:553-555`) | D | not hot | A narrowing: the author builds. Not built (`D:723`) |
| 36 | Plugin Python backend and `uv sync --locked` | N | N | not hot | Windows: a plugin's native dependency from PyPI is outside the index and blocked (M by analogy `P:65-66`). State it, or let `plugin trust` bring its lock into a signed index. Experiment: plugin with a native dependency under the stand-in |
| 37 | Agent plane (PTY, shell, agent CLI) | vendor signature; stopped in `restricted` (`D:248,543-546`) | D | not hot | none for the path |
| 38 | MCP | grants are requests confirmed in the browser (`D:255,807-808`) | D | not hot | An exception to "one capability interface", owner decision |
| 39 | `.gfi` archive, workspace files | HMAC tag, trust states (`D:244-259`) | D; `WldpCanExecuteFile` M (`D:256-259`) | not hot | Not built (`D:715`). Shipped Python nodes have no class: how `restricted` treats them is not stated |
| 40 | Skills | stopped in `restricted` (`D:249`) | D | not hot | none |
| 41 | Frontend SPA | same embedded bytes | none needed | browser only | icon start opens the browser: open decision (`D:813`) |
| 42 | `library install` from git | gitoxide (`D:350-351`) | M clone, shallow clone, fetch (`D:350`) | not hot | Not a HEAD feature (`roadmap/library.md:5-7`); SSH remotes need `ssh`: a narrowing of `library.md` ("installed, authenticated Git, including private repos") |
| 43 | Developer path (`goofi-init`, `cargo run`) | drop `Tool::Cargo` and cargo node builds from the run-time path (`D:709-711`) | D | - | `goofi-init` still provisions npm, uv, libclang, ALSA/JACK dev; one node path means a developer build uses the bundled-rustc path too. N for the developer toolchain layout |
| 44 | Windows baseline itself | - | CI runs no situation on Windows (`ci.yml:126-141`); one open defect (`roadmap/windows-cleanup.md`) | - | "Same as today" on Windows has no tested baseline. Enable the Windows situations first |

Count: 44 lines. With measured evidence for the line's core claim (M in the evidence column,
partial included): rows 1, 2, 3, 4, 7, 8, 21, 25, 28, 29, 42: **11**. Only Windows is measured
for rows 7, 8, 28, 29.

Features that the design narrows or takes away (stated plainly): a wheel added outside the
index on Windows (row 14, 36); CUDA torch on Windows (11); plugin frontends built by goofi (35);
SSH git remotes (42); a Vulkan loader or layer outside the system directories for a node's own
device (`D:386-387`); a proc macro outside the signed set, a crate that needs perl, cmake, NASM
or autotools, a C header of a system dev package (`D:273-275,337-341`; these concern bundles
with dependencies, which HEAD does not have); bundles absent on a target with no wheel (8, 21,
28); an unsigned ASIO driver, VST3 plug-in or JACK library on Windows under SAC (17, 18, 22).

Hot path, summary. The design changes machine code or call shape only for Rust nodes (rows 1 to
5): the stubs into the runtime library, the memory functions on Windows, the TLS model and its
arena limit, the first call on a new thread, and, if chosen, the hosted child. Everything else
that runs per frame, block or tick is code of the signed program, the same Python bytes, or a
vendor's code: same as today if the release build uses the same profile (I). Measured costs:
Win Arm audio 1.03 to 1.04; Win x64 inside 5 %; Linux and macOS no steady row.

## Task 3: order of work

First the experiments that can fail the design, then work. Owner items are marked **O**.

| # | Experiment | Can fail the design? | Needs |
|---|---|---|---|
| 1 | Embedded FT Python and PyPI extension modules in a hardened-runtime goofi (row 7b) | yes: "macOS installs the same lock from PyPI" | hosted Mac (forced flags, floor); **O** a Mac with SIP on and a Developer ID |
| 2 | libpython loaded from `components/python-<v>` by the signed program on 6 runners (row 7a) | yes: the component split | hosted runners |
| 3 | The real goofi binary, release form, under the enforced stand-in (row 15) | yes: nothing but probes ran | Windows x64 and Arm runners |
| 4 | Audio call on Win Arm: cause of 1.03 to 1.04 (row 2), and Linux steady rows on hosted Linux x64 and arm64 with a 5 % control (row 1) | yes, against "without any runtime performance impact" | hosted runners; **O** decision if a cost stays |
| 5 | All 85 shipped nodes through the path, bit-equal, and boot time of 85 images against 85 dlopens (row 1, 2) | yes | 6 hosted runners |
| 6 | Linux release binary NEEDED list and start on the five distros without dev packages (row 16) | yes: "no third-party prerequisite" | containers on a Linux runner |
| 7 | Third-party VST3 in a hardened-runtime host (row 22) | yes for macOS VST3 | **O** a Mac with SIP on |
| 8 | Camera, microphone, Bluetooth, local network permission for the `Goofi.app` process tree (rows 9, 26, 27) | yes for macOS devices | **O** a Mac with SIP on |
| 9 | Wheel coverage per target: CI-built wheels for every missing package, or the list of absent bundles (rows 8, 21, 28) | narrows features | hosted runners; **O** which bundles may be absent |
| 10 | ffmpeg component with the code's encoder list made to match (row 31) | narrows encoders | hosted runners; **O** licence of libx264; **O** a GPU for nvenc, amf, qsv |
| 11 | Graphics SDK Rust node through the path (row 5) | no | hosted runners, CPU adapter |
| 12 | Enable the Windows situations in CI (row 44) | no, a baseline | Windows runner |
| 13 | Plugins: prebuilt `dist`, no npm on PATH; a backend with a native dependency under the stand-in (rows 35, 36) | narrows plugins | Windows runners |
| 14 | Decide the hosted child; then the child links objects; measure the hop (rows 32, 33) | no | Linux and Windows runners |
| 15 | Trust gate scope: `.wgsl`, shipped Python nodes, plugin backends (rows 6, 36, 39) | no, a decision | **O** decision |
| 16 | Firewall rule of a listening Python child across a component update (row 26) | no | **O** a Windows desktop with a prompt |
| 17 | CUDA torch on Windows through the index (row 11) | narrows FluxRT | **O** NVIDIA GPU, size decision |
| 18 | Real SAC with a public certificate; speed on a real PC and Mac; discrete GPU; Bluetooth adapter; ASIO card | the final proof | **O** certificate, hardware |

## Open points

- `D:161-162` "Every row above is inside 5 %" and the owner's "without any runtime performance
  impact" do not agree: Win Arm audio rows are steady at 1.03 to 1.04 with spreads at most
  1.5 % (`P:620-640`). This needs an owner word or a fix.
- `D` assumes a pinned closure ("the same lock", `D:402`); HEAD has unpinned requirement files
  and no lock. The design changes that, which is not "the same as today" for Linux and macOS.
- `D` lists what Windows signs, not goofi's own wheel (`goofi-pymod`, built by maturin at init),
  which carries native code on both tiers.

## Not verified

- No run of mine. Every M is the lead's reading in `D` or `P`; I did not read the job logs.
- `D:207` (79 of 85 shipped nodes ask no class) names no run.
- The NEEDED list of a Linux release binary; whether cpal enables `jack-sys/dynamic_loading`
  (the pkg-config probe runs either way; whether the linker keeps `libjack` I did not check).
- Every (I) row: macOS TCC, library validation for libpython, extension modules and VST3, the
  Firewall rule path, the window under `Contents/Helpers`, that an Authenticode signature leaves
  code bytes unchanged.
- Python wheel availability on Linux arm64, macOS x64 and macOS arm64 (not in `P`).

## Proposed text for `roadmap/distribution.md` (Remaining, Loader and nodes)

```text
- **Every feature through the path.** An inventory of HEAD (round 16) has 44 lines; 11 have a
  measured row, and only on Windows for the Python tier. To show, in this order: the embedded
  free-threaded Python and PyPI extension modules in a macOS program with the hardened runtime;
  libpython loaded from the interpreter component by the signed program on every system; the
  real goofi program under the enforced stand-in; the 85 shipped nodes through the path, equal
  bytes, and the boot time of 85 images; steady rows on hosted Linux x64 and Arm with a control.
- **Speed.** Windows on Arm reads 1.03 to 1.04 for the audio call alone and Gain, steady. The
  owner asks for no cost: find the cause or get the owner's word on a bound.
- **Linux libraries.** Read the needed libraries of a release program (ALSA, JACK) and start it
  on the five distributions with no development packages.
- **macOS permissions.** Camera, microphone, Bluetooth and local network for a process that
  `Goofi.app` starts; third-party VST3 plug-ins in a program with the hardened runtime.
- **Wheels per target.** Python packages with no wheel for a target (python-rtmidi, opencv,
  torch, cyndilib, aiortc, antropy and pins): build them in CI or list the absent bundles.
- **ffmpeg.** The encoder list of `goofi-record` and the component's encoders agree in one
  commit (the code tries nvenc, amf, qsv, vaapi, libx264 and not `h264_mf`).
- **Plugins.** A plugin backend that `uv sync` gives a native wheel from PyPI is blocked on
  Windows under SAC: state it, or let `plugin trust` add its lock to the signed index.
- **Trust gate scope.** Workspace `.wgsl` files and shipped Python nodes in `restricted`.
- **goofi's own wheel** (both tiers) is a release artifact and is signed with the index.
- **Windows baseline.** Run the situations on the Windows runner before a feature can be called
  the same as today there.
```

## Appendix A: node files (`ls R/node-bundles/<bundle>/`)

- ai (9 py): DINO, Depth (graphics), DinoDecode, LLM, agent, decision, speech_to_text,
  text_to_speech, voice_agent. Packages: torch, transformers, huggingface_hub, safetensors,
  depth_pro_2, pydantic_ai, elevenlabs, openai. Network: model hubs, LLM APIs; PTY agents.
- audio (19 rs, audio): BandFilter, BandFollow, Delay, Env, Feedback, Filter, FreqShift, Gain,
  GraphicsIn, Limiter, Mixdown, Noise, Null, Osc, Quantize, Reverb, SignalIn, Slew, Variable.
- biotuner (1 rs audio: BioFilter; 20 py): bio_colors, bio_elements, euclid_rhythm,
  harmonic_morph, harmonic_observatory, harmonic_spectrum, harmonic_voices, harmonicity,
  microtonal_keys, palette_view, peaks, polyrhythm, ratio_sequence, rhythm_player,
  scale_foraging, timbre_controls, tuning, tuning_matrix, tuning_reduction, vital_preset.
  Packages: biotuner (git), Pillow, numpy.
- complexity (10 py): detrended_fluctuation, fractal_dimension, hjorth, lempel_ziv,
  permutation_entropy, sample_entropy, spectral_entropy, svd_entropy, wavelet_leaders,
  zero_crossings. Packages: antropy, PyWavelets, scipy.
- computer-vision (4 py, 1 wgsl): flow, objects, pose_estimation, segment; Skeleton.wgsl.
  Packages: mediapipe, opencv-contrib-python (GIL).
- eeg (1 rs signal: Specparam; 6 py): EEGReference, connectivity, eeg_playback (mne, network
  dataset), eeg_power_bands, eeg_preprocess (scipy), graph_metrics (networkx).
- graphics (1 rs signal: VariableTexture; 4 py; 30 wgsl): camera (cv2), ndi_in, ndi_out
  (cyndilib), video_file (cv2); AudioIn, Blur, ColorMap, Composite, Constant, Displace, Edge,
  Elementary, Feedback, Gradient, Ising, Lenia, Level, Life, Lookup, Lut3D, Math, NeuralCA,
  Noise, Reaction, Sandpile, Shade, Shape, SignalIn, Tessellate, Threshold, Transform, Upscale,
  Wave, Window (native window).
- harmonic-geometry (6 py, 6 wgsl): geometry_blend, geometry_metrics, geometry_view,
  harmonic_geometry, harmonic_modes, harmonic_transport; GeometryRender, HarmonicChladni,
  HarmonicFlow, HarmonicInk, HarmonicLissajous, HarmonicRelief. Packages: biotuner (git), Pillow.
- image (1 rs signal: Vectorize, threads; 2 py): image_file (Pillow), real_esrgan (torch, CUDA).
- image-generation (1 py): flux_rt (torch, cv2, fluxrt; NVIDIA GPU; Windows memory API by ctypes).
- inception (5 wgsl): FluidPigments, FractalJewelry, RibbonSpace, ThoughtField, TimeWarpFbm.
- ml (4 py): decoder, onnx (onnxruntime), reinforcement_learning, weights.
- signal (48 rs signal; 13 py): ArrayPlayback, AudioIn, Autocorrelation, Buffer, Clock,
  ColorLut, Constant, Cycle, Delay, Emd, Fft, Filter, Format, FreqShift, FromJson, Function,
  GraphicsIn, Hilbert, Hold, Join, LFO, Math, Meta, Morph, Noise, Normalize, Null, NullString,
  NullTable, Operation, Psd, Quantize, Reduce, Reshape, Select, Smoothing, Splice,
  StringPlayback, Switch, Table, TableNormalize, TablePlayback, TableSelect, Text, Threshold,
  ToJson, Variable, Wavelet; eigen, fm_signal, lsl_in, lsl_out (pylsl), midi_out (mido,
  python-rtmidi), osc_in, osc_out (python-osc), random_map, resample (scipy), webrtc_in,
  webrtc_out (aiortc, av), websocket_in, websocket_out (websockets).
- simulation (14 rs signal; 10 wgsl): Attractor, Boolean, Branching, Hopfield, Kuramoto,
  NeuralMass, Oscillator, Physarum, Population, Quantum, Readout, Reservoir, Spiking, Swarm;
  shaders of the same names for 10 of them.
- texture (6 py): adaptive_mask, material_encoder, material_space, prompt_mask, space_draw,
  texture_transfer. Packages: torch, transformers, diffusers, peft, scipy, Pillow.
