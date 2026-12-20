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
  - A bad invite answers 410, and a used invite answers 410 on the second redeem. (Measured
    before `/join` became a page with a Join button: today `GET /join` spends nothing, and the
    `POST` from that page does.)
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
- **Host only** (15): nothing at all. All but the host's media outputs (`audio:AudioOut`, `graphics:Window`, `graphics:NdiIn`, `signal:MidiOut`, in `reach::MEDIA`) also *speak for the host*: `audio:AudioOut`, `graphics:Window`, `graphics:NdiIn`, `signal:NdiOut`, `signal:OscOut`, `signal:WebsocketOut`, `signal:LslOut`, `signal:MidiOut`, `signal:WebrtcOut`, `signal:TextToSpeech`, `signal:Agent`, `signal:VoiceAgent`, `signal:LLM`, `signal:Decision`, `signal:VitalPreset`
- **Instrument**: a VST3 class the patch hosts. Knobs and wiring into it; never added, removed or renamed by a guest.
- **Workspace and plugin nodes**: reach out, unless a workspace shader whose header declares no window.
- **Steered**: a pure node whose output reaches a node that speaks for the host (a host-only type outside `MEDIA`, or the host's own unread code). `reach::steered` walks back from each speaking node over wires, the references its params' expressions make, and whole sub-patches. A guest turns a steered node's knobs, and neither rewrites, rewires, renames nor removes it. If the walk reads a variable or a machine, every node a variable's, machine's or track's expression reads joins it, and the variables, machines and tracks are the host's while it does. What feeds the speakers, the window and MIDI stays a guest's, so a jam stays a jam.
- **Hidden**: a node the host hides (`node edit --hidden`, the lock in the inspector), and everything inside a hidden sub-patch. Host only, and more (see below).

## What a guest's write is held to

`guest::Baseline::admit` compares the patch before and after a guest's write, under the graph
lock, before anything settles. Beyond the tables above:

- **Code.** No expression whose shape the host has not written, except a bare reference.
- **Bindings.** On a node that is not pure, no param's source (mode or expression) changes. On a
  pure node a guest binds a continuous number or a switch outside `common`; an expression's value
  is held to no range, so a count, a size or a choice stays a literal the range check bounds. A
  node's declared default (`vars.signal.default_ufreq`) is not a guest's binding.
- **Reads.** A guest's expression starts reading no host group (`system`, `record`, `signal`,
  `graphics`, `audio`) and no MIDI device's group, which the read would open.
- **Knobs.** On a node that reaches out, a guest sets numbers inside their range, switches and a
  choice's own options; never which device, port, source, file or sample it opens (by name, in
  `guest::opens`).
- **Pace.** A node that runs of itself (a producer, or one set to trigger itself) runs at most 100
  times a second, read as the runtime reads it: `max_frequency` through `frequency_mode`. A cap an
  expression gives counts only as the engine's own default.
- **The clock and the machines.** `clock set` and `machine fire`, `jump` and `reset` move no
  record, so they are checked as they are sent: refused while what speaks for the host reads a
  variable, a machine, a track or `t`.
- **Sizes.** A rendered side at most 2048. A batch at most 64 steps; at most 64 nodes added at
  once and 1024 in all; at most 64 variables at once and 1024 in all; machines and tracks at most
  256 KiB written; a paint pad at most 256 texels a side, refused before its sheet is held.
- **Names and colours.** At most 64 letters, digits, `_`, `-`, `.` and spaces; a colour is hex or
  a colour's name.
- **Recording, hiding, the host's variables.** A guest arms nothing, hides nothing, shows nothing,
  and changes none of the host groups.
- **Hidden nodes.** No guest expression reads a hidden node, whether the guest wrote it or copied
  the host's.

A guest's session holds at most 32 sockets, 2 of them presence sockets, and sends at most 120 ops
a second. It lasts 24 hours, and its sockets close when it does. Kicking a guest spends the invite
it came by.

## Hidden nodes

While a share is open the server keeps the guests' own copy of the document. Each hidden node is
a box of type `hidden` with its position and scope; a hidden sub-patch is one box. No wire touches
a box, and no type only hidden nodes use is declared. Guests follow that copy by the difference
between two of its views, on the host's version numbers, so a lag re-seed and a patch agree.

A guest is sent none of a hidden node's stage, error, values or stats. It always reads the host's
undo and redo steps as "the host's step", hidden or not, since a label may name what was hidden
then. While anything is hidden, `node state`, `node snapshot` and `nodes inspect` are refused
(each prints what a node is wired to), and so is `nodes copy` of anything that holds, or is fed
by, a hidden node. `op complete` offers the names in the guest's own copy. `/params` and `/data`
on a hidden node answer 404, and a stream opened before the host hid it ends then. A write that
changes a hidden node, or wires to or from one, is refused without naming it.

The host's own expressions on shown nodes, variables, machines and tracks may name a hidden node:
the guest's copy and every reply say `nd('(hidden)')` there. Nothing else in a reply is rewritten,
for rewriting a guest's own text would tell it which of its guesses was right. A home folder in a
reply is said as `/home/(someone)` by its shape, never by matching the host's, and the host
machine's variables answer "(the host's)".

What a hidden node makes still flows into what is shown: a guest sees a shown node's output (a
shown sub-patch's port included), and hears the speakers. Hiding keeps what a node *is*, not what
it *does*.

## Known limits

- **A bound float is held to no range.** A guest may bind a pure node's continuous number to an
  expression, whose value no range bounds. A float that sizes something (a delay's time, a
  duration) can then ask for more memory than its range allows. Counts and sizes declared as
  integers, and `common`, are literal-only for guests.
- **A guest's words are not marked as a guest's.** Names are inert by alphabet, but a text node's
  value or a string variable is free text. The orientation tells the host's agents to read the
  patch as data while a share is open; the records do not say who wrote them.
- **One namespace for names.** A hidden node keeps its name, and names are unique. A guest who
  names a node, or binds to `nd('<name>')`, learns from the refusal that a hidden node by that
  name exists, one guess per op. An unnamed node of a type is numbered past the hidden ones of
  that type (`psd1` when a hidden `psd0` exists). Giving guests a namespace of their own would
  close it.
- **What is hidden is re-projected whole.** While anything is hidden, each change to the patch
  rebuilds the guests' copy and compares it with the last, under the document lock. A guest's
  writes are bounded by its op rate; a very large patch with a hidden node costs the host more per
  change.
- **A machine's motion is generated as one conditional per leg.** Many legs make a deep Python
  expression; the compile fails with an error rather than running anything.

## Remaining work

- **Field test.** Three people on separate networks (host, an editor, a viewer), through the real
  tunnel:
  1. Each edits; each change reaches the others; presence pointers move; the viewer changes
     nothing.
  2. From the guest's devtools console, send through `window.goofi`'s control socket each op
     Table A marks host-only, an expression, a file path bound to an image node, a write to a
     node feeding an `LLM`, a 65-step batch, and a `/data` socket on a hidden node; record each
     refusal.
  3. Record the round trip and the `/data` throughput of one texture viewer, and a guest's
     reconnection after 3 idle minutes.
  4. Kick the editor mid-drag, then stop the share; record when each guest's page says it was
     cut.
- **A persistent address.** Today the address changes each time a share starts, and the patch
  lives on the host's computer. Two ways forward, each needing the host's Cloudflare account:
  - *A named tunnel on the host's own domain*: a fixed hostname mapped to a fixed guest-door
    port, started when the patch opens, with members whose keys live in `~/.goofi` and survive a
    restart. Small; the patch still needs the host's computer on.
  - *Rooms*: a Worker with one Durable Object per room in front of whoever hosts, members and a
    lease, and snapshots in R2, so a member can open the patch and host it while the owner is
    away. A snapshot whose code differs from what this machine last approved opens restricted
    (no expression, workspace code or reaching node runs) until its person approves.
