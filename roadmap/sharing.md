# Sharing a patch

`share start` opens a guest door: a second listener on loopback that serves the patch to guests
holding an invite. The host's own door is unchanged. `share start --tunnel` puts the guest door
on the internet through a Cloudflare quick tunnel. The code is in `goofi-bridge/src/share.rs`
(door, invites, sessions, tunnel), `guest.rs` (what a guest's write may change) and `reach.rs`
(the reach of every node type). The situations are in `goofi-tests/tests/all/sharing.rs`.

## Tunnel facts

Measured on 2026-12-19 with `cloudflared 2026.12.2`, Linux, from Montréal (edge `YUL`/`EWR`).
The measurements went through a quick tunnel to a header-echo server
(`cloudflared tunnel --no-autoupdate --url http://127.0.0.1:18777`), never to the host's door.

- **Every request reaches the local server from `127.0.0.1`.** That is why a door that trusts
  loopback cannot be tunnelled, and why the guest door is a separate listener whose only
  credential is the session cookie.
- **Headers as received.**
  - `Host` and `Origin` carry the tunnel's own `https://<name>.trycloudflare.com`.
  - Cloudflare adds `cf-connecting-ip`, `x-forwarded-for` (the visitor's address),
    `x-forwarded-proto: https`, `cf-visitor: {"scheme":"https"}`, `cf-ray`, `cf-ipcountry`,
    `cf-warp-tag-id`, `cf-worker: trycloudflare.com` and `cdn-loop`.
  - `Cookie` and `Sec-Fetch-*` pass through unchanged.
  - Command: `curl -H "Origin: $URL" "$URL/probe"` against the echo.
- **WebSockets.**
  - The upgrade succeeds in 150–270 ms, with `Connection: Upgrade` and the same headers as above.
  - Round trip on an open socket: 36 ms minimum, 40 ms median, 76 ms p90, over 50 pings.
  - Echoed throughput: 4 MiB in 1.9 s, about 2 MiB/s each way. An HTTP download of 16 MiB ran at
    about 20 MB/s.
  - Command: `node wsprobe.mjs $URL rtt|throughput`.
- **Idle timeout.**
  - A WebSocket that carries nothing closes after 125 s, with code 1006.
  - Goofi's `/data` socket pings every 10 s. The guest's `/control`, `/presence` and
    `/params/{node}` sockets ping every 20 s (`share::GUEST_BEAT`).
  - Command: `node wsprobe.mjs $URL idle`.
- **Startup.**
  - `cloudflared` prints the address on stderr within a few seconds, and later prints
    `Registered tunnel connection`; `share status` reports that second step as `connected`.
  - A resolver that asks for the fresh name too early can cache NXDOMAIN for a few seconds.
- **No tunnel outlives goofi.**
  - The tunnel runs under `child::guarded`, so it stops on `share stop`, on goofi exit and on a
    `kill -9` of goofi.
  - Measured: `cloudflared` was gone 24 ms after goofi was hard-killed, and the address answered
    502.
  - The first version read the liveness pipe with `<&31`, which dash refuses (it redirects at
    most fd 9). That left the tunnel running after a crash.
    `children::a_hard_killed_parent_stops_a_guarded_program` holds the pipe past fd 9 to catch
    that bug.
- **The guest door through the tunnel.**
  - Without a session it answers 401 on `/`, `/exec`, `/control`, `/mcp` and `/patch.gfi`.
  - A bad invite answers 410, and a used invite answers 410 on the second redeem.
  - The cookie is set `HttpOnly; SameSite=Strict; Path=/; Secure`.
  - Over the tunnel, an editor's `dir list` and `session save` are refused as the host's alone.

## What a guest may do

### Table A: every op, by who may send it

Generated from `share::POLICY`; `every_op_answers_each_door_as_the_table_says` fails when an op is missing from it.

**Viewer** (13): `node state`, `node snapshot`, `nodes inspect`, `nodes copy`, `variable list`, `machine list`, `timeline list`, `control list`, `library list`, `op list`, `op vocabulary`, `op complete`, `layout inspect`

**Editor** (51): `node add`, `node edit`, `node param edit`, `node remove`, `node baseline`, `nodes paste`, `nodes group`, `nodes ungroup`, `nodes arrange`, `link add`, `link remove`, `variable entry add`, `variable entry edit`, `variable entry remove`, `variable entry lock`, `variable entry rename`, `variable group add`, `variable group rename`, `variable group remove`, `variable group lock`, `machine add`, `machine remove`, `machine edit`, `machine arrange`, `machine attribute add`, `machine attribute edit`, `machine attribute remove`, `machine state add`, `machine state edit`, `machine state remove`, `machine transition add`, `machine transition edit`, `machine transition remove`, `machine playhead add`, `machine playhead edit`, `machine playhead remove`, `machine fire`, `machine jump`, `machine reset`, `clock set`, `timeline track add`, `timeline track edit`, `timeline track move`, `timeline track remove`, `control add`, `control edit`, `control remove`, `control paint`, `undo`, `redo`, `compound`

**Host only** (48): `plugin list`, `plugin state list`, `plugin state edit`, `session status`, `session state`, `session manifest`, `session save`, `session load`, `session new`, `session recoverable`, `session recover`, `session discard`, `node param request`, `node restart`, `node editor`, `timeline track record`, `midi list`, `midi learn`, `library get`, `library save`, `library refresh`, `dir stat`, `dir list`, `log list`, `log write`, `guide list`, `guide get`, `agent list`, `agent start`, `agent stop`, `record status`, `record arm`, `record quality`, `record disarm`, `record start`, `record stop`, `layout panel add`, `layout panel edit`, `layout move`, `layout remove`, `layout tab edit`, `layout split edit`, `layout viewpoint edit`, `share start`, `share stop`, `share status`, `share invite`, `share kick`

Reasons the table gives:

- `plugin list`: Plugins run code of their own on the host.
- `session status`: The session is the host's: paths, resources, files.
- `node state`: A node: reads, and the writes the commit check bounds.
- `node param request`: A request runs the node's own code for its options, which reaches devices and files.
- `node restart`: A restart reopens a device; an editor window is a native window on the host's screen.
- `timeline track record`: A recording reads an expression or a device's group.
- `midi list`: MIDI devices are the host's hardware.
- `library get`: `--source` is the host's code, a custom node's most of all.
- `record status`: Recording writes files on the host.
- `undo`: A guest's undo and redo flip only its own steps (`History::next_actor`).
- `compound`: Each step is asked the same question as the op alone.
- `layout inspect`: The layout is the host's screen.
- `share start`: Sharing is the host's to give.

### Table C: every shipped node type, by what a guest may do with it

Generated from `reach.rs`; `every_shipped_type_was_read_for_what_it_reaches` fails when a shipped type is in none of the lists.

- **Pure** (180 types): a guest adds, wires, tunes and removes them. Everything shipped that is not listed below.
- **Reaches out** (32): a guest turns knobs (numbers, switches, choices) and nothing else: `signal:AdaptiveMask`, `signal:ArrayPlayback`, `signal:ColorLut`, `signal:DINO`, `signal:Decoder`, `signal:DinoDecode`, `signal:EegPlayback`, `signal:FluxRt`, `signal:ImageFile`, `signal:LslIn`, `signal:MaterialEncoder`, `signal:MaterialSpace`, `signal:Objects`, `signal:Onnx`, `signal:OscIn`, `signal:PoseEstimation`, `signal:PromptMask`, `signal:RealEsrgan`, `signal:Segment`, `signal:SpaceDraw`, `signal:SpeechToText`, `signal:StringPlayback`, `signal:TablePlayback`, `signal:WebrtcIn`, `signal:WebsocketIn`, `signal:Weights`, `audio:AudioIn`, `audio:AudioPlayback`, `audio:MidiIn`, `graphics:Camera`, `graphics:Depth`, `graphics:VideoFile`
- **Host only** (15): nothing at all: `audio:AudioOut`, `graphics:Window`, `graphics:NdiIn`, `signal:NdiOut`, `signal:OscOut`, `signal:WebsocketOut`, `signal:LslOut`, `signal:MidiOut`, `signal:WebrtcOut`, `signal:TextToSpeech`, `signal:Agent`, `signal:VoiceAgent`, `signal:LLM`, `signal:Decision`, `signal:VitalPreset`
- **Instrument**: a VST3 class the patch hosts. Knobs and wiring into it; never added, removed or renamed by a guest.
- **Workspace and plugin nodes**: reach out, unless a workspace shader whose header declares no window.

## Remaining work

- Hidden nodes, which a guest receives as an opaque box.
- A field test with guests on separate networks.
- Rooms: a persistent address through a Worker, and a patch that outlives the host's computer.
