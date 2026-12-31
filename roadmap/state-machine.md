# State machines: what remains

The timing work shipped: a machine settles every instant it is owed, a flight is a functional
of the patch time read by whoever consumes it, and the thread wakes for deadlines, requests and
watched writes alone. Read `goofi_graph::machine`, `goofi_bridge::machines` and the
`machine::` situation for what the code says. The `state-machine` branch is deleted, unmerged;
its last commit `89e1bfba` held the specification of the triggers below in its
`roadmap/state-machine.md`.

## Remaining work

- `event {name}` and `always` triggers with a `machine event` op; a transition's `condition`
  is the guard of each. A playhead sends a trigger (`<playhead>_trigger`, `roadmap/triggers.md`);
  this is the half that reads one.
- The settings of a ranged duration: beside the range toggle, the `min` and `max` labels wrap
  above their sliders.
- A self-loop's label on the canvas overlaps the label of another transition that leaves the
  same side of the state.

## Open

- **A test evaluator meets a flight.** The audio situation `a_patch_sounds_under_the_external_clock`
  reads a playhead's attribute through the test evaluator (`goofi_tests::FirstVar`), which runs
  no functional; after a `session load` the newborn playhead's attribute is a functional while it
  is in flight (an arrival or a transition), and the step asserting that the corpse's answer never
  lands on the newborn read that functional instead (CI 2026-10-23, run 277, once; five local runs
  passed). Decide whether the fixture waits the flight out before it asserts, or reads through an
  evaluator that runs motions; the assertion itself must not widen.
- **A rename reads a rewritten condition's gate again.** A state, playhead or machine rename rewrites the
  conditions that spell it, and a gate is kept only while its text is the same. A condition
  that turns true in the wake that carries the rename is stored as true, and its edge is lost.

- **Exact step onsets in audio.** A functional lands one wire hop after its event, so a `Step`
  curve sounds up to one block late and is ramped across that block. The branch's 10 ms
  presentation delay fixes the onset at the price of latency. Build it only if a patch asks.
- **A condition over a functional** is observed at events: the write, an arrival, a due, a frame
  of a node it reads. A crossing mid-flight is seen at that flight's end. Root finding per curve is
  not planned. The same holds for `t` in a condition, and for a state's value expression, which
  is read at a landing and when a variable or a node it reads moves: the thread does not poll.
- **Expressions on what a playhead takes as it leaves.** A state's `values` take an expression
  each (`value_expressions`). Its `exit_values` and a transition's `values` hold constants.
  Decide whether they take one too; it would be read once, at the instant it lands.
- **An expression that cannot be read shows nowhere in the panel.** A condition, a decision or a
  value expression that fails is logged by the `machines` component. The score cell and the
  settings forms show no error.

## Not to be done

- A fixed-point tick type, a 48 kHz observation grid, a 1 kHz machine thread, or any periodic
  publication by the machine; a sample-exact break inside an audio block.
- Python in a device callback or the render ticker; a presentation delay.
- Re-evaluating alias expressions inside the machine; a Python purity whitelist.
