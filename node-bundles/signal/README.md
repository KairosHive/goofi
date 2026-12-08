# Signal

## FmSignal

Generate a sinusoidal FM signal as sample blocks with sampling-rate metadata.
Connect `FmSignal.out` to `Buffer`, then `Psd` or `Peaks`.

- `fm.carrier`: carrier frequency in Hz.
- `fm.modulator`: spacing between spectral sidebands, in Hz.
- `fm.index`: modulation depth. Zero gives a sine wave.
- `output.sfreq`: sample rate in Hz. Increase it for wider spectra to avoid aliasing.

The source retains its oscillator phases between blocks. It emits the samples
for the elapsed time, independent of the node update rate. This is a signal
array; use an audio-engine bridge when an audio stream is needed.

## Morph

One frame picked along the frames wired into `input`, which must share a shape: `position`
counts in frames and loops, so 1.5 is halfway from the second to the third. `linear` mixes the
two nearest; `spline` runs one closed Catmull-Rom curve through all of them, which passes through
every frame and stops at none. The node runs on its own clock, so an expression on `position`
glides between held frames — the token grids of `DINO` nodes, say, on their way to `DinoDecode` —
and it sends nothing while neither the frames nor the point move, the frames told apart by their
senders' stamps.

## RandomMap

Map any number of inputs to `map.outputs` values through a seeded random matrix.
Every input is flattened and joined; the matrix is scaled so its largest singular
value is 1, and rebuilt when `map.seed`, the output count or the input size changes.

## Splice

Two frames of one shape, `[rows, columns, ...]`, cut together: each cell of the first two axes
takes `a`, `b` or a mix, by a fractal map, or by a wired `mask` (`[height, width]` in 0..1, 1 for
`a`, read at each cell). The map is value noise over three octaves with blobs `scale` cells
across, thresholded so `a` keeps its `share` of the cells, and `edge` cells wide at each seam.
Between two `DINO` token grids and `DinoDecode`, `scale` 2 cuts a collage of small fragments and
`scale` 9 lets two textures meet along organic seams, each keeping its forms; the decoder draws
each seam as one surface. `drift` moves the map through a third axis of the noise, and the
weights follow it continuously: one unit grows a new map, and about 0.05 a second at 30 frames a
second makes the pieces glide. On pictures it is a pixel patchwork.

## ArrayPlayback, StringPlayback, TablePlayback

Play back a stream that goofi recorded: `playback.file` is the `.npy`, `.txt` or `.csv` file in a
recording folder. The `.jsonl` sidecar beside it gives each frame's instant, shape and meta, so
the frames leave as they were recorded, one frame per run in order. `common.max_frequency` must
stay above the recorded frame rate. `playback.loop` starts over at the end.

Without a sidecar, an array takes its frame shape and `sfreq` from the folder's `manifest.json`,
else one sample per `fallback.channels` at `fallback.sfreq`. A text plays a line per
`fallback.sfreq` second. A CSV row carries its own instant.

## WebsocketOut, WebsocketIn

Frames to and from another program, whole. Each node is a WebSocket server on its own port
(`websocket.port`, 8765 out and 8766 in): a page opens `ws://host:port` and reads or sends one
message per frame. `WebsocketOut` sends every new frame of `array`, `string` and `table`;
`WebsocketIn` gives the latest frame of each kind on the output of that name.

- A binary message is a GOOF frame, the bytes `goofi_codec` writes and `goofi.Data.encode()` gives.
- A text message is JSON: `{"kind": "ARRAY", "shape": [2, 5], "data": [[...], [...]], "meta": {...}}`,
  `{"kind": "STRING", "text": "...", "meta": {...}}`, or `{"kind": "TABLE", "table": {key: frame}}`.
  `meta` holds `sfreq` and `channels` (`{"dim0": [labels]}`); a NaN sample is `null`.
- `WebsocketOut` sends the form `websocket.format` names. `WebsocketIn` reads both, and a bare
  JSON value too: a string is a string, an object a table, a number or a list an array.

A client that reads too slowly loses the oldest frames it was not sent. JSON is several times the
size of GOOF for an array; use it for small frames.

## WebrtcOut, WebrtcIn

Video and sound to and from a browser. Each node hosts its own signaling on its own port
(`webrtc.port`, 8767 out and 8768 in): a page POSTs its SDP offer to `http://host:port/` with
`Content-Type: application/sdp` and reads the answer, the exchange of WHEP and WHIP. `WebrtcOut`
sends `video` (a texture) and `audio` (`[T]` or `[channels, T]` in -1..1 with `sfreq`, the first
two channels); `WebrtcIn` gives a page's camera, screen or canvas on `video` and its sound on
`audio`. The video is H.264 or VP8, whichever the page's offer lists first, and the sound is Opus.

The media goes straight between the page and the node over UDP. That needs no server on one
machine or one network; for a page behind another router, name a STUN server in `webrtc.stun`.

## Which pages may connect

These four nodes share one rule. A program that is not a browser, and a page served from this
machine, always connect. A page of any other site connects only when the node's `origins` param
names that site (`https://example.org`), or holds `*`. To take another machine, set `host` to
`0.0.0.0`. The nodes speak `ws` and `http`: a page served over `https` from another machine
needs a proxy in front of the port that speaks `wss` and `https`.
