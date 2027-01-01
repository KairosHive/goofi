# Cables

`goofi_graph::cable` owns the links of a patch: one ordered set, written through its own acts.
The order of the cables into an input is that input's wire order. The ops are `link add`
(`--at`, `--convert`), `link move` and `link remove`; a canvas gesture is a plan of them that
runs as one `compound`.

## Decisions to make

- **Wire order on the canvas.** Each cable of a multi input shows its number. No gesture changes
  the order; `link add --at` does. Decide the gesture.
- **A new cable dragged onto a slot of another plane** is refused, while the same drag onto a
  cable places a converter. `link add --convert` can make both agree. This changes the cable
  drag, so it needs a decision.

## Remaining work

- A node reads the frames that are present on a multi input, not its wires: `Switch`, `Table`
  and `Operation` count an absent wire out, so an index moves when a source is silent. Give
  `Inputs` a view by wire that keeps an absent wire as `None`.
- `Switch` sends the held frame of the chosen wire again when another wire delivers.
- A rewired input keeps the frame of its last source in the graphics and audio engines; the
  signal engine drops it.
- A pasted sub-patch shifts every node inside it by the paste offset.
