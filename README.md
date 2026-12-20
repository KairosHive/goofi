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
[uv](https://docs.astral.sh/uv/).

```bash
git clone https://github.com/KairosHive/goofi.git
cd goofi
cargo run -p goofi-init   # one time: Python environments and frontend dependencies
cargo run                 # build, start the server, print the URL
```

Open the printed URL (the default is <http://127.0.0.1:8000>). To start with an example:

```bash
cargo run -- --load examples/psd-topomap.gfi
```

The [documentation](https://goofi.kairos-hive.org/docs/) has the full install guide.

## Examples

The patches in [`examples/`](examples) use only nodes that goofi ships, and play a bundled EEG
recording, so they run with no hardware. Open one with `--load`, or with **Load** in the top bar.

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

### Share a patch

Open the globe in the top bar, press **Start sharing**, then **Make link**, and send the link.
Your friend opens it in a browser, presses **Join**, and edits the patch with you live.

- By default the link works on this computer only (`127.0.0.1`). Turn on **Over the internet**
  to reach people elsewhere through a Cloudflare quick tunnel; it needs
  [`cloudflared`](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/)
  on your `PATH`, and no account.
- An **editor** builds with the nodes that only compute: oscillators, filters, shaders,
  analysis. An editor writes no code, and turns only the knobs of anything that touches your
  machine: files, devices, the network, your agents and models. A **viewer** watches.
- Lock a node in the inspector to hide it: guests see a closed box in its place, and nothing of
  what it is or does.
- The share panel lists your guests; send one away, or stop sharing, and their connection ends.
  Before the first guest arrives, goofi saves a checkpoint of the patch you can load back.

```bash
goofi share start --tunnel
goofi share invite --role editor
goofi share status
goofi share stop
```

The address changes each time you share. A link works once unless you give it `--uses`, and
lasts a day from the panel or 15 minutes from the command line unless you give it `--expires`. A
guest who joined stays for up to a day, until you send them away or stop sharing.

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
