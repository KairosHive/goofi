<p align="center">
  <img src="frontend/static/favicon.png" width="120" alt="goofi logo">
</p>

<h1 align="center">goofi</h1>
<h3 align="center">Generative Organic Oscillation Feedback Isomorphism Pipeline</h3>

<p align="center">
  Real-time, node-based patching for biosignals, audio and graphics, in your browser.
</p>

<p align="center">
  <a href="https://goofi.kairos-hive.org/docs/"><b>Documentation</b></a> ·
  <a href="https://goofi-demo.kairos-hive.org"><b>Online-Demo</b></a>
</p>

<p align="center">
  <a href="https://github.com/KairosHive/goofi/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/KairosHive/goofi/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/github/license/KairosHive/goofi"></a>
</p>

<p align="center">
  <img src=".github/assets/chladni-neurofeedback.jpg" alt="The goofi editor: an EEG patch that draws a Chladni figure from alpha power and signal complexity">
</p>

## What is goofi?

goofi is a patching environment for live data. You connect nodes in a browser, and the graph
you edit is the graph that runs: add a node, move a cable or turn a parameter, and the next
frame shows the change.

- **Three engines, one graph.** Signal nodes process EEG, ECG and other array streams. Audio
  nodes run at audio rate. Graphics nodes run WGSL shaders on the GPU. Data crosses from one
  engine to another inside one patch.
- **No global tick.** Each node schedules itself, so a kHz EEG stream and an audio chain run
  in one patch and do not hold each other up.
- **Multiplayer.** Several people, and coding agents, edit one patch at the same time, with
  one undo history.
- **Scriptable.** The editor, the CLI and the MCP endpoint use the same commands.
- **Extensible.** A node is one file: Python, Rust or WGSL.

## Quick start

You need [rustup](https://rustup.rs), [Node.js](https://nodejs.org) and
[uv](https://docs.astral.sh/uv/). The audio bindings need more on two systems. Linux:
`sudo apt install pkg-config libasound2-dev libjack-jackd2-dev`. Windows: LLVM
(`winget install LLVM.LLVM`), or a build with no ASIO,
`cargo run --no-default-features`.

```bash
git clone https://github.com/KairosHive/goofi.git
cd goofi
cargo run
```

`cargo run` is the one command, in any shell. The build provisions what it needs (the Python
environments and the frontend's dependencies), so the first one is long. Then goofi starts
and prints the URL.

Open the printed URL (the default is <http://127.0.0.1:8000>). Arguments go to goofi. To start
with an example:

```bash
cargo run -- --load examples/psd-topomap.gfi
```

The [documentation](https://goofi.kairos-hive.org/docs/install/) has the full install guide.

### Install a release

A release needs no Rust toolchain, no uv and no Node.js, and uses none that the machine has.
On Linux (x64), macOS (Apple silicon) and Windows (x64, in Git Bash):

```bash
curl -fsSL https://github.com/KairosHive/goofi/releases/latest/download/install.sh | sh
```

A release exists from the first version tag on; before that, make the release files from a
checkout, as below. Its files are not signed yet: Windows with Smart App Control on does not
run them. The installer shows one screen and changes nothing before you choose. With no goofi
installed, the screen holds the two settings of an install, the directory of the program
(`~/.local/share/goofi`) and goofi's home (`~/.goofi`), and Install is under the cursor. Run
it again to update goofi, where a newer version is released, or to remove it. Move with the
arrow keys and press Enter. It takes no option. Where the output is
no terminal, as for an agent or a job, the same command prints the same rows with the
variable of each, changes nothing, and ends. The command then runs an action with its name in
`GOOFI_INSTALLER_MODE` (`install`, `update` or `uninstall`), and a setting in its own
variable: for a new install `GOOFI_INSTALL` for the directory of the program and `GOOFI_HOME`
for the home (`GOOFI_INSTALL` also names a goofi that is on no PATH), and
`GOOFI_REMOVE_FILES=yes` to remove your files too with an uninstall. An action that the
screen does not offer stops the script.

```sh
curl -fsSL https://github.com/KairosHive/goofi/releases/latest/download/install.sh | GOOFI_INSTALLER_MODE=install sh
```

The two directories are apart: neither
holds the other. It puts the program directory
on the PATH of new terminals, so `goofi` starts it: one line in the files your shell reads at
its start, and on Windows the PATH of your user. It writes where the home is beside the
program, and goofi reads it there; `GOOFI_HOME` names another home for one start. To remove
goofi it takes away the program,
that line, and what goofi made in its home; your nodes, recordings and settings stay unless you
say otherwise. The program directory
holds goofi, the node bundles with their Rust nodes built,
the Rust compiler for your nodes and uv, and goofi never writes into it. A start makes what
it needs in its home, and makes it again if you delete it. The first start fetches the
two Python interpreters and numpy for that (on Windows numpy comes with the program), so it
needs the network; a start after it needs
none. Python packages of the node bundles come from the network too, after you approve in the
terminal; without them goofi starts, and the nodes that need them are unavailable. `ffmpeg` on PATH is needed only for a video recording.
goofi owns two Python environments: `expressions` for param expressions, and `nodes`, where
every Python node runs in a process of its own. `goofi env list` shows where they are,
`goofi env install nodes <package>` adds a package, and `goofi help env` lists the rest; these
work with no goofi running too, and `goofi env wipe` only then. `GOOFI_ENV_EXPRESSIONS` or
`GOOFI_ENV_NODES` moves one: goofi makes it at the path you name, and removes there by itself
only an environment that it made.
goofi keeps files in two places, the program directory and its home, and the open patch
in the temporary directory.

A checkout makes the same release files, and the installer takes them from a directory (in
Git Bash the URL is `file:///$(cygpath -am target/dist)`):

```bash
cargo build --release
target/release/goofi-dist target/dist
GOOFI_FROM=file://$PWD/target/dist sh install.sh
```

## Examples

The patches in [`examples/`](examples) use only nodes that goofi ships, and play an EEG
recording that goofi downloads at its first use, so they run with no hardware. Open one with `--load`, or with **Load** in the top bar.

| Patch | What it shows |
| --- | --- |
| [`psd-topomap`](examples/psd-topomap.gfi) | Resting EEG through a spectrum into band power, drawn on the scalp. |
| [`powerbands-osc`](examples/powerbands-osc.gfi) | The classical bands, split apart and published as OSC messages. |
| [`musical-features`](examples/musical-features.gfi) | Spectral peaks read as harmonicity and a tuning, sent out over OSC. |
| [`connectivity-spectrogram`](examples/connectivity-spectrogram.gfi) | Channel pairs reduced to a spectrogram that runs with the stream. |
| [`chladni-neurofeedback`](examples/chladni-neurofeedback.gfi) | Complexity and alpha power of resting EEG, drawn as a Chladni figure. |

<p align="center">
  <img src=".github/assets/psd-topomap.jpg" alt="The psd-topomap example: an EEG chain in the node editor, and four scalp maps of band power above it">
</p>

The [cookbooks](https://goofi.kairos-hive.org/docs/cookbooks/) have more patches, with a
description of each step.

## Usage

### In the browser

1. Add nodes to the canvas of the node editor.
2. Draw a cable from an output of one node to an input of another.
3. Select a node to edit its parameters in the inspector.
4. Expand an output row to see its data in a viewer, or put a **Viewer** panel beside the editor.

See [Patching](https://goofi.kairos-hive.org/docs/patching/) for the full guide.

### From the command line

The binary is also the CLI of a running goofi. It is `target/debug/goofi` after a build;
`cargo run --` followed by the same words does the same.

```bash
goofi node add signal:LFO --name lfo
goofi node add signal:Buffer --name window
goofi link add lfo/out window/input
goofi node param edit lfo lfo/frequency --value 2
goofi nodes arrange
goofi session save my-patch.gfi
```

`goofi help` lists the command groups. The Console panel in the app accepts the same
commands, and so does an MCP client when you start goofi with `--mcp`. See the
[CLI reference](https://goofi.kairos-hive.org/docs/cli/).

### With a coding agent

goofi starts the coding agent you already use (`claude`, `codex`, `opencode`) in a terminal
panel beside the canvas. The agent edits the patch with the same commands, and you see each
change when it occurs.

```bash
goofi agent start claude
```

See [Agents](https://goofi.kairos-hive.org/docs/agents/).

### Write a node

Put a file in the `nodes_signal/` folder of the patch workspace, or in `~/.goofi/custom/`.
The file name is the name of the node type.

```python
import goofi
import numpy as np


class Smooth(goofi.SignalNode):
    """Rolling mean over the last axis."""

    INPUTS = {"data": goofi.InputSlot(goofi.DataType.ARRAY, required=True)}
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    PARAMS = {"smoothing": {"window": goofi.NumParam(8, 1, 512, int=True, doc="Samples in the mean.")}}

    def process(self, data):
        w = self.params.smoothing.window
        kernel = np.ones(w, dtype=np.float32) / w
        return np.apply_along_axis(lambda v: np.convolve(v, kernel, mode="same"), -1, data.data)
```

An input's array is read-only, because its other readers share it. A node that writes it copies
it first: `x = data.data.copy()`. Give a copy also to a library that writes without a look at
numpy's flag, such as a tensor from `torch.from_numpy`: nothing refuses a write through it, and
on a long frame it stops the node's process.

Run `goofi library refresh`, and `signal:Smooth` is in the node list. A Rust file is an audio,
signal or graphics node, and a `.wgsl` file is a shader node. See
[Authoring nodes](https://goofi.kairos-hive.org/docs/authoring/).

### Options

| Flag | Default | Effect |
| --- | --- | --- |
| `--port N` | `8000` | The port to serve on. |
| `--bind HOST` | `127.0.0.1` | The address to serve on. goofi has no authentication: use a trusted network only. |
| `--load PATCH` | | Open this `.gfi` file at start. |
| `--extra-nodes DIR` | | Add a folder of node files to the library. Repeatable. |
| `--headless` | | Serve the API only, without the app. |
| `--mcp` | | Serve the MCP endpoint at `/mcp`. |
| `--debug` | | Open the development pages under `/dev/`. |

## Documentation

| Topic | Contents |
| --- | --- |
| [Patching](https://goofi.kairos-hive.org/docs/patching/) | The editor, panels and viewers. |
| [Engines](https://goofi.kairos-hive.org/docs/engines/) | Signal, audio and graphics, and how data moves between them. |
| [Nodes](https://goofi.kairos-hive.org/docs/nodes/) | Every node that goofi ships, with its parameters and source. |
| [Expressions](https://goofi.kairos-hive.org/docs/expressions/) | Parameters as Python expressions. |
| [State machines](https://goofi.kairos-hive.org/docs/machines/) and [timeline](https://goofi.kairos-hive.org/docs/timeline/) | Structure in time: states, transitions, tracks and the clock. |
| [Recording](https://goofi.kairos-hive.org/docs/recording/) | Record the output of a node to disk. |
| [CLI](https://goofi.kairos-hive.org/docs/cli/) and [agents](https://goofi.kairos-hive.org/docs/agents/) | Control goofi from a shell, a script or a coding agent. |
| [Authoring](https://goofi.kairos-hive.org/docs/authoring/) and [bundles](https://goofi.kairos-hive.org/docs/bundles/) | Write nodes and plugins. |

## Development

The backend is Rust (`backend/`), the frontend is SvelteKit (`frontend/`), and the shipped
nodes are in `node-bundles/`. [`AGENTS.md`](AGENTS.md) describes the architecture and the
rules for a change. [`sdk/README.md`](sdk/README.md) describes the plugin interface.

```bash
cargo test --workspace --no-fail-fast                    # backend
cargo clippy --workspace --all-targets -- -D warnings    # lints
npm --prefix frontend run check                          # svelte-check
npm --prefix frontend run test                           # vitest
cd tests/e2e && npm install && npm run e2e               # Playwright
```

## License

goofi is free software under the [GNU Affero General Public License v3.0](LICENSE).

Closed-source projects can build on goofi under a commercial license. Write to
[team@kairos-hive.org](mailto:team@kairos-hive.org).
